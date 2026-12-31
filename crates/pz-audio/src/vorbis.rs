//! Decoding FSB5 Vorbis samples with `symphonia`.

use crate::fsb5::{self, Sample};
use crate::vorbis_setup::SetupHeaders;
use std::fmt;
use symphonia_codec_vorbis::VorbisDecoder;
use symphonia_core::audio::{AudioBufferRef, Signal};
use symphonia_core::codecs::{CodecParameters, Decoder as _, DecoderOptions, CODEC_TYPE_VORBIS};
use symphonia_core::formats::Packet;

/// FMOD always encodes with 256/2048-sample blocks.
const BLOCKSIZE_EXPS: (u8, u8) = (8, 11);

#[derive(Debug)]
pub enum Error {
    NotVorbis,
    MissingSetup(u32),
    Packet(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotVorbis => write!(f, "sample has no Vorbis data chunk"),
            Error::MissingSetup(c) => write!(f, "no Vorbis setup header with CRC {c:08x}"),
            Error::Packet(e) => write!(f, "vorbis: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// The identification packet FSB5 omits, rebuilt from the sample header.
fn ident_packet(channels: u8, rate: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity(30);
    v.extend_from_slice(b"\x01vorbis");
    v.extend_from_slice(&0u32.to_le_bytes());
    v.push(channels);
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&[0; 12]);
    v.push(BLOCKSIZE_EXPS.0 | (BLOCKSIZE_EXPS.1 << 4));
    v.push(1);
    v
}

/// The setup header CRC stored at the start of a sample's Vorbis chunk.
pub fn setup_crc(fsb: &[u8], s: &Sample) -> Option<u32> {
    let c = s.chunk(fsb, fsb5::chunk::VORBIS_DATA)?;
    Some(u32::from_le_bytes(c.get(0..4)?.try_into().ok()?))
}

/// The last place in the sample's own index at `frame` or before it: how many
/// frames come before it, and the byte of its data to go on from. Those are
/// the frames given once the packet there is read, and a decoder that starts
/// with that one gives none for it.
pub(crate) fn place_before(fsb: &[u8], s: &Sample, frame: usize) -> (usize, usize) {
    let index = s.chunk(fsb, fsb5::chunk::VORBIS_DATA).and_then(|c| c.get(8..)).unwrap_or(&[]);
    let index = index.as_chunks::<8>().0;
    let at = |e: &[u8; 8]| {
        let [a, b, c, d, e, f, g, h] = *e;
        (u32::from_le_bytes([a, b, c, d]) as usize, u32::from_le_bytes([e, f, g, h]) as usize)
    };
    let after = index.partition_point(|e| at(e).0 <= frame);
    let place = after.checked_sub(1).map_or((0, 0), |k| at(&index[k]));
    if place.1 < s.data.len() { place } else { (0, 0) }
}

/// Decodes packets that share a setup packet, whatever sample they are of.
pub(crate) struct PacketDecoder {
    decoder: VorbisDecoder,
    channels: usize,
}

impl PacketDecoder {
    pub fn new(setup: &[u8], channels: u8, rate: u32) -> Result<PacketDecoder, Error> {
        let mut headers = ident_packet(channels, rate);
        headers.extend_from_slice(setup);
        let mut params = CodecParameters::new();
        params.for_codec(CODEC_TYPE_VORBIS).with_sample_rate(rate).with_extra_data(headers.into_boxed_slice());
        let decoder = VorbisDecoder::try_new(&params, &DecoderOptions::default()).map_err(|e| Error::Packet(e.to_string()))?;
        Ok(PacketDecoder { decoder, channels: channels.into() })
    }

    /// The next packet is the first of a sample.
    pub fn restart(&mut self) {
        self.decoder.reset();
    }

    /// Adds the packet's frames to `out`, interleaved. The first of a sample
    /// has none.
    pub fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), Error> {
        let decoded = self.decoder.decode(&Packet::new_from_slice(0, 0, 0, packet)).map_err(|e| Error::Packet(e.to_string()))?;
        let AudioBufferRef::F32(block) = decoded else { return Ok(()) };
        let from = out.len();
        if block.frames() == 0 { return Ok(()); }
        if self.channels == 1 {
            out.extend_from_slice(block.chan(0));
            return Ok(());
        }
        out.resize(from + block.frames() * self.channels, 0.0);
        for c in 0..self.channels {
            for (o, v) in out[from + c..].iter_mut().step_by(self.channels).zip(block.chan(c)) { *o = *v; }
        }
        Ok(())
    }
}

/// Streaming decoder for one FSB5 Vorbis sample.
pub struct Decoder<'a> {
    decoder: PacketDecoder,
    packets: Box<dyn Iterator<Item = &'a [u8]> + 'a>,
    /// Frames still to emit (decoding past the end is trimmed).
    remaining: u64,
    pub channels: u16,
    pub rate: u32,
}

impl<'a> Decoder<'a> {
    pub fn new(fsb: &'a [u8], s: &Sample, setups: &SetupHeaders) -> Result<Decoder<'a>, Error> {
        let crc = setup_crc(fsb, s).ok_or(Error::NotVorbis)?;
        let setup = setups.get(crc).ok_or(Error::MissingSetup(crc))?;
        let channels = s.channels as u8;
        Ok(Decoder {
            decoder: PacketDecoder::new(setup, channels, s.frequency)?,
            packets: Box::new(fsb5::vorbis_packets(&fsb[s.data.clone()])),
            remaining: s.frames as u64,
            channels: channels as u16,
            rate: s.frequency,
        })
    }

    /// Next block of interleaved samples, or `None` at the end.
    pub fn next_block(&mut self) -> Result<Option<Vec<f32>>, Error> {
        while self.remaining > 0 {
            let Some(pkt) = self.packets.next() else {
                return Ok(None);
            };
            let mut v = Vec::new();
            self.decoder.decode(pkt, &mut v)?;
            if v.is_empty() {
                continue;
            }
            let frames = (v.len() / self.channels as usize) as u64;
            if frames > self.remaining {
                v.truncate(self.remaining as usize * self.channels as usize);
            }
            self.remaining -= frames.min(self.remaining);
            return Ok(Some(v));
        }
        Ok(None)
    }

    /// Decode the whole sample to interleaved f32.
    pub fn decode_all(mut self) -> Result<Vec<f32>, Error> {
        let mut out = Vec::with_capacity(self.remaining as usize * self.channels as usize);
        while let Some(b) = self.next_block()? {
            out.extend_from_slice(&b);
        }
        Ok(out)
    }
}
