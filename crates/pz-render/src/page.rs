//! An image on its way: decoded, reduced and compressed by another thread
//! while the game goes on. Whoever needs it first waits for it, so what is
//! seen never depends on which thread was faster.

use std::cell::{Cell, OnceCell, RefCell};
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use pz_jobs::Job;

use crate::bc3;
use crate::image::{BooleanGrid, ImageData, MipLevel, RedImage};

/// What the bytes of an [`Upload`] are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Rgba,
    /// `GL_COMPRESSED_RGBA_S3TC_DXT5` blocks.
    Blocks,
    /// `GL_RED`: one byte per pixel, read as `(r, 0, 0, 1)`.
    Red,
}

/// The pixels of a texture as a backend uploads them.
pub struct Upload {
    pub width: u32,
    pub height: u32,
    pub layout: Layout,
    /// Each mip level's bytes, from the whole image down.
    pub levels: Vec<Vec<u8>>,
}

impl Upload {
    /// `levels` as they are.
    pub fn plain(levels: Vec<MipLevel>) -> Option<Upload> {
        let (width, height) = levels.first().map(|l| (l.width as u32, l.height as u32))?;
        Some(Upload { width, height, layout: Layout::Rgba, levels: levels.into_iter().map(|l| l.pixels).collect() })
    }

    pub(crate) fn red(image: &RedImage) -> Upload {
        Upload { width: image.width as u32, height: image.height as u32, layout: Layout::Red, levels: vec![image.values()] }
    }

    /// `levels` compressed, if the image has the size for it.
    fn compress(levels: Vec<MipLevel>, hurry: &AtomicBool) -> Option<Upload> {
        let (width, height) = levels.first().map(|l| (l.width as u32, l.height as u32))?;
        if width % 4 != 0 || height % 4 != 0 {
            return Self::plain(levels);
        }
        let levels = levels.iter().map(|l| bc3::encode(l.width as usize, l.height as usize, &l.pixels, hurry)).collect();
        Some(Upload { width, height, layout: Layout::Blocks, levels })
    }
}

/// How a page is made ready to upload.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Finish {
    pub mask: bool,
    pub mipmaps: bool,
    pub compress: bool,
    /// How many times it is halved first (`TextureID.limitMaxSize`).
    pub halve: usize,
}

#[derive(Default)]
struct Loaded {
    mask: Option<BooleanGrid>,
    upload: Option<Upload>,
}

/// How many waits have been told.
static TOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

thread_local! {
    static PATIENT: Cell<bool> = const { Cell::new(false) };
}

/// Whether, from here on, what is drawn without a picture that has not
/// arrived is left out until it does, instead of all of the game waiting for
/// it. Who is playing feels the wait, and does not see a tree come a moment
/// later than the ground under it.
pub fn be_patient(patient: bool) {
    PATIENT.set(patient);
}

pub fn is_patient() -> bool {
    PATIENT.get()
}

/// `f32::to_bits` of [`world_pixels`].
static WORLD_PIXELS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F80_0000);

/// How many pixels, a side, the world is drawn with for each one of the
/// window: less than 1 when the card is let off some. What is drawn once and
/// then shown needs no more than those.
pub fn world_pixels() -> f32 {
    f32::from_bits(WORLD_PIXELS.load(Ordering::Relaxed))
}

/// For who draws it, before each frame.
pub fn set_world_pixels(each: f32) {
    WORLD_PIXELS.store(each.to_bits(), Ordering::Relaxed);
}

static NOBODY_LOOKS: AtomicBool = AtomicBool::new(false);

/// For a process that draws nothing: from here on, of the images only their
/// size and what can be clicked of them is kept.
pub fn nobody_looks() {
    NOBODY_LOOKS.store(true, Ordering::Relaxed);
}

/// An image being loaded, or loaded and not uploaded yet.
pub(crate) struct Page {
    name: String,
    job: RefCell<Option<Job<Loaded>>>,
    /// Somebody waits for it.
    hurry: Arc<AtomicBool>,
    /// It was put before the others ([`Page::is_here_or_soon`]).
    sooner: Cell<bool>,
    mask: OnceCell<BooleanGrid>,
    upload: RefCell<Option<Upload>>,
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.job.borrow().is_some() { "Page(loading)" } else { "Page" })
    }
}

impl Page {
    /// Begins to load the PNG `input` gives, `name` in what goes wrong.
    pub fn load(name: String, input: impl Read + Send + 'static, finish: Finish) -> Page {
        let hurry = Arc::new(AtomicBool::new(false));
        let hurry2 = hurry.clone();
        let of = name.clone();
        let blind = NOBODY_LOOKS.load(Ordering::Relaxed);
        let job = pz_jobs::background(move || {
            if blind && !finish.mask {
                return Loaded::default();
            }
            let mut image = match ImageData::from_png(input, finish.mask) {
                Ok(image) => image,
                Err(e) => {
                    eprintln!("{name}: {e}");
                    return Loaded::default();
                }
            };
            let mask = image.mask.take();
            if blind {
                return Loaded { mask, upload: None };
            }
            image.preserve_transparent_color |= finish.halve > 0;
            let mut levels = if finish.mipmaps || finish.halve > 0 { image.into_mip_maps() } else { vec![image.data] };
            levels.drain(..finish.halve.min(levels.len() - 1));
            if !finish.mipmaps { levels.truncate(1); }
            let upload = if finish.compress { Upload::compress(levels, &hurry2) } else { Upload::plain(levels) };
            Loaded { mask, upload }
        });
        Page { name: of, job: RefCell::new(Some(job)), hurry, sooner: Cell::new(false), mask: OnceCell::new(), upload: RefCell::default() }
    }

    fn wait(&self) {
        if let Some(job) = self.job.borrow_mut().take() {
            self.hurry.store(true, Ordering::Relaxed);
            let since = std::time::Instant::now();
            let loaded = job.wait().unwrap_or_default();
            // It is felt: whoever wants it could have asked for it before.
            let took = since.elapsed().as_millis();
            if took >= 15 && TOLD.fetch_add(1, Ordering::Relaxed) < 200 {
                println!("waited {took} ms for the picture {}", self.name);
            }
            if let Some(mask) = loaded.mask {
                let _ = self.mask.set(mask);
            }
            *self.upload.borrow_mut() = loaded.upload;
        }
    }

    /// Whether nobody would wait for it.
    pub fn is_here(&self) -> bool {
        self.job.borrow().as_ref().is_none_or(Job::is_done)
    }

    /// The same; if somebody would, it is loaded before what was asked for
    /// earlier.
    pub fn is_here_or_soon(&self) -> bool {
        let here = self.is_here();
        if let (false, false, Some(job)) = (here, self.sooner.replace(true), self.job.borrow().as_ref()) {
            job.sooner();
        }
        here
    }

    /// What to upload, once.
    pub fn take_upload(&self) -> Option<Upload> {
        self.wait();
        self.upload.borrow_mut().take()
    }

    /// `BooleanGrid.getValue` of the image's mask.
    pub fn mask_value(&self, x: i32, y: i32) -> bool {
        if is_patient() && !self.is_here_or_soon() {
            return false;
        }
        self.wait();
        self.mask.get().is_some_and(|g| g.value(x, y))
    }
}

/// The size of the PNG `input` begins with, if it is one the decoder takes.
pub(crate) fn png_size(input: impl Read) -> io::Result<(i32, i32)> {
    let png = crate::png::PngDecoder::new(input, false)?;
    crate::image::check_size(png.width, png.height)?;
    Ok((png.width, png.height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore = "a measurement, not a check"]
    fn what_a_page_costs() {
        let side = 2048;
        let mut file = Vec::new();
        let mut e = ::png::Encoder::new(&mut file, side, side);
        e.set_color(::png::ColorType::Rgba);
        e.set_depth(::png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&bc3::tests::tiles(side as usize)).unwrap();
        for _ in 0..3 {
            let since = Instant::now();
            let ms = |since: Instant| since.elapsed().as_secs_f64() * 1000.0;
            let image = ImageData::from_png(&file[..], true).unwrap();
            let decoded = ms(since);
            let since = Instant::now();
            let levels = image.into_mip_maps();
            let reduced = ms(since);
            let since = Instant::now();
            let upload = Upload::compress(levels, &AtomicBool::new(false)).unwrap();
            let bytes: usize = upload.levels.iter().map(Vec::len).sum();
            println!("decoded in {decoded:.1} ms, reduced in {reduced:.1}, compressed in {:.1}: {:.1} MB", ms(since), bytes as f64 / 1048576.0);
        }
    }
}
