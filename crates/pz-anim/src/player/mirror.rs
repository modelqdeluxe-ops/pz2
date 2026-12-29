//! A character that plays on another computer: what shows of its tracks
//! ([`AnimationPlayer::looks`]) and how to show the same here
//! ([`AnimationPlayer::mirror`]), without the state machine that chose them.

use super::AnimationPlayer;
use crate::math::pzmath;
use crate::track::TrackId;
use crate::BoneAxis;

/// What shows of a track.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackLook {
    /// [`clip_mark`] of the clip.
    pub clip: u32,
    /// Seconds into the clip.
    pub time: f32,
    pub speed: f32,
    /// All of it: the fades and the blend field too.
    pub weight: f32,
    pub depth: i8,
    pub priority: i8,
    pub looping: bool,
    pub reverse: bool,
    /// The bone that moves the body, whose movement is not the pose's.
    pub deferred_bone: Option<u8>,
    pub deferred_axis: u8,
    pub deferred_rotation: bool,
    /// Of each bone, 255 for all; empty: every bone, whole.
    pub bones: Vec<u8>,
}

/// Where the body looks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facing {
    pub angle: f32,
    pub twist: f32,
    pub shoulders: f32,
    /// How much of the twist the back takes; 0 when it does not turn.
    pub back: f32,
    pub aiming: bool,
}

/// A clip told by its name, short.
pub fn clip_mark(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// What a player shows for somebody else.
#[derive(Default)]
pub(super) struct Mirror {
    /// The weight each track goes to.
    tracks: Vec<(TrackId, f32)>,
    facing: Facing,
}

/// How long a change of the weights takes: about what goes by between two
/// messages.
const CHANGE: f32 = 0.12;
/// Further than this from where it should be, a track jumps there.
const APART: f32 = 0.2;

impl AnimationPlayer {
    /// What shows of the tracks. A body that falls by itself has none for
    /// that ([`Self::is_ragdolling`]).
    pub fn looks(&self) -> Vec<TrackLook> {
        self.shown_tracks()
            .filter_map(|t| {
                let clip = t.current_clip.as_ref()?;
                let bones = if t.has_bone_mask() {
                    (0..self.skeleton.num_bones()).map(|b| (t.bone_weight(b).clamp(0.0, 1.0) * 255.0) as u8).collect()
                } else {
                    Vec::new()
                };
                Some(TrackLook {
                    clip: clip_mark(&clip.name),
                    time: t.current_time_value(),
                    speed: t.speed_delta(),
                    weight: t.blend_weight(),
                    depth: t.layer_depth.clamp(-128, 127) as i8,
                    priority: t.priority.clamp(-128, 127) as i8,
                    looping: t.is_looping(),
                    reverse: t.reverse,
                    deferred_bone: u8::try_from(t.deferred_movement_bone_idx()).ok(),
                    deferred_axis: u8::from(t.deferred_axis() == BoneAxis::Z),
                    deferred_rotation: t.use_deferred_rotation(),
                    bones,
                })
            })
            .collect()
    }

    /// Those of [`Self::looks`].
    pub fn shown_tracks(&self) -> impl Iterator<Item = &crate::track::AnimationTrack> {
        self.tracks.iter().filter(|t| t.is_playing && !t.is_ragdoll() && t.blend_weight() > 0.001)
    }

    pub fn facing(&self) -> Facing {
        let back = if self.character_allows_twist { self.shoulder_twist_weight } else { 0.0 };
        Facing { angle: self.angle, twist: self.twist_angle, shoulders: self.shoulder_twist_angle, back, aiming: self.is_aiming }
    }

    pub fn is_mirror(&self) -> bool {
        self.mirror.is_some()
    }

    /// From now on this shows what somebody else's player does: `looks` and
    /// `facing` as they are now. [`Self::update`] goes on from there until
    /// the next ones.
    pub fn mirror(&mut self, looks: &[TrackLook], facing: Facing) {
        let new = self.mirror.is_none();
        let mut mirror = self.mirror.take().unwrap_or_default();
        mirror.facing = facing;
        self.is_aiming = facing.aiming;
        self.character_allows_twist = facing.back > 0.0;
        self.shoulder_twist_weight = facing.back;
        if new {
            (self.angle, self.twist_angle, self.shoulder_twist_angle) = (facing.angle, facing.twist, facing.shoulders);
            self.tracks.clear();
        }
        let mut wanted: Vec<(TrackId, f32)> = Vec::with_capacity(looks.len());
        for look in looks {
            let same = self.tracks.iter().find(|t| {
                t.current_clip.as_ref().is_some_and(|c| clip_mark(&c.name) == look.clip)
                    && t.layer_depth == i32::from(look.depth)
                    && t.has_bone_mask() != look.bones.is_empty()
                    && !wanted.iter().any(|w| w.0 == t.id)
            });
            let id = match same.map(|t| t.id) {
                Some(id) => id,
                None => {
                    let Some(clip) = self.rig.clip_marked(look.clip) else { continue };
                    let id = self.start_clip(clip, look.looping, 0.0);
                    let first = new;
                    let Some(t) = self.track_mut(id) else { continue };
                    t.set_current_time_value(look.time);
                    t.set_previous_time_value(look.time);
                    t.set_blend_weight(if first { look.weight } else { 0.0 });
                    id
                }
            };
            let Some(t) = self.track_mut(id) else { continue };
            let length = t.get_duration().max(0.01);
            let mut away = look.time - t.current_time_value();
            if look.looping {
                away -= (away / length).round() * length;
            }
            // A little off it runs faster or slower until the next one.
            if away.abs() > APART {
                t.set_current_time_value(look.time);
                t.set_previous_time_value(look.time);
                away = 0.0;
            }
            t.set_speed_delta(look.speed + if look.speed == 0.0 { 0.0 } else { away / CHANGE * 0.5 });
            if look.speed == 0.0 {
                t.set_current_time_value(look.time);
            }
            t.reverse = look.reverse;
            t.priority = i32::from(look.priority);
            t.layer_depth = i32::from(look.depth);
            t.set_deferred_bone(look.deferred_bone.map(usize::from), if look.deferred_axis == 1 { BoneAxis::Z } else { BoneAxis::Y });
            t.set_use_deferred_rotation(look.deferred_rotation);
            t.set_weights_by_bone(&look.bones);
            wanted.push((id, look.weight));
        }
        for t in &self.tracks {
            if !wanted.iter().any(|w| w.0 == t.id) {
                wanted.push((t.id, 0.0));
            }
        }
        mirror.tracks = wanted;
        self.mirror = Some(mirror);
    }

    /// Only where it looks has changed.
    pub fn mirror_faces(&mut self, facing: Facing) {
        if let Some(m) = self.mirror.as_mut() {
            m.facing = facing;
        }
    }

    /// The weights and the angles a step nearer to what is shown.
    pub(super) fn follow_mirror(&mut self, dt: f32) {
        let Some(mirror) = self.mirror.take() else { return };
        let part = (dt / CHANGE).clamp(0.0, 1.0);
        let mut gone = Vec::new();
        for (id, to) in &mirror.tracks {
            let Some(t) = self.tracks.iter_mut().find(|t| t.id == *id) else { continue };
            let now = t.blend_weight();
            let step = (dt / CHANGE).max(0.0);
            let next = if now < *to { (now + step).min(*to) } else { (now - step).max(*to) };
            t.set_blend_weight(next);
            if *to <= 0.0 && next <= 0.001 {
                gone.push(*id);
            }
        }
        self.tracks.retain(|t| !gone.contains(&t.id));
        let to = mirror.facing;
        self.angle += pzmath::get_closest_angle(self.angle, to.angle) * part;
        self.twist_angle += pzmath::get_closest_angle(self.twist_angle, to.twist) * part;
        self.shoulder_twist_angle += pzmath::get_closest_angle(self.shoulder_twist_angle, to.shoulders) * part;
        (self.target_angle, self.target_twist_angle) = (self.angle, 0.0);
        self.mirror = Some(mirror);
    }
}
