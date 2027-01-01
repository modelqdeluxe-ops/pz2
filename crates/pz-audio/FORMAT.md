# FMOD Studio bank format notes (bank version 0x92)

Working notes from reverse engineering, kept with the code so later work does
not start over. Field names marked `?` are guesses; "fits" means the layout
parses every chunk of that type in the game's banks with no bytes left over.
Only the game's 0x92 banks matter (`ZomboidSound`, `ZomboidMusic`,
`ZomboidSoundMP`, `ZomboidSound.strings`); `radio.bank` (0x87) and
`export/Desktop/zombies.bank` (0x44) are not loaded by the game.

## Container

RIFF `FEV ` with `FMT ` (two u32: format version, minimum version), then
`LIST PROJ` holding one list per object kind (`LIST EVTS` → `LIST EVNT` →
`EVTB`, `PRPS`, ...), and `SND ` with the FSB5 at the next 32-byte-aligned
file offset. `LCNT` in each list holds the u32 element count.

## Serialisation primitives

* count: u16; if bit 15 is set, a second u16 supplies bits 15 and up.
* array of structures: `count << 1 | 1`, then a u16 element size, then the
  elements; an empty array is just `01 00` (no size). The other form is
  `count << 1` with a u16 size before each element.
* embedded structure: u16 size, then that many bytes.
* string: u16 byte length, bytes, no terminator.
* GUID: 16 bytes, Data1..Data3 little endian.
* Times are in samples at 48 kHz. Event length (ms) = max end / 48.

## Objects (fits unless noted)

* `STDT` (strings bank): radix tree, see `src/strings.rs`. Matches FMOD's
  `Bank::getStringInfo` exactly.
* `WAV `: GUID, embedded {u32 ?, u32 FSB5 sample index, u32 flags (0x20000
  on streamed waveforms)}.
* `WAIB` (single sound instrument): GUID, GUID of `WAV `.
* `MUIB` (multi instrument): GUID. Its playlist is `PLST`: u32 play mode?,
  u32 ?, array of {instrument GUID, f32 weight %}.
* `SPIB` (scatterer): GUID, u32 how many may sound at once, u32 how many in
  all (33: without end), f32 ×2 the least and most seconds from one to the
  next, u32 0 or 2 (they behave the same), f32 rate %, u32 ×2. Its playlist
  holds one `MUIB`, whose base has the distance, moved with the side (5), the
  height (6) and the distance (7) by random modulators. See below.
* `EVTB` (event): GUID, parent GUID (snapshot record for snapshots), timeline
  GUID (`TLNB`), input bus (`IBSB`), master bus (`MBSB`), u32 max instances,
  u32 ?, u32 ?, u8 ?, array of parameter-sheet GUIDs (`PMLB`), u32 ×5 (last is
  a flags word), array of track GUIDs (`GBSB`), array of parameter IDs
  (u32, u32), array of instrument GUIDs, f32 min distance, f32 max distance.
* `PRMB` (parameter): GUID, u32 flags (1 global, 8 discrete, 0x10 automatic,
  0x20 labelled, 2 ?), u32 type (FMOD_STUDIO_PARAMETER_TYPE), string name,
  f32 min, f32 max, f32 default, f32 ?, array of labels (strings). API flags:
  global → GLOBAL|READONLY, automatic → AUTOMATIC|READONLY.
  Parameter IDs are not in `PRMB`; events carry them.
* `TLNB` (timeline): GUID, array of {instrument GUID, u32 start, u32 length},
  a second array of the same shape, array ? (tempo markers?), array of
  markers {GUID, u32 position, string name, u32 length (regions)}, array ?.
* `BUS ` (every bus): u32 ?, u32 speaker mode, array of effect GUIDs, array of
  effect GUIDs, embedded {f32, f32}, array of VCA GUIDs, u32 0x7fffffff,
  u32 ?, array of u32, array of u32, i32 -1, u32 0.
* `GBSB`/`MBSB`/`IBSB`/`RBSB`: GUID, embedded {output bus GUID, u32 speaker
  mode, i32 -1}.
* `INST` (shared instrument fields, 130 bytes in 0x92): GUID, f32 volume dB,
  f32 ?, i32 loop count (-1 forever), u32 ?, f32 ?, f32 probability %,
  f32 delay min ms?, f32 delay max ms?, ..., f32 1.0 @0x48, u32 max voices
  @0x50, embedded {output GUID, u32 speaker mode, i32 -1} @0x54, ...

## Oracle

The FMOD runtime shipped with the game (FMOD 2.03.09, Studio header version
0x00020309) can be driven through ctypes for parity checks; keep such
scripts and their output outside the repository.

## Automation

* `CTRL`: GUID, target object GUID, curve GUID, u32 property id.
* `CURV`: GUID, controller GUID, array of points {f32 x, f32 y, f32 shape,
  u32 flags}. Shapes are non-zero on about a fifth of points (flags 3).
* `MAP `: GUID, array of (f32, f32): maps the automation scale to the
  property's value (fader display scale to dB, distance scale to metres).
* `PRPS` → `PROP` on any object: u32 property id (0 volume on buses and
  instruments; effect parameters are 1000 + DSP parameter index), u16, u16,
  `MAP` GUID, array of curve GUIDs, array of modulator GUIDs.
* `CTRO` beside `PMLB` (and `TLNB`): the controllers that parameter sheet
  (timeline) drives. A curve's x axis is that parameter's value.

## Effects

Effect objects (`BEFF`) hold `BEFB` (GUID, u32 Studio effect type), `PMEF`
(u32 parameter count, then per parameter u32 kind and a value: 0 float f32,
1 int i32, 2 bool u8, 3 data u16 size + bytes; one trailing u8) and `EFFB`
(u32 bypass flag, f32 100, f32 0, f32 -80, u32 0). Parameters are in the
order of the matching core DSP's parameters (FMOD_DSP_<TYPE>_* indices).
Studio type → core DSP, from parameter counts and values:

| Studio | Core DSP | Uses in the game's banks |
| --- | --- | --- |
| 6 | Echo | 6 |
| 7 | Fader | 266 |
| 11 | Limiter | 1 (master bus) |
| 18 | Compressor | 39 |
| 19 | SFX Reverb | 8 |
| 27 | Pan (spatializer) | 73 |
| 28 | 3-EQ | 1 |
| 30 | Loudness Meter | 1 |
| 34 | Transceiver | 21 |
| 36 | Multiband Equalizer | 149 |

Send effects (`SEFF`: `SEFB` GUID, return bus GUID, f32 level dB) route to
return buses. Buses carry `PRPS` lists whose `PROP` entries automate
properties through `MAP` and `CURV` objects.

The game's master bus runs a fader, compressor, limiter and loudness meter,
so every event's level depends on them.

### Spatializer (Pan) measurements

Studio's spatializer is the core Pan DSP in surround mode into 5.1:
point sources use 2D VBAP over C 0°, FR/FL ±30°, SR/SL ±110°; rolloffs
are linear-squared, linear, inverse (clamped at max), inverse-tapered
(min of inverse and linear-squared) and custom (none); the 5.1 → stereo
output downmix is L = FL + C/√2 + SL/√2. Extent spreading, sound size,
elevation and gain smoothing are approximated (see `src/dsp/pan.rs`).

### Scatterers

Measured against the original with the wood's ambience:

* The first plays when the timeline comes to the scatterer (after its own
  delay) and the others after a wait drawn between the least and the most,
  divided by the rate; going round starts it anew if it goes out of its place.
* A random modulator moves a value by its amount of half the scale of the
  property's `MAP`: 20 to 100 is written as 60 and 8.23 %.
* A sound becomes a point at that place from the event: 1/distance with no
  end, and (R−L)/(R+L) = lateral angle / 77.8°, at constant power.
* A nested event is moved there instead, and its own spatializer does the rest.

### Measured behaviour (core DSPs driven through the oracle)

* Fader: exact dB gain. The compressor listens to the sum of the powers of
  the channels, the limiter to the loudest of them.
* The game asks for 5.1 at 32 kHz. Its master bus is +5 dB, a compressor
  (-20 dB, 3.1, 500 ms, 3000 ms, +5 dB) and a linked limiter (10 ms, -0.5 dB,
  +10 dB), over the five speakers; the fold to stereo comes after it, so it
  may go over full scale. The original leaves that to the limiter of the
  sound driver; here it is `dsp::dynamics::Ceiling`.
* A bus applies its first list of effects, its volume and its second list.
* The pairs of speakers around the listener are C 0, FR 30, SR 110, SL 250
  and FL 330 degrees. Each plays the part of the arc it covers, from its
  middle, as 2D VBAP times (part / width of the pair); all of it is added and
  its power made one. Extent: max(least, 360 r^2 / (d^2 + r^2)). A stereo
  sound is two halves of the circle shrunk to the arc.
* A bus in 5.1 before the spatializer turns one channel into FL and FR at
  -3 dB each, and two into FL and FR. The spatializer then moves each channel
  as a point at its speaker's angle towards the middle of the arc by
  extent / 360, without spreading it.
* The volume of an instance comes before what its event sends to other buses:
  one that is turned down reverberates less as well.
* Samples of four channels fold to stereo as L = c0 + c2/sqrt 2 and
  R = c1 + c3/sqrt 2; of six, with the centre in both.

### Curves and what moves with them

* p(t) = (e^(kt) - 1) / (e^k - 1) with k = 6.9522 x shape. Kind 3 is a step;
  kind 1 is 2t^2 and then 1 - 2(1 - t)^2.
* Several over one property: 1 the largest (on the scale of the interface),
  2 added once turned into the value, 3 their average and then turned, 4
  multiplied. Automation replaces the base value; modulators add to it.
* Properties: 0 volume, 1 pitch (1 is 24 semitones), 2 the value of a
  parameter, 3 the intensity of a snapshot, 4 fade, 5 to 7 scatter, 8 chance,
  11 where it starts in %, 22 how often it spawns, 29 the length of a
  silence, 1000 + i a parameter of an effect.
* In curves over the timeline x is a frame, a u32 in the bits of the float.
* `MODB`: 0 AHDSR, 1 random, 3 LFO, 4 seek (a part of the range each second;
  0 is at once; discrete parameters go in whole steps and their goal is
  rounded down).
* The mixer moves with the global parameters too. Side chains are in `SCEF`.
* Polyphony: `stealing` 0 to 4, `cooldown` in seconds, silences in ms.
* VCAs have a volume in the bank: `Mix_*` +3 dB, `Mix_Zombie_Thump` -6 dB.
* `TRTL`: u32 length, u32 0x00010001, u16 1, u32 out, u32 in, and two lists
  of (track, curve), where from and where to. What it comes from goes on
  while it goes out, what it goes to begins at length - in; the position
  stands still meanwhile, and no other transition is taken until the end.
* Transceiver (34): whether it sends, dB, channel (0 to 31, common to all)
  and speakers (-1, those that come). Who sends still passes its signal on;
  who listens adds the channel to its own. `World/Ambiance` sends rain, wind,
  birds and so on, and doors and windows listen: that is the outdoors coming
  in. Here the block before is heard, whole.

## Sample banks (FSB5)

Chunk 14 of a Vorbis sample header is a u32 with how many layers its stream
has: its channels are those of the header times them. The 124 samples of the
ambience (wind, rain, insects, forest, lake, town, room tones) are one
channel in four layers, in one Vorbis stream of four channels. Read as one
channel they are loud broken noise at a quarter of the speed.

## Timelines, commands and playlists (bank version 146)

Field names and order as FModBankParser 1.2.0 (Apache-2.0) has them; no code of it is used.

* `TLNB`: the first list of placements are the asynchronous instruments (triggered as the timeline enters
  them, they play whole), the second those locked to the timeline (heard only within their place in it).
  Once the timeline is past an asynchronous one, and not while it waits right at its end, its envelope starts its
  release, a loop goes round no more, and an event in it that has no end of its own is stopped, its fade included. Then
  the sustain points {u32 position, conditions}, the markers {GUID, u32 position, name, u32 length} and the
  tempo changes {GUID, u32 beats, u32 beat unit, u32 position, f32 beats per minute}.
* `TRNB` (transition region): GUID, GUID of the marker it goes to, u32 start, u32 end, conditions,
  quantization {u32 unit (1 a bar, 2 an eighth note), u32 multiplier when the unit is 2 or less}, f32 chance %.
  The end of a loop is one whose start and end are the same.
* `CMDB` (command instrument): GUID, u32 kind, GUID of the parameter or event it is for, f32 value. What each
  kind does is told from what the commands of the banks point at (`Studio::obey`): the lowest that is for
  parameters sets them, a higher one adds; for events, one below it stops every instance and one above starts.
* Conditions: u32 bytes, then u32 type each (0 parameter range: GUID, f32 min, f32 max, u32 flags).
* `INST` at 0x38: the GUID of the parameter its pitch follows (or nothing) and f32 the root, the value at which it
  sounds as recorded. After its output: i32 how it steals voices, u32 frames cut at the start, f32 random start %,
  f32 how fast it runs with that parameter at nothing (`least`), conditions. It runs at least + (1 - least) * v / root:
  every engine of the banks climbs with `VehicleRPM` this way.
* `PLST`: u32 play mode (0 and 4 in order for each instance, 1 random, 2 shuffled, 3 in order for all), u32
  selection mode, entries {GUID, f32 weight}.

## How the original mixes, seen from outside

1. Curves: p(t) = (e^(k*t) - 1)/(e^k - 1), k = 6.9522 * shape. Shape 3 is a step. Shape 1 is 2t^2 and then 1 - 2(1 - t)^2.
2. Combining: 1 the greatest (on the scale shown), 2 adds after converting, 3 averages and then converts, 4 multiplies.
   Automation takes the place of the base value; modulators add to it.
3. Properties: 0 volume, 1 pitch (+-1 is +-24 semitones), 2 a parameter's value, 3 a snapshot's intensity, 4 fade,
   5 to 7 scatter, 8 probability, 11 start in %, 22 spawn rate, 29 how long the silence is, 1000+i an effect's parameter.
4. On curves over the timeline, x is a u32 frame kept in the bits of the float.
5. `MODB`: 0 AHDSR, 1 random, 3 LFO, 4 seek (a part of the range a second; 0 is at once; discrete parameters move by whole
   steps and where they go is rounded down).
6. A bus applies effect list 1, its volume, then list 2.
7. The mixer is automated by global parameters too; there are sends, and side chains go in `SCEF`.
8. The compressor hears the sum of the channels' power; the limiter, the loudest channel. Master: +5 dB, compressor
   -20/3.1/500/3000/+5, limiter 10 ms/-0.5/+10, linked.
9. 5.1 panning: C 0, FR 30, SR 110, SL 250, FL 330 degrees. Each pair plays the part of the arc it covers, from its middle,
   by 2D VBAP times (part / width of the pair); added up and normalised. Extent: max(least, 360 * r^2/(d^2 + r^2)). In
   stereo each channel is half a circle shrunk to the arc. In 5.1: FL 290-345, FR 15-70, C 345-15, SL 180-290, SR 70-180,
   and LFE is left alone. To stereo: L = FL + (C + SL)/sqrt(2).
10. Polyphony: `stealing` from 0 to 4, `cooldown` in seconds and silences in milliseconds.
11. VCAs bring a volume in the bank: `Mix_*` +3 dB; `Mix_Zombie_Thump` -6 dB.
12. `TRTL`: u32 length; u32 0x00010001; u16 marker 1; u32 out; u32 in; two lists of (track, curve), where it comes from and
    where it goes. The first goes on while it fades out; the second starts at length - in; the position stays still
    meanwhile and there is no other transition until the end.
13. The transmitter (effect 34) has four values: whether it sends or listens, the level in dB, the channel (0 to 31, shared
    by everything) and the speakers (-1, those there are). A sender lets its signal through as it is; a listener adds the
    channel's to its own. `World/Ambiance` sends rain, wind, birds and the rest on channels 0 to 9, and
    `World/Ambient/Door` and `World/Ambient/Window` listen to them: the outside coming in. Ours hears the block before.
