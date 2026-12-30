//! The clips of the animation files: read on every core, kept in the
//! compact form the players use, and once however many bodies play them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use pz_model::import::Format;
use pz_model::loader::load_animation;
use pz_model::SkinningData;

use crate::clip::AnimClip;
use crate::player::SharedRig;

/// What an animation file takes from the body it is read for: the numbers
/// and the parents of its bones.
#[derive(PartialEq)]
struct Bones {
    indices: HashMap<String, i32>,
    parents: Vec<i32>,
}

/// What the clips of a file are kept as. Another number whenever
/// [`load_animation`] or [`AnimClip`] take something else out of a file.
const FORM: u32 = 1;

impl Bones {
    fn of(body: &SkinningData) -> Self {
        Bones { indices: body.bone_indices.clone(), parents: body.skeleton_hierarchy.clone() }
    }

    /// The name of what is made of a file for these bones: all that
    /// [`load_animation`] takes from the body is in it.
    fn form(&self) -> String {
        let mut names: Vec<_> = self.indices.iter().collect();
        names.sort();
        // FNV-1a, the same in every start.
        let sum = format!("{names:?}{:?}", self.parents).bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        format!("clips {FORM} {sum:016x}")
    }
}

fn pack(clips: &[AnimClip]) -> Vec<u8> {
    let mut data = (clips.len() as u32).to_le_bytes().to_vec();
    clips.iter().for_each(|c| c.pack(&mut data));
    data
}

fn unpack(data: &[u8]) -> Option<Vec<AnimClip>> {
    let (n, mut data) = data.split_first_chunk::<4>()?;
    let clips = (0..u32::from_le_bytes(*n)).map(|_| AnimClip::unpack(&mut data)).collect::<Option<_>>()?;
    data.is_empty().then_some(clips)
}

/// The files read so far.
#[derive(Default)]
pub struct ClipLibrary {
    bones: Vec<Bones>,
    /// By the place of the bones in `bones`, and the file. (One that cannot
    /// be read has none, and is not read again.)
    files: HashMap<(usize, PathBuf), Vec<Rc<AnimClip>>>,
}

/// A file being read.
struct Reading {
    path: PathBuf,
    format: Format,
    clips: Vec<AnimClip>,
}

/// The clips of `files` for the bones of `body`, for a thread that goes
/// ahead of the game: see [`ClipLibrary::take_in`].
pub fn read(body: &SkinningData, files: &[(PathBuf, Format)]) -> Vec<(PathBuf, Vec<AnimClip>)> {
    let form = Bones::of(body).form();
    files.iter().map(|(path, format)| (path.clone(), clips_of(path, *format, body, &form))).collect()
}

/// The clips inside the mesh of a body, by their names.
pub type OwnClips = Vec<(String, AnimClip)>;

/// Takes them out of `body`: as they are kept, they are a tenth of what they
/// take as they come.
pub fn own_clips(body: &mut SkinningData) -> OwnClips {
    let own = std::mem::take(&mut body.animation_clips).into_iter();
    own.map(|(name, clip)| (name, as_kept(AnimClip::from_model(&clip)))).collect()
}

static NOBODY_LOOKS: AtomicBool = AtomicBool::new(false);

/// For a process that draws nothing: from here on, of each movement only
/// what carries the body and its head is kept. Arms, legs, fingers and
/// clothes are nine tenths of it.
pub fn nobody_looks() {
    NOBODY_LOOKS.store(true, Ordering::Relaxed);
}

fn carries_the_body(bone: &str) -> bool {
    ["Translation_Data", "Dummy01", "Bip01", "Bip01_Pelvis", "Bip01_Spine", "Bip01_Spine1", "Bip01_Neck", "Bip01_Head"]
        .iter()
        .any(|b| b.eq_ignore_ascii_case(bone))
}

fn as_kept(mut clip: AnimClip) -> AnimClip {
    if NOBODY_LOOKS.load(Ordering::Relaxed) && !clip.is_ragdoll {
        clip.keep_bones(carries_the_body);
    }
    clip
}

/// Those of one file.
fn clips_of(path: &Path, format: Format, body: &SkinningData, form: &str) -> Vec<AnimClip> {
    whole_clips_of(path, format, body, form).into_iter().map(as_kept).collect()
}

/// Those of another start are already worked out.
fn whole_clips_of(path: &Path, format: Format, body: &SkinningData, form: &str) -> Vec<AnimClip> {
    if let Some(clips) = pz_jobs::kept::made(path, form).and_then(|data| unpack(&data)) {
        return clips;
    }
    let Ok(data) = std::fs::read(path) else { return Vec::new() };
    let Ok(clips) = load_animation(&data, format, Some(body)) else { return Vec::new() };
    let clips: Vec<AnimClip> = clips.values().map(AnimClip::from_model).collect();
    pz_jobs::kept::keep_made(path, form, pack(&clips));
    clips
}

impl ClipLibrary {
    /// The rig of `body`, with its own clips and those of `files`. Of the
    /// clips with the same name, the last stays.
    pub fn rig(&mut self, mut body: SkinningData, files: &[(PathBuf, Format)]) -> Rc<SharedRig> {
        let own = own_clips(&mut body);
        self.rig_with(body, own, files)
    }

    /// [`Self::rig`], with the [`own_clips`] of `body` already taken.
    pub fn rig_with(&mut self, body: SkinningData, own: OwnClips, files: &[(PathBuf, Format)]) -> Rc<SharedRig> {
        let mut clips: HashMap<String, Rc<AnimClip>> = own.into_iter().map(|(name, c)| (name, Rc::new(c))).collect();
        let of = self.place_of(&body);
        let mut reading: Vec<Reading> = Vec::new();
        for (path, format) in files {
            let known = self.files.entry((of, path.clone()));
            known.or_insert_with(|| {
                reading.push(Reading { path: path.clone(), format: *format, clips: Vec::new() });
                Vec::new()
            });
        }
        let form = self.bones[of].form();
        pz_jobs::for_each(&mut reading, 1, |file| file.clips = clips_of(&file.path, file.format, &body, &form));
        self.take_in(&body, reading.into_iter().map(|file| (file.path, file.clips)).collect());
        for (path, _) in files {
            let of_file = &self.files[&(of, path.clone())];
            clips.extend(of_file.iter().map(|c| (c.name.clone(), c.clone())));
        }
        SharedRig::with_clips(Rc::new(body), clips)
    }

    /// The bones of `body` among those known.
    fn place_of(&mut self, body: &SkinningData) -> usize {
        let bones = Bones::of(body);
        self.bones.iter().position(|b| *b == bones).unwrap_or_else(|| {
            self.bones.push(bones);
            self.bones.len() - 1
        })
    }

    /// Keeps what another thread has [`read`] for `body`.
    pub fn take_in(&mut self, body: &SkinningData, clips: Vec<(PathBuf, Vec<AnimClip>)>) {
        let of = self.place_of(body);
        for (path, clips) in clips {
            self.files.insert((of, path), clips.into_iter().map(Rc::new).collect());
        }
    }

    /// How many clips it holds, and the bytes they take.
    pub fn size(&self) -> (usize, usize) {
        let clips = || self.files.values().flatten();
        (clips().count(), clips().map(|c| c.memory()).sum())
    }
}
