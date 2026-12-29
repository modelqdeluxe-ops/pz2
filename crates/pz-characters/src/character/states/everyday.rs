//! What the character does between fights: stumbling against something
//! (`BumpedState`), falling, fidgeting, waving, sitting, lying down,
//! exercising, fishing.
//!
//! What a seat is made of, whether it is still there and the exact place
//! beside it are the engine's: [`SimEvent::SitDown`], [`SimEvent::SeatSound`]
//! and `player.seat_lost`.

use pz_anim::{AnimEventRecord, AnimationVariableSource};

use super::ids;
use super::stagger_back::parse_boolean;
use crate::character::body_part::adjust_for_framerate;
use crate::character::state::vars::iso_direction_from_angle;
use crate::character::state::{Param, State, StateCx, StateId, StateRef, SyncFlags};
use crate::character::{GameCharacter, SimEvent};
use pz_world::IsoDirections;

/// `PlayerSitOnGroundState`: a fire to warm the hands at, when it was last
/// looked for, when they change what they do, and what they were doing
/// before rubbing their hands.
const FIRE: Param<bool> = Param::new(ids::PLAYER_SIT_ON_GROUND, "fire", || false);
const CHECK_FIRE: Param<i64> = Param::new(ids::PLAYER_SIT_ON_GROUND, "check_fire", || 0);
const CHANGE_ANIM: Param<i64> = Param::new(ids::PLAYER_SIT_ON_GROUND, "change_anim", || 0);
const SIT_GROUND_ANIM: Param<String> = Param::new(ids::PLAYER_SIT_ON_GROUND, "sitgroundanim", String::new);
/// `PlayerEmoteState.LOOPING_SOUND`.
const LOOPING_SOUND: Param<String> = Param::new(ids::PLAYER_EMOTE, "looping_sound", String::new);
/// Milliseconds between two looks around for a fire.
const LOOK_FOR_FIRE: i64 = 5000;
/// `ParameterTripObstacleType.ObstacleType`.
const TRIPPED_ON_A_TREE: f32 = 5.0;
const TRIPPED_ON_A_ZOMBIE: f32 = 6.0;
/// From higher than this one screams.
const LONG_FALL: f32 = 1.5;

macro_rules! state {
    ($ty:ident, $get:ident, $id:expr) => {
        pub struct $ty;
        impl $ty {
            pub const ID: StateId = $id;
        }
        pub fn $get<I: 'static>() -> StateRef<I> {
            static S: $ty = $ty;
            &S
        }
    };
}

state!(BumpedState, bumped, ids::BUMPED);
state!(PlayerFallingState, falling, ids::PLAYER_FALLING);
state!(PlayerExtState, fidget, ids::PLAYER_EXT);
state!(PlayerEmoteState, emote, ids::PLAYER_EMOTE);
state!(PlayerSitOnGroundState, sit_on_ground, ids::PLAYER_SIT_ON_GROUND);
state!(PlayerSitOnFurnitureState, sit_on_furniture, ids::PLAYER_SIT_ON_FURNITURE);
state!(PlayerOnBedState, on_bed, ids::PLAYER_ON_BED);
state!(FitnessState, fitness, ids::FITNESS);
state!(FishingState, fishing, ids::FISHING);

pub fn all<I: 'static>() -> Vec<StateRef<I>> {
    vec![bumped(), falling(), fidget(), emote(), sit_on_ground(), sit_on_furniture(), on_bed(), fitness(), fishing()]
}

fn is(e: &AnimEventRecord, name: &str) -> bool {
    e.event.event_name.eq_ignore_ascii_case(name)
}

fn yes(e: &AnimEventRecord) -> bool {
    parse_boolean(e.event.parameter_value.as_deref())
}

fn text(e: &AnimEventRecord) -> String {
    e.event.parameter_value.clone().unwrap_or_default()
}

fn clear<I: 'static>(owner: &mut GameCharacter<I>, names: &[&str]) {
    for n in names {
        owner.clear_variable(n);
    }
}

/// `pressedMovement(false)`: the player pushes a direction.
fn wants_to_move<I: 'static>(owner: &mut GameCharacter<I>, cx: &StateCx<'_, I>) -> bool {
    let Some(input) = cx.world.player_input() else { return false };
    owner.is_player() && owner.pressed_movement(input, false)
}

fn wants_to_stop<I: 'static>(owner: &mut GameCharacter<I>, cx: &StateCx<'_, I>) -> bool {
    cx.world.player_input().is_some_and(|i| owner.is_player() && owner.pressed_cancel_action(i))
}

/// The voice of a state's animation, once each time it is entered.
fn voice<I: 'static>(owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
    if is(e, "PlayerVoiceSound") && owner.is_player() && !owner.get_variable_boolean("PlayerVoiceSound") {
        owner.set_variable_bool("PlayerVoiceSound", true);
        cx.ctx.event(SimEvent::PlayerVoiceSoundNamed(text(e)));
    }
}

fn no_attack<I: 'static>(owner: &mut GameCharacter<I>) {
    owner.vars.initiate_attack = false;
    owner.vars.attack_started = false;
    owner.vars.attack_type = String::new();
}

fn came_from<I: 'static>(owner: &GameCharacter<I>, state: StateId) -> bool {
    owner.previous_state_id() == Some(state)
}

/// `isNotHoldingHandWeapon()`: what else is in the hands is not seen while
/// one rests.
fn put_away_what_is_no_weapon<I: 'static>(owner: &mut GameCharacter<I>) {
    let weapon = |i: Option<pz_inventory::shared::ItemRef>| i.is_some_and(|i| crate::character::items::is_hand_weapon(&i.borrow()));
    if !weapon(owner.items.primary_hand_item()) && !weapon(owner.items.secondary_hand_item()) {
        owner.vars.hide_weapon_model = true;
    }
}

/// Up as soon as the player wants to go somewhere.
fn get_up_to_move<I: 'static>(owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) -> bool {
    if !wants_to_move(owner, cx) {
        return false;
    }
    if !owner.get_variable_boolean("forceGetUp") {
        cx.ctx.event(SimEvent::StopAllActionQueue);
        owner.set_variable_bool("forceGetUp", true);
    }
    true
}

/// `StringUtils.isNullOrEmpty(owner.getVariableString("HitReaction"))`:
/// nobody hit the character out of its rest.
fn unhurt<I: 'static>(owner: &GameCharacter<I>) -> bool {
    owner.get_variable_string("HitReaction").is_empty()
}

impl<I: 'static> State<I> for BumpedState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn sync_flags(&self) -> SyncFlags {
        SyncFlags::new(true, true, false, false)
    }
    fn enter(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        owner.vars.bump_done = false;
        owner.set_variable_bool("BumpFallAnimFinished", false);
        owner.set_direction_angle(owner.vars.anim_angle);
        if owner.is_player() {
            owner.vars.block_movement = true;
        }
        if owner.vars.bump_fall {
            let on_a_tree = owner.get_variable_string("TripObstacleType") == "tree";
            clear(owner, &["TripObstacleType"]);
            cx.ctx.event(SimEvent::ObstacleSound {
                name: "TripOverObstacle".into(),
                parameter: "TripObstacleType",
                value: if on_a_tree { TRIPPED_ON_A_TREE } else { TRIPPED_ON_A_ZOMBIE },
                movement_speed: true,
            });
        }
    }
    /// A light knock lets go as soon as the character has its balance.
    fn execute(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        if owner.is_player() {
            owner.vars.block_movement = owner.vars.bump_fall || owner.vars.bump_staggered;
        }
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        if is(e, "FallOnFront") {
            owner.environment.fall_on_front = yes(e);
            owner.vars.on_floor = yes(e);
        } else if is(e, "FallOnBack") {
            owner.vars.on_floor = yes(e);
        }
        voice(owner, cx, e);
    }
    fn exit(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        owner.vars.bump_fall_type = String::new();
        clear(owner, &["BumpFallAnimFinished", "BumpAnimFinished", "PlayerVoiceSound"]);
        owner.set_bump_type("");
        owner.vars.bumped_chr = None;
        owner.vars.bump_staggered = false;
        if owner.is_player() {
            no_attack(owner);
            if owner.vars.bump_fall {
                owner.fallen_on_knees_soft(cx);
            }
            owner.vars.block_movement = false;
        }
        owner.vars.on_floor = false;
        owner.vars.bump_fall = false;
        if let Some(target) = owner.vars.target.filter(|_| owner.is_zombie()) {
            let at = cx.world.character_mut(target).map(|t| t.square_xyz());
            if let Some((x, y, z)) = at {
                cx.world.path_to_location(owner, x, y, z);
            }
        }
    }
}

impl<I: 'static> State<I> for PlayerFallingState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn sync_flags(&self) -> SyncFlags {
        SyncFlags::new(true, false, true, false)
    }
    fn enter(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        owner.set_variable_bool("bGetUpFromKnees", false);
        owner.set_variable_bool("bGetUpFromProne", false);
        clear(owner, &["bLandAnimFinished"]);
        if owner.is_player() && owner.height_above_floor(cx) > LONG_FALL {
            cx.ctx.event(SimEvent::PlayerVoiceSound("DeathFall"));
        }
    }
    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        if owner.is_player() && !owner.vars.falling {
            cx.ctx.event(SimEvent::StopPlayerVoiceSound("DeathFall"));
        }
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        voice(owner, cx, e);
    }
    fn exit(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        clear(owner, &["bLandAnimFinished", "PlayerVoiceSound"]);
        if owner.is_player() {
            cx.ctx.event(SimEvent::StopPlayerVoiceSound("DeathFall"));
        }
        owner.clear_fall_damage();
    }
}

impl<I: 'static> State<I> for PlayerExtState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn enter(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.set_variable_bool("ExtPlaying", true);
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        if is(e, "ExtFinishing") {
            owner.set_variable_bool("ExtPlaying", false);
            clear(owner, &["PlayerVoiceSound"]);
        }
        voice(owner, cx, e);
    }
    fn exit(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        clear(owner, &["ExtPlaying", "PlayerVoiceSound"]);
    }
}

fn stop_looping_sound<I: 'static>(owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
    let playing = LOOPING_SOUND.get(&mut owner.state.params);
    if !playing.is_empty() {
        cx.ctx.event(SimEvent::StopSoundNamed(playing));
        LOOPING_SOUND.set(&mut owner.state.params, String::new());
    }
}

impl<I: 'static> State<I> for PlayerEmoteState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn enter(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.set_variable_bool("EmotePlaying", true);
    }
    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        if wants_to_stop(owner, cx) {
            owner.set_variable_bool("EmotePlaying", false);
        }
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        if is(e, "EmoteFinishing") {
            owner.set_variable_bool("EmotePlaying", false);
        } else if is(e, "PlayLoopingSound") {
            let sound = text(e);
            if !sound.trim().is_empty() && LOOPING_SOUND.get(&mut owner.state.params) != sound {
                stop_looping_sound(owner, cx);
                cx.ctx.event(SimEvent::PlaySound(sound.clone()));
                LOOPING_SOUND.set(&mut owner.state.params, sound);
            }
        }
    }
    fn exit(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        stop_looping_sound(owner, cx);
        clear(owner, &["EmotePlaying", "emote"]);
    }
}

/// `checkFire(owner)`.
fn fire_nearby<I: 'static>(owner: &GameCharacter<I>, cx: &StateCx<'_, I>) -> bool {
    let Some((x, y, z)) = owner.path.current_square else { return false };
    (-4..4).any(|dx| (-4..4).any(|dy| cx.world.has_fire_to_warm_at((x + dx, y + dy, z))))
}

impl<I: 'static> State<I> for PlayerSitOnGroundState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn sync_flags(&self) -> SyncFlags {
        SyncFlags::new(true, true, true, true)
    }
    fn enter(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        owner.sit_on_ground = true;
        put_away_what_is_no_weapon(owner);
        if came_from(owner, ids::IDLE) {
            clear(owner, &["SitGroundStarted", "forceGetUp", "SitGroundAnim"]);
        }
        if came_from(owner, ids::FISHING) {
            owner.set_variable_string("SitGroundAnim", "Idle");
        }
        let fire = fire_nearby(owner, cx);
        let anim = owner.get_variable_string("SitGroundAnim");
        let now = owner.player.now_ms;
        let kept = &mut owner.state.params;
        CHECK_FIRE.set(kept, now);
        CHANGE_ANIM.set(kept, 0);
        FIRE.set(kept, fire);
        SIT_GROUND_ANIM.set(kept, anim);
    }
    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        get_up_to_move(owner, cx);
        let now = owner.player.now_ms;
        if now > CHECK_FIRE.get(&mut owner.state.params) + LOOK_FOR_FIRE {
            let fire = fire_nearby(owner, cx);
            FIRE.set(&mut owner.state.params, fire);
            CHECK_FIRE.set(&mut owner.state.params, now);
        }
        let started = owner.get_variable_boolean("SitGroundStarted");
        if started && !owner.character_actions.borrow().is_empty() {
            FIRE.set(&mut owner.state.params, false);
            owner.set_variable_string("SitGroundAnim", "Idle");
        }
        if FIRE.get(&mut owner.state.params) {
            if now > CHANGE_ANIM.get(&mut owner.state.params) {
                let next = match owner.get_variable_string("SitGroundAnim").as_str() {
                    "Idle" => Some("WarmHands"),
                    "WarmHands" => Some("Idle"),
                    _ => None,
                };
                if let Some(next) = next {
                    owner.set_variable_string("SitGroundAnim", next);
                }
                let rest = i64::from(cx.ctx.rand_next_range(30_000, 90_000));
                CHANGE_ANIM.set(&mut owner.state.params, now + rest);
            }
        } else if started {
            clear(owner, &["FireNear"]);
            owner.set_variable_string("SitGroundAnim", "Idle");
        }
        let anim = owner.get_variable_string("SitGroundAnim");
        if anim == "WarmHands" && cx.ctx.rand_next(adjust_for_framerate(cx.ctx, 2500)) == 0 {
            SIT_GROUND_ANIM.set(&mut owner.state.params, anim);
            owner.set_variable_string("SitGroundAnim", "rubhands");
        }
        no_attack(owner);
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        if is(e, "SitGroundStarted") {
            owner.set_variable_bool("SitGroundStarted", true);
            let fire = FIRE.get(&mut owner.state.params);
            owner.set_variable_string("SitGroundAnim", if fire { "WarmHands" } else { "Idle" });
        } else if is(e, "ResetSitOnGroundAnim") {
            let before = SIT_GROUND_ANIM.get(&mut owner.state.params);
            owner.set_variable_string("SitGroundAnim", &before);
        }
    }
    fn exit(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.vars.hide_weapon_model = false;
        if unhurt(owner) {
            clear(owner, &["SitGroundStarted", "forceGetUp", "SitGroundAnim"]);
            owner.vars.ignore_movement = false;
        }
    }
}

/// `isVisibleZombieNearby(owner)`: one on the squares around that the
/// player sees.
fn sees_a_zombie_beside<I: 'static>(owner: &GameCharacter<I>, cx: &mut StateCx<'_, I>) -> bool {
    let me = owner.square_xyz();
    let near = cx.world.characters_near(owner.vars.x, owner.vars.y, owner.vars.z, 2.5);
    near.into_iter().any(|id| {
        let Some(z) = cx.world.character_mut(id) else { return false };
        let at = z.square_xyz();
        if !z.is_zombie() || z.zombie.is_reanimated_for_grapple_only() || at.2 != me.2 {
            return false;
        }
        let beside = (at.0 - me.0).abs() <= 1 && (at.1 - me.1).abs() <= 1;
        beside && cx.world.los_line_clear(me, at, false) != crate::character::state::TestResults::Blocked
    })
}

impl PlayerSitOnFurnitureState {
    /// `getUp(owner)`: in a hurry.
    fn jump_up<I: 'static>(owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        if !owner.get_variable_boolean("getUpQuick") {
            cx.ctx.event(SimEvent::StopAllActionQueue);
        }
        for v in ["forceGetUp", "pressedRunButton", "getUpQuick"] {
            owner.set_variable_bool(v, true);
        }
    }

    /// `abortSitting(owner)`: thrown out of the seat.
    fn abort<I: 'static>(owner: &mut GameCharacter<I>) {
        owner.vars.ignore_movement = false;
        clear(owner, &["forceGetUp", "SitOnFurnitureAnim", "SitOnFurnitureStarted"]);
        owner.vars.on_bed = false;
        owner.sitting_on_furniture = false;
        owner.sit_on_furniture_object = None;
        owner.path.sit_on_furniture_direction = None;
    }
}

impl<I: 'static> State<I> for PlayerSitOnFurnitureState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn sync_flags(&self) -> SyncFlags {
        SyncFlags::new(true, true, true, true)
    }
    fn enter(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        owner.vars.ignoring_aiming_input = true;
        owner.vars.head_look_around = true;
        owner.sitting_on_furniture = true;
        owner.player.seat_lost = false;
        clear(owner, &["forceGetUp"]);
        put_away_what_is_no_weapon(owner);
        if came_from(owner, ids::IDLE) {
            clear(owner, &["SitOnFurnitureAnim", "SitOnFurnitureStarted"]);
        }
        cx.ctx.event(SimEvent::SitDown);
    }
    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        if get_up_to_move(owner, cx) {
            return;
        }
        if owner.player.seat_lost || !owner.is_ghost_mode(cx.ctx) && sees_a_zombie_beside(owner, cx) {
            Self::jump_up(owner, cx);
            return;
        }
        if owner.get_variable_boolean("SitOnFurnitureStarted") {
            owner.set_variable_string("SitOnFurnitureAnim", "Idle");
        }
        no_attack(owner);
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        if is(e, "SitOnFurnitureStarted") {
            owner.set_variable_bool("SitOnFurnitureStarted", true);
        } else if is(e, "PlaySitDownSound") {
            cx.ctx.event(SimEvent::SeatSound { down: true });
        }
    }
    fn exit(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.vars.hide_weapon_model = false;
        if unhurt(owner) {
            clear(owner, &["forceGetUp", "SitOnFurnitureAnim", "SitOnFurnitureStarted"]);
            owner.vars.ignore_movement = false;
        } else {
            Self::abort(owner);
        }
        owner.vars.ignoring_aiming_input = false;
        owner.vars.head_look_around = false;
    }
}

impl<I: 'static> State<I> for PlayerOnBedState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn sync_flags(&self) -> SyncFlags {
        SyncFlags::new(true, false, true, false)
    }
    fn enter(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.vars.ignore_movement = true;
        owner.player.collidable = false;
        owner.path.collidable = false;
        owner.vars.on_bed = true;
        put_away_what_is_no_weapon(owner);
        if came_from(owner, ids::IDLE) {
            clear(owner, &["forceGetUp", "OnBedAnim", "OnBedStarted"]);
        }
        let into = |v: f32, part: f32| v.trunc() + part;
        let looks = owner.vars.anim_angle.to_radians();
        match iso_direction_from_angle(looks.cos(), looks.sin()) {
            IsoDirections::N => owner.vars.y = into(owner.vars.y, 0.3),
            IsoDirections::S => owner.vars.y = into(owner.vars.y, 0.7),
            IsoDirections::W => owner.vars.x = into(owner.vars.x, 0.3),
            IsoDirections::E => owner.vars.x = into(owner.vars.x, 0.7),
            _ => {}
        }
        owner.vars.block_turning = true;
    }
    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        if !owner.asleep {
            get_up_to_move(owner, cx);
        }
        no_attack(owner);
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        if is(e, "OnBedStarted") {
            owner.set_variable_bool("OnBedStarted", true);
            owner.set_variable_string("OnBedAnim", "Awake");
        }
    }
    fn exit(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.vars.hide_weapon_model = false;
        if unhurt(owner) {
            clear(owner, &["forceGetUp", "OnBedAnim", "OnBedStarted"]);
            owner.vars.ignore_movement = false;
        }
    }
}

impl<I: 'static> State<I> for FitnessState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn enter(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.vars.ignore_movement = true;
        owner.set_variable_bool("FitnessFinished", false);
        clear(owner, &["ExerciseStarted", "ExerciseEnded"]);
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        // Each time, over what was heard before.
        if is(e, "PlayerVoiceSound") && owner.is_player() {
            owner.set_variable_bool("PlayerVoiceSound", true);
            cx.ctx.event(SimEvent::PlayerVoiceSoundAnew(text(e)));
        }
    }
    fn exit(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.vars.ignore_movement = false;
        clear(owner, &["FitnessFinished", "ExerciseStarted", "ExerciseHand", "FitnessStruggle", "PlayerVoiceSound"]);
        owner.set_variable_bool("ExerciseEnded", true);
    }
}

impl<I: 'static> State<I> for FishingState {
    fn id(&self) -> StateId {
        Self::ID
    }
    fn enter(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.set_variable_bool("FishingFinished", false);
    }
    /// Who fishes sitting down gets up to walk.
    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        if owner.sit_on_ground {
            get_up_to_move(owner, cx);
        }
    }
    fn exit(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        clear(owner, &["forceGetUp", "FishingStage"]);
        owner.set_variable_bool("FishingFinished", true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::states::player_ai::{IN_VEHICLE, ON_FOOT};

    /// The classes of the player's states still without a behaviour, so
    /// that a new one does not go unnoticed.
    #[test]
    fn the_players_states_all_do_something_but_these() {
        let mut have: Vec<&str> = crate::character::states::all::<()>().iter().map(|s| s.id().0).collect();
        have.sort();
        let mut without: Vec<&str> =
            ON_FOOT.iter().chain(IN_VEHICLE).map(|(_, class)| *class).filter(|c| have.binary_search(c).is_err()).collect();
        without.sort();
        without.dedup();
        assert_eq!(
            without,
            [
                "zombie.ai.states.player.PlayerMilkAnimalState",
                "zombie.ai.states.player.PlayerPetAnimalState",
                "zombie.ai.states.player.PlayerShearAnimalState",
            ]
        );
    }

    struct Room {
        zombie: Option<GameCharacter<()>>,
        fire: bool,
    }
    impl crate::character::state::StateWorld<()> for Room {
        fn character_mut(&mut self, _id: i32) -> Option<&mut GameCharacter<()>> {
            self.zombie.as_mut()
        }
        fn characters_near(&self, _x: f32, _y: f32, _z: f32, _r: f32) -> Vec<i32> {
            self.zombie.iter().map(|z| z.id).collect()
        }
        fn los_line_clear(&self, _a: (i32, i32, i32), _b: (i32, i32, i32), _doors: bool) -> crate::character::state::TestResults {
            crate::character::state::TestResults::Clear
        }
        fn has_fire_to_warm_at(&self, sq: (i32, i32, i32)) -> bool {
            self.fire && sq == (7, 5, 0)
        }
    }

    fn event(name: &str) -> AnimEventRecord {
        AnimEventRecord {
            state_name: None,
            layer_depth: 0,
            track: None,
            event: std::rc::Rc::new(pz_anim::AnimEvent::named(name, pz_anim::AnimEventTime::Percentage, 0.5)),
        }
    }

    fn with(room: Room, f: impl FnOnce(&mut GameCharacter<()>, &mut StateCx<'_, ()>)) -> Vec<String> {
        use crate::character::tests::{fixture, player, Recorder};
        let (sm, mut chars) = fixture();
        let mut p = player(&sm, &mut chars);
        (p.vars.x, p.vars.y) = (5.5, 5.5);
        p.path.current_square = Some((5, 5, 0));
        let ctx = Recorder::default();
        let mut room = room;
        f(&mut p, &mut StateCx::new(&sm, &chars, &ctx, &mut room));
        ctx.events.take()
    }

    #[test]
    fn a_fire_nearby_warms_the_hands_of_who_sits() {
        for fire in [true, false] {
            with(Room { zombie: None, fire }, |p, cx| {
                let s = PlayerSitOnGroundState;
                s.enter(p, cx);
                assert!(p.sit_on_ground);
                s.anim_event(p, cx, &event("SitGroundStarted"));
                s.execute(p, cx);
                let anim = p.get_variable_string("SitGroundAnim");
                assert_eq!(anim == "Idle", !fire, "{anim}");
                s.exit(p, cx);
                assert!(p.get_variable_string("SitGroundAnim").is_empty());
            });
        }
    }

    /// The seat is left in a hurry when a zombie is beside it or when it
    /// is gone, and not otherwise.
    #[test]
    fn who_sits_jumps_up_when_something_is_wrong() {
        let zombie = |x: f32| {
            let (sm, _) = crate::character::tests::fixture();
            let mut z = GameCharacter::<()>::new(&sm, crate::character::CharacterKind::Zombie);
            z.id = 9;
            (z.vars.x, z.vars.y) = (x, 5.5);
            z.path.current_square = Some((x as i32, 5, 0));
            z
        };
        for (at, lost, up) in [(None, false, false), (Some(7.5), false, false), (Some(6.5), false, true), (None, true, true)] {
            let events = with(Room { zombie: at.map(zombie), fire: false }, |p, cx| {
                let s = PlayerSitOnFurnitureState;
                s.enter(p, cx);
                s.anim_event(p, cx, &event("PlaySitDownSound"));
                s.anim_event(p, cx, &event("SitOnFurnitureStarted"));
                p.player.seat_lost = lost;
                s.execute(p, cx);
                s.execute(p, cx);
                assert_eq!(p.get_variable_boolean("getUpQuick"), up, "{at:?} {lost}");
                assert_eq!(p.get_variable_string("SitOnFurnitureAnim") == "Idle", !up);
            });
            assert!(events.iter().any(|e| e == "SitDown") && events.iter().any(|e| e.starts_with("SeatSound { down: true")), "{events:?}");
            assert_eq!(events.iter().filter(|e| *e == "StopAllActionQueue").count(), usize::from(up));
        }
    }

    #[test]
    fn a_trip_sounds_like_what_it_was_over() {
        for (over, value) in [("tree", "5.0"), ("", "6.0")] {
            let events = with(Room { zombie: None, fire: false }, |p, cx| {
                p.vars.bump_fall = true;
                if !over.is_empty() {
                    p.set_variable_string("TripObstacleType", over);
                }
                BumpedState.enter(p, cx);
                assert!(p.vars.block_movement && p.get_variable_string("TripObstacleType").is_empty());
            });
            assert!(events.iter().any(|e| e.contains("TripOverObstacle") && e.contains(value)), "{events:?}");
        }
    }

    #[test]
    fn a_bed_puts_who_lies_down_where_it_looks_from() {
        with(Room { zombie: None, fire: false }, |p, cx| {
            // Looking south.
            p.vars.anim_angle = 90.0;
            PlayerOnBedState.enter(p, cx);
            assert!((p.vars.y - 5.7).abs() < 1e-4 && p.vars.x == 5.5 && !p.path.collidable);
            PlayerOnBedState.anim_event(p, cx, &event("OnBedStarted"));
            assert_eq!(p.get_variable_string("OnBedAnim"), "Awake");
        });
    }
}
