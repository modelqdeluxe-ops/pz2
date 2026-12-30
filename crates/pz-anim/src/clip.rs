//! `AnimationClip` and `Keyframe` as the sampler uses them: keyframes
//! by bone, with the duplicate last frame dropped unless the clip
//! keeps it (`keepLastFrame`).

use std::cell::Cell;

use crate::math::{pzmath, Quaternion, Vector2, Vector3f};
use crate::BoneAxis;

/// The original sizes its per-bone tables to 60 bones.
pub const MAX_BONES: usize = 60;

/// `Keyframe`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keyframe {
    pub bone: i32,
    pub time: f32,
    pub position: Vector3f,
    pub rotation: Quaternion,
    pub scale: Vector3f,
}

impl Keyframe {
    pub fn identity() -> Keyframe {
        Keyframe { bone: 0, time: -1.0, position: Vector3f::ZERO, rotation: Quaternion::IDENTITY, scale: Vector3f::ONE }
    }

    pub fn from_model(k: &pz_model::Keyframe) -> Keyframe {
        Keyframe {
            bone: k.bone,
            time: k.time,
            position: Vector3f::from_array(k.position),
            rotation: Quaternion::from_model(k.rotation),
            scale: Vector3f::from_array(k.scale),
        }
    }
}

/// Where the values of one bone are among a clip's, and how far apart: 0
/// where every keyframe has the same.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Values {
    first: u32,
    step: u32,
}

impl Values {
    fn at(self, keyframe: usize) -> usize {
        self.first as usize + keyframe * self.step as usize
    }
}

/// The keyframes of one bone.
#[derive(Clone, Copy, Debug, Default)]
struct BoneKeys {
    len: u32,
    times: Values,
    positions: Values,
    rotations: Values,
    scales: Values,
}

/// `AnimationClip`. The game has thousands, of some thousands of keyframes
/// each, but in most of them a bone only turns, and every bone has the same
/// times: what repeats is kept once.
#[derive(Clone, Debug)]
pub struct AnimClip {
    pub name: String,
    pub is_ragdoll: bool,
    pub keep_last_frame: bool,
    pub duration: f32,
    bones: Vec<BoneKeys>,
    bone_names: Vec<Box<str>>,
    times: Vec<f32>,
    /// Positions and scales.
    vectors: Vec<Vector3f>,
    rotations: Vec<Quaternion>,
    /// `isRagdollSimulationActive`: set by the ragdoll controller while it
    /// writes the simulated pose into this (ragdoll) clip.
    ragdoll_simulation_active: Cell<bool>,
}

/// `getBoneFramesAt`: the keyframes of a bone.
#[derive(Clone, Copy, Debug)]
pub struct BoneFrames<'a> {
    clip: &'a AnimClip,
    keys: BoneKeys,
}

impl BoneFrames<'_> {
    pub fn len(&self) -> usize {
        self.keys.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn time(&self, i: usize) -> f32 {
        self.clip.times[self.keys.times.at(i)]
    }

    pub fn position(&self, i: usize) -> Vector3f {
        self.clip.vectors[self.keys.positions.at(i)]
    }

    pub fn rotation(&self, i: usize) -> Quaternion {
        self.clip.rotations[self.keys.rotations.at(i)]
    }

    pub fn scale(&self, i: usize) -> Vector3f {
        self.clip.vectors[self.keys.scales.at(i)]
    }

    /// `Keyframe.lerp(a, b, time, pos, rot, scale)`.
    pub fn lerp(&self, a: usize, b: usize, time: f32) -> (Vector3f, Quaternion, Vector3f) {
        let (ta, tb) = (self.time(a), self.time(b));
        if tb == ta {
            return (self.position(b), self.rotation(b), self.scale(b));
        }
        let del = (time - ta) / (tb - ta);
        (
            pzmath::lerp_v3(self.position(a), self.position(b), del),
            pzmath::slerp(self.rotation(a), self.rotation(b), del),
            pzmath::lerp_v3(self.scale(a), self.scale(b), del),
        )
    }
}

fn bits(v: Vector3f) -> [u32; 3] {
    [v.x, v.y, v.z].map(f32::to_bits)
}

fn turn_bits(q: Quaternion) -> [u32; 4] {
    [q.x, q.y, q.z, q.w].map(f32::to_bits)
}

/// Adds `values` to `all`, or the first alone if the others are the same.
fn store<T: Copy, B: PartialEq>(all: &mut Vec<T>, values: impl ExactSizeIterator<Item = T> + Clone, bits: impl Fn(T) -> B, once: bool) -> Values {
    let first = all.len() as u32;
    let still = once && values.clone().next().is_some_and(|v| values.clone().all(|w| bits(w) == bits(v)));
    all.extend(values.take(if still { 1 } else { usize::MAX }));
    Values { first, step: u32::from(!still) }
}

impl AnimClip {
    /// `names`: the bone's of each keyframe.
    pub fn new(name: &str, duration: f32, keyframes: Vec<Keyframe>, names: Vec<String>, keep_last_frame: bool, is_ragdoll: bool) -> AnimClip {
        AnimClip::build(name, duration, &keyframes, |i| names.get(i).map_or("", String::as_str), keep_last_frame, is_ragdoll)
    }

    pub fn from_model(c: &pz_model::AnimationClip) -> AnimClip {
        let keyframes: Vec<Keyframe> = c.keyframes.iter().map(Keyframe::from_model).collect();
        AnimClip::build(&c.name, c.duration, &keyframes, |i| &c.keyframes[i].bone_name, c.keep_last_frame, c.is_ragdoll)
    }

    fn build<'a>(name: &str, duration: f32, keyframes: &[Keyframe], bone_name: impl Fn(usize) -> &'a str, keep_last_frame: bool, is_ragdoll: bool) -> AnimClip {
        let mut clip = AnimClip {
            name: name.to_string(),
            is_ragdoll,
            keep_last_frame,
            duration,
            bones: Vec::new(),
            bone_names: Vec::new(),
            times: Vec::new(),
            vectors: Vec::new(),
            rotations: Vec::new(),
            ragdoll_simulation_active: Cell::new(false),
        };
        // `recalculateKeyframesByBoneIndex`: each bone's, in the clip's order.
        let mut order: Vec<usize> = (0..keyframes.len()).filter(|&i| keyframes[i].bone >= 0).collect();
        order.sort_by_key(|&i| keyframes[i].bone);
        for of_bone in order.chunk_by(|&a, &b| keyframes[a].bone == keyframes[b].bone) {
            let bone = keyframes[of_bone[0]].bone as usize;
            clip.bones.resize(bone, BoneKeys::default());
            clip.bone_names.resize(bone, "".into());
            let popped = usize::from(!keep_last_frame && of_bone.len() > 1);
            let keys = of_bone[..of_bone.len() - popped].iter().map(|&i| &keyframes[i]);
            // A ragdoll's clip is written over and over ([`Self::edit_bone_frames`]).
            let once = !is_ragdoll;
            let known = clip.bones.last().copied().filter(|b| once && b.len as usize == keys.len());
            let same_times = known.filter(|b| keys.clone().enumerate().all(|(i, k)| clip.times[b.times.at(i)].to_bits() == k.time.to_bits()));
            clip.bones.push(BoneKeys {
                len: keys.len() as u32,
                times: match same_times {
                    Some(b) => b.times,
                    None => store(&mut clip.times, keys.clone().map(|k| k.time), f32::to_bits, false),
                },
                positions: store(&mut clip.vectors, keys.clone().map(|k| k.position), bits, once),
                rotations: store(&mut clip.rotations, keys.clone().map(|k| k.rotation), turn_bits, once),
                scales: store(&mut clip.vectors, keys.map(|k| k.scale), bits, once),
            });
            clip.bone_names.push(bone_name(of_bone[0]).into());
        }
        clip.bones.shrink_to_fit();
        clip.bone_names.shrink_to_fit();
        clip.times.shrink_to_fit();
        clip.vectors.shrink_to_fit();
        clip.rotations.shrink_to_fit();
        clip
    }

    /// Forgets how the bones that `keep` does not name move: they stay as
    /// the body has them.
    pub fn keep_bones(&mut self, keep: impl Fn(&str) -> bool) {
        let (mut times, mut vectors, mut rotations) = (Vec::new(), Vec::new(), Vec::new());
        let mut same_times = None;
        for (keys, name) in self.bones.iter_mut().zip(&mut self.bone_names) {
            if !keep(name) {
                (*keys, *name) = (BoneKeys::default(), "".into());
                continue;
            }
            let n = keys.len as usize;
            fn take<T: Copy>(from: &[T], to: &mut Vec<T>, values: Values, n: usize) -> Values {
                let first = to.len() as u32;
                to.extend((0..if values.step == 0 { n.min(1) } else { n }).map(|i| from[values.at(i)]));
                Values { first, ..values }
            }
            let of = (keys.times, n);
            keys.times = match same_times {
                Some((known, taken)) if known == of => taken,
                _ => take(&self.times, &mut times, keys.times, n),
            };
            same_times = Some((of, keys.times));
            keys.positions = take(&self.vectors, &mut vectors, keys.positions, n);
            keys.rotations = take(&self.rotations, &mut rotations, keys.rotations, n);
            keys.scales = take(&self.vectors, &mut vectors, keys.scales, n);
        }
        let used = self.bones.iter().rposition(|b| b.len > 0).map_or(0, |last| last + 1);
        self.bones.truncate(used);
        self.bone_names.truncate(used);
        self.bones.shrink_to_fit();
        self.bone_names.shrink_to_fit();
        times.shrink_to_fit();
        vectors.shrink_to_fit();
        rotations.shrink_to_fit();
        (self.times, self.vectors, self.rotations) = (times, vectors, rotations);
    }

    /// Everything it is, to have it again with [`Self::unpack`] and without
    /// reading the file of the game, which is text and seven times larger.
    pub fn pack(&self, out: &mut Vec<u8>) {
        let num = |out: &mut Vec<u8>, n: usize| out.extend((n as u32).to_le_bytes());
        let text = |out: &mut Vec<u8>, s: &str| {
            num(out, s.len());
            out.extend(s.as_bytes());
        };
        text(out, &self.name);
        out.extend([u8::from(self.is_ragdoll), u8::from(self.keep_last_frame)]);
        out.extend(self.duration.to_le_bytes());
        num(out, self.bones.len());
        for (b, name) in self.bones.iter().zip(&self.bone_names) {
            num(out, b.len as usize);
            for v in [b.times, b.positions, b.rotations, b.scales] {
                num(out, v.first as usize);
                num(out, v.step as usize);
            }
            text(out, name);
        }
        for n in [self.times.len(), self.vectors.len(), self.rotations.len()] {
            num(out, n);
        }
        out.extend(self.times.iter().flat_map(|t| t.to_le_bytes()));
        out.extend(self.vectors.iter().flat_map(|v| [v.x, v.y, v.z]).flat_map(f32::to_le_bytes));
        out.extend(self.rotations.iter().flat_map(|r| [r.x, r.y, r.z, r.w]).flat_map(f32::to_le_bytes));
    }

    /// The next one [`Self::pack`] put in `data`. `None` if it is not whole.
    pub fn unpack(data: &mut &[u8]) -> Option<AnimClip> {
        fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
            let (a, rest) = data.split_at_checked(n)?;
            *data = rest;
            Some(a)
        }
        fn num(data: &mut &[u8]) -> Option<u32> {
            Some(u32::from_le_bytes(take(data, 4)?.try_into().ok()?))
        }
        fn text(data: &mut &[u8]) -> Option<String> {
            let n = num(data)? as usize;
            String::from_utf8(take(data, n)?.to_vec()).ok()
        }
        fn floats<'a, const N: usize>(data: &mut &'a [u8], n: usize) -> Option<impl ExactSizeIterator<Item = [f32; N]> + 'a> {
            let all = take(data, n.checked_mul(4 * N)?)?;
            Some(all.chunks_exact(4 * N).map(|c| std::array::from_fn(|i| f32::from_le_bytes([c[4 * i], c[4 * i + 1], c[4 * i + 2], c[4 * i + 3]]))))
        }
        let name = text(data)?;
        let flags = take(data, 2)?;
        let duration = f32::from_bits(num(data)?);
        let n = num(data)? as usize;
        let (mut bones, mut bone_names) = (Vec::with_capacity(n.min(1 << 10)), Vec::with_capacity(n.min(1 << 10)));
        for _ in 0..n {
            let len = num(data)?;
            let mut value = || Some(Values { first: num(data)?, step: num(data)? });
            let [times, positions, rotations, scales] = [value()?, value()?, value()?, value()?];
            bones.push(BoneKeys { len, times, positions, rotations, scales });
            bone_names.push(text(data)?.into());
        }
        let [times, vectors, rotations] = [num(data)? as usize, num(data)? as usize, num(data)? as usize];
        let clip = AnimClip {
            name,
            is_ragdoll: flags[0] != 0,
            keep_last_frame: flags[1] != 0,
            duration,
            bones,
            bone_names,
            times: floats::<1>(data, times)?.map(|[t]| t).collect(),
            vectors: floats::<3>(data, vectors)?.map(Vector3f::from_array).collect(),
            rotations: floats::<4>(data, rotations)?.map(|[x, y, z, w]| Quaternion { x, y, z, w }).collect(),
            ragdoll_simulation_active: Cell::new(false),
        };
        let inside = |v: Values, len: u32, of: usize| len == 0 || v.at(len as usize - 1) < of;
        let whole = clip.bones.iter().all(|b| {
            inside(b.times, b.len, clip.times.len())
                && inside(b.positions, b.len, clip.vectors.len())
                && inside(b.scales, b.len, clip.vectors.len())
                && inside(b.rotations, b.len, clip.rotations.len())
        });
        whole.then_some(clip)
    }

    /// `isRagdollSimulationActive`.
    pub fn is_ragdoll_simulation_active(&self) -> bool {
        self.ragdoll_simulation_active.get()
    }

    /// `setRagdollSimulationActive`.
    pub fn set_ragdoll_simulation_active(&self, v: bool) {
        self.ragdoll_simulation_active.set(v);
    }

    /// Edits the keyframes of one bone of a ragdoll's clip in place, in clip
    /// order (the original mutates the shared `Keyframe` objects of
    /// `getKeyframesForBone` / `getBoneFramesAt`).
    pub fn edit_bone_frames(&mut self, bone: usize, f: impl FnOnce(&mut [&mut Keyframe])) {
        debug_assert!(self.is_ragdoll, "{}: the keyframes of other clips share their values", self.name);
        let Some(keys) = self.bones.get(bone).copied() else { return f(&mut []) };
        let frames = BoneFrames { clip: self, keys };
        let mut edited: Vec<Keyframe> = (0..frames.len())
            .map(|i| Keyframe { bone: bone as i32, time: frames.time(i), position: frames.position(i), rotation: frames.rotation(i), scale: frames.scale(i) })
            .collect();
        f(&mut edited.iter_mut().collect::<Vec<_>>());
        for (i, k) in edited.iter().enumerate() {
            self.times[keys.times.at(i)] = k.time;
            self.vectors[keys.positions.at(i)] = k.position;
            self.rotations[keys.rotations.at(i)] = k.rotation;
            self.vectors[keys.scales.at(i)] = k.scale;
        }
    }

    /// `getBoneFramesAt`.
    pub fn bone_frames(&self, bone: usize) -> BoneFrames<'_> {
        // The original's table ends there.
        let keys = self.bones.get(bone).filter(|_| bone < MAX_BONES).copied().unwrap_or_default();
        BoneFrames { clip: self, keys }
    }

    /// The first and the last position of a bone.
    fn first_and_last(&self, bone_name: &str) -> Option<(Vector3f, Vector3f)> {
        let mut named = self.bones.iter().zip(&self.bone_names).filter(|(b, n)| b.len > 0 && n.eq_ignore_ascii_case(bone_name));
        let (first, _) = named.next()?;
        let last = named.last().map_or(first, |(b, _)| b);
        Some((self.vectors[first.positions.at(0)], self.vectors[last.positions.at(last.len as usize - 1)]))
    }

    /// The bytes its keyframes take.
    pub fn memory(&self) -> usize {
        use std::mem::size_of_val;
        size_of_val(&self.bones[..]) + size_of_val(&self.times[..]) + size_of_val(&self.vectors[..]) + size_of_val(&self.rotations[..])
    }

    /// `getTotalTranslation`.
    pub fn total_translation(&self, bone_name: &str, axis: BoneAxis) -> Vector2 {
        let Some((first, last)) = self.first_and_last(bone_name) else {
            return Vector2::default();
        };
        let x = last.x - first.x;
        let y = if axis == BoneAxis::Y { -last.z + first.z } else { last.y - first.y };
        Vector2::new(x, y)
    }

    /// `getTranslationLength`.
    pub fn translation_length(&self, bone_name: &str, axis: BoneAxis) -> f32 {
        let v = self.total_translation(bone_name, axis);
        ((v.x * v.x + v.y * v.y) as f64).sqrt() as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_a_movement_only_some_bones_can_be_kept() {
        let names = ["Dummy01", "Bip01", "Bip01_L_Hand", "Bip01_Head", "Bip01_R_Foot"];
        let mut keyframes = Vec::new();
        for bone in 0..names.len() as i32 {
            for frame in 0..4 {
                let v = (bone * 10 + frame) as f32;
                keyframes.push(Keyframe { bone, time: frame as f32 * 0.1, position: Vector3f { x: v, y: 0.0, z: 1.0 }, ..Keyframe::identity() });
            }
        }
        let of_bone: Vec<String> = keyframes.iter().map(|k| names[k.bone as usize].to_string()).collect();
        let whole = AnimClip::new("Walk", 0.3, keyframes, of_bone, true, false);
        let mut clip = whole.clone();
        clip.keep_bones(|b| b != "Bip01_L_Hand" && b != "Bip01_R_Foot");
        assert!(clip.vectors.len() < whole.vectors.len() && clip.bones.len() == 4);
        for (bone, kept) in [(0, true), (1, true), (2, false), (3, true), (4, false)] {
            let (of, all) = (clip.bone_frames(bone), whole.bone_frames(bone));
            assert_eq!(of.len(), if kept { 4 } else { 0 });
            assert!((0..of.len()).all(|i| of.time(i) == all.time(i) && of.position(i) == all.position(i) && of.scale(i) == all.scale(i)));
        }
        let mut packed = Vec::new();
        clip.pack(&mut packed);
        assert!(AnimClip::unpack(&mut packed.as_slice()).is_some());
    }
}
