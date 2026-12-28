//! `ForceOpenState`: a player with a crowbar at a locked door, a garage
//! door or a window. The animation loops while the timed action of the
//! game's Lua rolls each attempt (`ISForceOpen`); what comes of it reaches
//! the state in the outcome variable, and the animation's own events open
//! the thing or make it rattle.

use pz_anim::AnimEventRecord;
use pz_pathfind::mover::ObjectRef;

use super::ids;
use super::window::{param_is, pressed_movement_or_cancel};
use crate::character::state::{Forceable, Param, State, StateCx, StateId, StateRef, SyncFlags};
use crate::character::{GameCharacter, SimEvent};

/// `ForceOpenState.ForcingType`: which animation, by where the hinges are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forcing {
    DoorLeft,
    DoorRight,
    GarageDoor,
    Window,
}

pub const OBJECT: Param<Option<ObjectRef>> = Param::new(ids::FORCE_OPEN, "object", || None);
pub const FORCING: Param<Option<Forcing>> = Param::new(ids::FORCE_OPEN, "forcingType", || None);

/// The variables and the events of one of the animations.
struct Names {
    forcing: &'static str,
    outcome: &'static str,
    stop_after: &'static str,
    looped: &'static str,
    success: &'static str,
    struggle: &'static str,
    event: &'static str,
}

macro_rules! names {
    ($which:literal, $event:literal) => {
        Names {
            forcing: concat!("bForceOpen", $which),
            outcome: concat!("ForceOpen", $which, "Outcome"),
            stop_after: concat!("StopAfterForce", $which, "AnimLooped"),
            looped: concat!("ForceOpen", $which, "AnimLooped"),
            success: concat!("ForceOpen", $which, "Success"),
            struggle: concat!("ForceOpen", $which, "StruggleSound"),
            event: $event,
        }
    };
}

impl Forcing {
    const fn names(self) -> Names {
        match self {
            Forcing::DoorLeft => names!("DoorLeft", "EventForceOpenDoorLeft"),
            Forcing::DoorRight => names!("DoorRight", "EventForceOpenDoorRight"),
            Forcing::GarageDoor => names!("GarageDoor", "EventForceOpenGarageDoor"),
            Forcing::Window => names!("Window", "EventForceOpenWindow"),
        }
    }
}

const SUCCESS: &str = "success";

/// `ForceOpenState`.
pub struct ForceOpenState;

/// The singleton (`ForceOpenState.instance()`).
pub fn instance<I: 'static>() -> StateRef<I> {
    static S: ForceOpenState = ForceOpenState;
    &S
}

/// What `owner` is forcing.
fn target<I: 'static>(owner: &GameCharacter<I>, cx: &StateCx<'_, I>) -> Option<(ObjectRef, Forceable)> {
    let object = OBJECT.peek(&owner.state.params).flatten()?;
    Some((object, cx.world.forceable(object)?))
}

fn names<I: 'static>(owner: &GameCharacter<I>) -> Option<Names> {
    FORCING.peek(&owner.state.params).flatten().map(Forcing::names)
}

/// `faceThisObject` of what stands on an edge: straight to it from its two
/// squares, and to its middle from any other.
fn face_edge<I: 'static>(owner: &mut GameCharacter<I>, square: (i32, i32, i32), north: bool) {
    use pz_world::square::IsoDirections as D;
    let beyond = if north { (square.0, square.1 - 1, square.2) } else { (square.0 - 1, square.1, square.2) };
    match owner.path.current_square {
        Some(at) if at == square => owner.set_forward_iso_direction(if north { D::N } else { D::W }),
        Some(at) if at == beyond => owner.set_forward_iso_direction(if north { D::S } else { D::E }),
        _ => {
            let (dx, dy) = if north { (0.5, 0.0) } else { (0.0, 0.5) };
            let (x, y) = (square.0 as f32 + dx - owner.vars.x, square.1 as f32 + dy - owner.vars.y);
            if x.hypot(y) > 0.0 {
                owner.set_forward_direction(x, y);
            }
        }
    }
}

fn clear<I: 'static>(owner: &mut GameCharacter<I>, n: &Names) {
    for name in [n.forcing, n.outcome, n.stop_after] {
        owner.clear_var(name);
    }
}

impl<I: 'static> GameCharacter<I> {
    /// `tryForceOpen(chr)` of a door or a window: the work begins.
    pub fn force_open(&mut self, object: ObjectRef, how: Forcing) {
        self.state.params.clear(ids::FORCE_OPEN);
        OBJECT.set(&mut self.state.params, Some(object));
        FORCING.set(&mut self.state.params, Some(how));
        self.report_event(how.names().event);
    }

    /// `ForceOpenState.forceSucceeded(chr)`: it gives way.
    pub fn force_succeeded(&mut self) {
        if let Some(n) = names(self) {
            self.set_var_str(n.outcome, SUCCESS);
        }
    }

    /// `ForceOpenState.forceStopped(chr)`: unless it gave way already.
    pub fn force_stopped(&mut self) {
        if let Some(n) = names(self) {
            if self.variable_string(n.outcome) != SUCCESS {
                clear(self, &n);
            }
        }
    }
}

impl<I: 'static> State<I> for ForceOpenState {
    fn id(&self) -> StateId {
        ids::FORCE_OPEN
    }

    fn sync_flags(&self) -> SyncFlags {
        SyncFlags::new(true, true, true, true)
    }

    fn enter(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        owner.vars.ignore_movement = true;
        owner.vars.hide_weapon_model = false;
        let (Some((_, object)), Some(n)) = (target(owner, cx), names(owner)) else { return };
        if !object.spoilt {
            clear(owner, &n);
            face_edge(owner, object.square, object.north);
            owner.set_var_bool(n.forcing, true);
        }
    }

    fn execute(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>) {
        let Some(n) = names(owner).filter(|n| owner.variable_boolean(n.forcing)) else { return };
        let object = target(owner, cx).map(|(_, o)| o);
        if object.is_some_and(|o| !o.locked) && owner.variable_string(n.outcome) == "struggle" {
            owner.set_var_str(n.outcome, SUCCESS);
        }
        let done = owner.variable_string(n.outcome) == SUCCESS;
        match object.filter(|o| !o.spoilt || done) {
            Some(o) if !pressed_movement_or_cancel(owner, cx) => {
                owner.set_collidable(true);
                face_edge(owner, o.square, o.north);
            }
            _ => owner.clear_var(n.forcing),
        }
    }

    fn exit(&self, owner: &mut GameCharacter<I>, _: &mut StateCx<'_, I>) {
        if let Some(n) = names(owner) {
            clear(owner, &n);
        }
        owner.vars.ignore_movement = false;
    }

    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        let Some(n) = names(owner).filter(|n| owner.variable_boolean(n.forcing)) else { return };
        let outcome = owner.variable_string(n.outcome);
        let Some((id, object)) = target(owner, cx).filter(|(_, o)| !o.spoilt || outcome == SUCCESS) else {
            owner.clear_var(n.forcing);
            return;
        };
        let name = &e.event.event_name;
        if name.eq_ignore_ascii_case(n.looped) {
            if param_is(e, "start") {
                if outcome != SUCCESS {
                    owner.set_var_str(n.outcome, if object.locked { "struggle" } else { SUCCESS });
                }
                return;
            }
            if param_is(e, &owner.variable_string(n.stop_after)) {
                owner.clear_var(n.forcing);
            }
        }
        if name.eq_ignore_ascii_case(n.success) {
            owner.set_var_str(n.stop_after, SUCCESS);
            if !object.spoilt && owner.is_local_player(cx.ctx) {
                cx.ctx.event(SimEvent::ForcedOpen { object: id });
                cx.ctx.event(SimEvent::ContainerUpdate);
            }
        } else if name.eq_ignore_ascii_case(n.struggle) && outcome == "struggle" {
            cx.ctx.event(SimEvent::ForceStruggle { object: id });
        }
    }

    fn is_doing_action_that_can_be_cancelled(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::state::StateWorld;
    use crate::character::tests::{fixture, player, Recorder};
    use pz_anim::AnimEvent;

    struct Door(Forceable);
    impl StateWorld<()> for Door {
        fn forceable(&self, _: ObjectRef) -> Option<Forceable> {
            Some(self.0)
        }
    }

    fn event(name: &str, parameter: &str) -> AnimEventRecord {
        AnimEventRecord {
            event: std::rc::Rc::new(AnimEvent { event_name: name.into(), parameter_value: Some(parameter.into()), ..Default::default() }),
            state_name: None,
            layer_depth: 0,
            track: None,
        }
    }

    #[test]
    fn a_locked_door_is_worked_at_until_it_gives_way() {
        let (sm, mut chars) = fixture();
        let ctx = Recorder::default();
        let mut c = player(&sm, &mut chars);
        c.path.current_square = Some((4, 5, 0));
        (c.vars.x, c.vars.y) = (4.5, 5.5);
        let door = ObjectRef { x: 4, y: 5, z: 0, id: 9 };
        let mut w = Door(Forceable { locked: true, square: (4, 5, 0), north: true, ..Default::default() });
        let s: StateRef<()> = instance();
        c.force_open(door, Forcing::DoorLeft);
        {
            let mut cx = StateCx::new(&sm, &chars, &ctx, &mut w);
            s.enter(&mut c, &mut cx);
            assert!(c.variable_boolean("bForceOpenDoorLeft"));
            s.anim_event(&mut c, &mut cx, &event("ForceOpenDoorLeftAnimLooped", "start"));
            assert_eq!(c.variable_string("ForceOpenDoorLeftOutcome"), "struggle");
            s.anim_event(&mut c, &mut cx, &event("ForceOpenDoorLeftStruggleSound", ""));
            c.force_succeeded();
            s.execute(&mut c, &mut cx);
            s.anim_event(&mut c, &mut cx, &event("ForceOpenDoorLeftSuccess", ""));
        }
        let seen = ctx.events.borrow();
        assert!(seen.iter().any(|e| e.starts_with("ForceStruggle")), "{seen:?}");
        assert!(seen.iter().any(|e| e.starts_with("ForcedOpen")), "{seen:?}");
        // Open now: the last loop ends it.
        w.0.spoilt = true;
        let mut cx = StateCx::new(&sm, &chars, &ctx, &mut w);
        s.anim_event(&mut c, &mut cx, &event("ForceOpenDoorLeftAnimLooped", "success"));
        assert!(!c.variable_boolean("bForceOpenDoorLeft"));
    }
}
