//! What the computers of a game say to each other. The host's world is the
//! one that counts; the others play in a copy of it.

use super::sounds::Done;
use super::wounds::{Body, Treatment};
use pz_lua_api::bind_eat::elsewhere::Heard;
use super::animals::{AnimalNow, ZonesNow};
use super::cars::{CarNow, Crash};
use super::sky::{Clock, Sky, Thunder};
use pz_lua_api::chat::company::Said;
use pz_lua_api::shared_world::healing::Medical;
use pz_lua_api::shared_world::Blast;
use super::squares::SquareNow;
use super::wire::{get_angle, put_angle, wire_enum, wire_struct, Bytes, Wire};
use pz_anim::player::mirror::{Facing, TrackLook};
use pz_characters::character::animal::hurt::AnimalAttack;
use pz_characters::character::elsewhere::{Blow, Grab, Push};
use pz_lua_api::live_animals::Asked;
use pz_vehicles::elsewhere::Motion;

/// Both ends must speak the same: it goes up with every change here.
pub const VERSION: u32 = 6;

/// The most a whole character, a chunk or a file may be, unpacked.
pub const MOST: usize = 64 << 20;

/// The most of a list of what moves that goes in one datagram.
pub const DATAGRAM: usize = 1100;

wire_struct! {
    /// How somebody's body is.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Look {
        pub facing: Facing,
        pub tracks: Vec<TrackLook>,
    }
}

impl Wire for Facing {
    fn put(&self, out: &mut Vec<u8>) {
        let turned = self.twist != 0.0 || self.shoulders != 0.0;
        out.push(u8::from(turned) | u8::from(self.aiming) << 1 | u8::from(self.back > 0.0) << 2);
        put_angle(self.angle, out);
        if turned {
            put_angle(self.twist, out);
            put_angle(self.shoulders, out);
        }
        if self.back > 0.0 {
            out.push((self.back.min(1.0) * 255.0).ceil() as u8);
        }
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let flags = u8::get(from)?;
        let angle = get_angle(from)?;
        let (twist, shoulders) = if flags & 1 != 0 { (get_angle(from)?, get_angle(from)?) } else { (0.0, 0.0) };
        let back = if flags & 4 != 0 { f32::from(u8::get(from)?) / 255.0 } else { 0.0 };
        Some(Facing { angle, twist, shoulders, back, aiming: flags & 2 != 0 })
    }
}

impl Wire for TrackLook {
    fn put(&self, out: &mut Vec<u8>) {
        self.clip.put(out);
        ((self.time.clamp(0.0, 65.0) * 1000.0) as u16).put(out);
        ((self.speed.clamp(-30.0, 30.0) * 1000.0) as i16).put(out);
        out.push((self.weight.clamp(0.0, 1.0) * 255.0).ceil() as u8);
        self.depth.put(out);
        self.priority.put(out);
        let masked = !self.bones.is_empty();
        let bits = [self.looping, self.reverse, self.deferred_axis == 1, self.deferred_rotation, masked];
        out.push(bits.iter().enumerate().map(|(i, b)| u8::from(*b) << i).sum());
        out.push(self.deferred_bone.unwrap_or(255));
        if masked {
            Bytes(self.bones.clone()).put(out);
        }
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let clip = u32::get(from)?;
        let time = f32::from(u16::get(from)?) / 1000.0;
        let speed = f32::from(i16::get(from)?) / 1000.0;
        let weight = f32::from(u8::get(from)?) / 255.0;
        let (depth, priority) = (i8::get(from)?, i8::get(from)?);
        let bits = u8::get(from)?;
        let is = |i: u8| bits & (1 << i) != 0;
        let bone = u8::get(from)?;
        let bones = if is(4) { Bytes::get(from)?.0 } else { Vec::new() };
        Some(TrackLook {
            clip,
            time,
            speed,
            weight,
            depth,
            priority,
            looping: is(0),
            reverse: is(1),
            deferred_bone: (bone != 255).then_some(bone),
            deferred_axis: u8::from(is(2)),
            deferred_rotation: is(3),
            bones,
        })
    }
}

wire_struct! {
    /// Where a player is and what they do.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Here {
        /// Grows: one that comes late is of no use.
        pub turn: u32,
        pub at: (f32, f32, f32),
        /// Where they look.
        pub forward: (f32, f32),
        /// [`doing`].
        pub doing: u32,
        pub health: f32,
        /// `hitReaction`: what a zombie that has them goes by.
        pub reaction: String,
        /// The vehicle and the seat.
        pub seat: Option<(i16, i32)>,
        pub look: Look,
    }
}

/// The bits of [`Here::doing`].
pub mod doing {
    pub const AIMING: u32 = 1;
    pub const SNEAKING: u32 = 1 << 1;
    pub const RUNNING: u32 = 1 << 2;
    pub const SPRINTING: u32 = 1 << 3;
    pub const MOVING: u32 = 1 << 4;
    pub const ON_FLOOR: u32 = 1 << 5;
    pub const ASLEEP: u32 = 1 << 6;
    pub const SITTING: u32 = 1 << 7;
    pub const DEAD: u32 = 1 << 8;
    pub const HIDDEN: u32 = 1 << 9;
    pub const CLIMBING: u32 = 1 << 10;
    pub const ATTACKING: u32 = 1 << 11;
    pub const BURNING: u32 = 1 << 12;
}

wire_enum! {
    /// What who joins says.
    #[derive(Clone, Debug, PartialEq)]
    pub enum ToHost {
        /// First of all. `key` is only theirs: nobody else can be called so.
        0 Hello { version: u32, name: String, key: String },
        /// The files are in place, and the map around that chunk is wanted.
        1 Enter { wx: i32, wy: i32 },
        2 Want { wx: i32, wy: i32 },
        3 Left { wx: i32, wy: i32 },
        /// The whole character, as a save keeps it.
        4 Person { data: Bytes },
        5 Here { here: Here },
        /// The zombies that have noticed them.
        6 Noticed { list: Vec<u16> },
        7 Struck { blow: Blow },
        8 Pushed { push: Push },
        /// Something that is heard around them.
        9 Loud { noise: Loud },
        /// A square they have changed.
        10 Square { now: SquareNow },
        /// A car they have changed.
        11 Car { now: CarNow },
        /// One they have taken away for good.
        12 NoCar { id: i16 },
        /// How those they drive go.
        13 Drive { turn: u32, list: Vec<(i16, Motion)> },
        /// One that is told of and is not there.
        14 WhichCar { id: i16 },
        15 Crashes { crash: Crash },
        /// An animal they have done something to, or put there.
        16 Animal { now: AnimalNow },
        /// One they have taken.
        17 NoAnimal { id: i32 },
        18 Asks { asked: Asked },
        19 Zones { zones: ZonesNow },
        /// What is thrown has gone off; what lies there is to.
        20 Blasts { blast: Blast },
        21 Says { said: Said },
        /// Our body, for who is by us.
        22 Body { body: Body },
        /// To look at the wounds of `patient`: asked, or answered.
        23 Check { patient: u8, doctor: u8, what: Medical },
        24 Treats { patient: u8, part: u8, treatment: Treatment },
        25 Heard { heard: Vec<Heard> },
        26 Done { done: Vec<Done> },
        /// A line of the chat window for who keeps the server.
        27 Command { line: String },
    }
}

wire_enum! {
    /// What the host says.
    #[derive(Clone, Debug, PartialEq)]
    pub enum ToGuest {
        /// Their place among the players, and the game: its mode, its name
        /// and which it is of those with the same name; how many bytes of
        /// [`ToGuest::File`]s come; how many chunks a side the map has.
        0 Welcome { place: u8, who: String, mode: String, world: String, mark: u32, bytes: u32, width: i32 },
        /// It cannot be: [`why`].
        1 No { why: u8 },
        /// A part of the save, packed.
        2 File { name: String, data: Bytes },
        3 AllThere {},
        4 Chunk { wx: i32, wy: i32, data: Bytes },
        5 Others { list: Vec<(u8, Here)> },
        6 Person { who: u8, name: String, data: Bytes },
        7 Gone { who: u8 },
        /// Zombies that are new to them, or look different: packed, a list of
        /// [`super::horde::Newcomer`]s.
        8 Zombies { data: Bytes },
        9 NoZombie { list: Vec<u16> },
        /// Where the zombies are, from the square `base`.
        10 Moves { turn: u32, base: (i32, i32), list: Bytes },
        /// Packed: of some zombies, their tracks.
        11 Gestures { data: Bytes },
        /// A zombie has got hold of them.
        12 Grab { zombie: u16, how: Grab },
        /// What they struck has died.
        13 Killed {},
        14 Noises { list: Vec<Noise> },
        15 Square { now: SquareNow },
        /// Items they took that somebody else had taken before.
        16 NotYours { ids: Vec<i32> },
        17 Time { clock: Clock },
        18 Weather { sky: Sky },
        19 Thunders { thunder: Thunder },
        /// A car as it is now; `motion` for one they did not have.
        20 Car { now: CarNow, motion: Option<Motion> },
        21 NoCar { id: i16 },
        22 Drive { turn: u32, list: Vec<(i16, Motion)> },
        /// Those that have come to rest.
        23 Rest { list: Vec<(i16, Motion)> },
        /// Somebody was already sitting there.
        24 NoSeat {},
        25 Crashes { crash: Crash },
        /// Packed, a list of [`super::animals::Arrival`]s. Where they are
        /// and that they are gone comes with the zombies.
        26 Animals { data: Bytes },
        /// An animal has hit them.
        27 Rammed { attack: AnimalAttack },
        /// The tracks around them, packed.
        28 Tracks { data: Bytes },
        29 Zones { zones: ZonesNow },
        30 Blasts { blast: Blast },
        31 Says { said: Said },
        32 Body { who: u8, body: Body },
        33 Check { patient: u8, doctor: u8, what: Medical },
        /// A part of us has been treated.
        34 Treats { part: u8, treatment: Treatment },
        /// What `who` is heard doing, and what is heard of the world.
        35 Heard { who: u8, heard: Vec<Heard> },
        36 Done { done: Vec<Done> },
        /// Shots and cries far away, and the helicopter.
        37 Far { name: String, at: (f32, f32) },
        38 Helicopter { at: Option<(f32, f32)> },
        /// The server says something.
        39 Tells { text: String },
        /// They have been put out.
        40 Out { why: String },
        /// An option of the sandbox is like that from now on.
        41 Rule { name: String, value: String },
    }
}

wire_struct! {
    /// A noise for the zombies (`WorldSoundManager.addSound`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct Loud {
        pub at: (i32, i32, i32),
        pub radius: i32,
        pub volume: i32,
        pub stress: bool,
        pub ignore: f32,
        pub stress_mod: f32,
        /// A player makes it.
        pub own: bool,
        pub repeating: bool,
    }
}

wire_struct! {
    /// What a zombie does that is heard.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Noise {
        /// [`Noise::STEP`] and the rest.
        pub kind: u8,
        pub at: (f32, f32, f32),
        pub name: String,
        pub parameter: String,
        pub value: f32,
    }
}

impl Noise {
    pub const STEP: u8 = 0;
    pub const THUMP: u8 = 1;
    pub const SOUND: u8 = 2;
}

impl Wire for Blow {
    fn put(&self, out: &mut Vec<u8>) {
        let bits = [self.ignore_damage, self.critical, self.shove, self.aim_at_floor, self.close_kill, self.from_behind, self.legs];
        self.target.put(out);
        out.push(bits.iter().enumerate().map(|(i, b)| u8::from(*b) << i).sum());
        self.weapon.put(out);
        (self.damage, self.mod_delta).put(out);
        (self.knockback, self.angle).put(out);
        (self.reaction.clone(), self.side.clone(), self.head).put(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let target = u16::get(from)?;
        let bits = u8::get(from)?;
        let is = |i: u8| bits & (1 << i) != 0;
        let weapon = Wire::get(from)?;
        let (damage, mod_delta) = Wire::get(from)?;
        let (knockback, angle) = Wire::get(from)?;
        let (reaction, side, head) = Wire::get(from)?;
        Some(Blow {
            target,
            weapon,
            damage,
            ignore_damage: is(0),
            mod_delta,
            reaction,
            critical: is(1),
            shove: is(2),
            aim_at_floor: is(3),
            close_kill: is(4),
            knockback,
            from_behind: is(5),
            side,
            head,
            legs: is(6),
            angle,
        })
    }
}

impl Wire for Push {
    fn put(&self, out: &mut Vec<u8>) {
        (self.target, self.stagger, self.force).put(out);
        (self.reaction.clone(), self.bump.clone()).put(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let (target, stagger, force) = Wire::get(from)?;
        let (reaction, bump) = Wire::get(from)?;
        Some(Push { target, stagger, force, reaction, bump })
    }
}

impl Wire for Grab {
    fn put(&self, out: &mut Vec<u8>) {
        match self {
            Grab::Hold => None,
            Grab::Bite(reaction) => Some(reaction.clone()),
        }
        .put(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        Some(Option::<String>::get(from)?.map_or(Grab::Hold, Grab::Bite))
    }
}

impl Wire for AnimalAttack {
    fn put(&self, out: &mut Vec<u8>) {
        (self.damage, self.from).put(out);
        (self.knocks_down, self.lacerates).put(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let (damage, at) = Wire::get(from)?;
        let (knocks_down, lacerates) = Wire::get(from)?;
        // Who it was has another id there.
        Some(AnimalAttack { damage, from: at, attacker: i32::MIN, knocks_down, lacerates })
    }
}

/// Why somebody cannot come in.
pub mod why {
    /// Another version of this program.
    pub const VERSION: u8 = 1;
    pub const FULL: u8 = 2;
    /// The host's game is not ready, or could not be saved.
    pub const NOT_NOW: u8 = 3;
    /// Only those in the list may come.
    pub const NOT_IN_THE_LIST: u8 = 4;
    pub const BANNED: u8 = 5;
    /// Somebody else is called so there.
    pub const NAME: u8 = 6;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here() -> Here {
        let track = TrackLook {
            clip: 7,
            time: 0.5,
            speed: 1.25,
            weight: 1.0,
            depth: 1,
            priority: -1,
            looping: true,
            reverse: false,
            deferred_bone: Some(1),
            deferred_axis: 1,
            deferred_rotation: true,
            bones: vec![0, 255, 128],
        };
        let facing = Facing { angle: 1.0, twist: -0.5, shoulders: -0.25, back: 1.0, aiming: true };
        let look = Look { facing, tracks: vec![track.clone(), TrackLook { bones: Vec::new(), deferred_bone: None, ..track }] };
        Here { turn: 9, at: (10.5, 20.25, 1.0), forward: (0.0, 1.0), doing: doing::AIMING, health: 0.5, reaction: "Bite".into(), seat: Some((3, 0)), look }
    }

    #[test]
    fn what_is_sent_is_what_arrives() {
        let m = ToHost::Here { here: here() };
        let bytes = m.to_bytes();
        assert!(bytes.len() < 100, "{}", bytes.len());
        let Some(ToHost::Here { here: got }) = ToHost::from_bytes(&bytes) else { panic!() };
        let (sent, facing) = (here(), got.look.facing);
        assert!((facing.angle - 1.0).abs() < 1e-3 && (facing.twist + 0.5).abs() < 1e-3 && (facing.shoulders + 0.25).abs() < 1e-3);
        assert_eq!((facing.back, facing.aiming), (1.0, true));
        assert_eq!(got.look.tracks, sent.look.tracks);
        assert_eq!((got.turn, got.at, got.forward, got.doing, got.health, got.seat), (9, sent.at, sent.forward, 1, 0.5, Some((3, 0))));
        let data = Bytes::packed(&vec![3; 100_000]);
        assert!(data.0.len() < 1000);
        assert_eq!(data.unpacked(MOST).unwrap().len(), 100_000);
        assert_eq!(data.unpacked(99), None);
        let m = ToGuest::Person { who: 2, name: "Ñandú".into(), data };
        assert_eq!(ToGuest::from_bytes(&m.to_bytes()), Some(m));
    }

    /// Whatever comes, nobody falls.
    #[test]
    fn bytes_that_are_no_message_are_none() {
        let good = ToHost::Here { here: here() }.to_bytes();
        for n in 0..good.len() {
            assert_eq!(ToHost::from_bytes(&good[..n]), None, "{n}");
        }
        let mut x = 12345u32;
        for n in 0..5000usize {
            let bytes: Vec<u8> = (0..n % 60)
                .map(|_| {
                    x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (x >> 24) as u8
                })
                .collect();
            let _ = (ToHost::from_bytes(&bytes), ToGuest::from_bytes(&bytes));
        }
        assert_eq!(ToGuest::from_bytes(&[5, 255, 255, 255, 255, 255]), None);
    }
}
