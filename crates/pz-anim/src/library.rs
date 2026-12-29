//! The clips of the animation files: read on every core, kept in the
//! compact form the players use, and once however many bodies play them.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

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

impl ClipLibrary {
    /// The rig of `body`, with its own clips and those of `files`. Of the
    /// clips with the same name, the last stays.
    pub fn rig(&mut self, mut body: SkinningData, files: &[(PathBuf, Format)]) -> Rc<SharedRig> {
        let mut clips: HashMap<String, Rc<AnimClip>> =
            std::mem::take(&mut body.animation_clips).into_iter().map(|(name, c)| (name, Rc::new(AnimClip::from_model(&c)))).collect();
        let bones = Bones { indices: body.bone_indices.clone(), parents: body.skeleton_hierarchy.clone() };
        let of = self.bones.iter().position(|b| *b == bones).unwrap_or_else(|| {
            self.bones.push(bones);
            self.bones.len() - 1
        });
        let mut reading: Vec<Reading> = Vec::new();
        for (path, format) in files {
            let known = self.files.entry((of, path.clone()));
            known.or_insert_with(|| {
                reading.push(Reading { path: path.clone(), format: *format, clips: Vec::new() });
                Vec::new()
            });
        }
        // Those of another start are already worked out.
        let form = self.bones[of].form();
        pz_jobs::for_each(&mut reading, 1, |file| {
            if let Some(clips) = pz_jobs::kept::made(&file.path, &form).and_then(|data| unpack(&data)) {
                file.clips = clips;
                return;
            }
            let Ok(data) = std::fs::read(&file.path) else { return };
            if let Ok(clips) = load_animation(&data, file.format, Some(&body)) {
                file.clips = clips.values().map(AnimClip::from_model).collect();
                pz_jobs::kept::keep_made(&file.path, &form, pack(&file.clips));
            }
        });
        for file in reading {
            self.files.insert((of, file.path), file.clips.into_iter().map(Rc::new).collect());
        }
        for (path, _) in files {
            let of_file = &self.files[&(of, path.clone())];
            clips.extend(of_file.iter().map(|c| (c.name.clone(), c.clone())));
        }
        SharedRig::with_clips(Rc::new(body), clips)
    }

    /// How many clips it holds, and the bytes they take.
    pub fn size(&self) -> (usize, usize) {
        let clips = || self.files.values().flatten();
        (clips().count(), clips().map(|c| c.memory()).sum())
    }
}
