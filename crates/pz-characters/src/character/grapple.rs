//! The stable owner behind a character's BaseGrappleable queries.
//!
//! The two ends of a grapple share their states: what an animation event of
//! the one who grabs says reaches the other at once. What only the body
//! itself can take (its place, its own variables) waits in its state until
//! the engine joins them ([`GameCharacter::follow_grappler`]).

use super::{CharacterKind, GameCharacter};
use pz_anim::vars::equals_ignore_case;
use pz_anim::{AnimationVariableHandle, AnimationVariableSource, GrappleOffsetBehaviour, VariableValue};
use pz_kahlua::gc::{traceable, TracePayload, TraceVisitor};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Value-like zombie state with an explicit shared view for the actual
/// grapple endpoint. Cloning ZombieFields must copy its value, not alias it.
#[derive(Debug, Default)]
pub(crate) struct ZombieFlag {
    /// Only this writes: the value is here too, where every zombie looks on
    /// every turn.
    value: Cell<bool>,
    shared: Rc<Cell<bool>>,
}
impl Clone for ZombieFlag {
    fn clone(&self) -> Self {
        Self { value: self.value.clone(), shared: Rc::new(Cell::new(self.get())) }
    }
}
impl PartialEq for ZombieFlag {
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}
impl ZombieFlag {
    pub(crate) fn get(&self) -> bool {
        self.value.get()
    }
    pub(crate) fn set(&self, value: bool) {
        self.value.set(value);
        self.shared.set(value);
    }
    pub(super) fn shared(&self) -> Rc<Cell<bool>> {
        self.shared.clone()
    }
}

type GrappleRef = Rc<RefCell<GrappleState>>;

pub(super) struct GrappleState {
    kind: CharacterKind,
    zombie_reanimated: Rc<Cell<bool>>,
    do_grapple: bool,
    picking_up: bool,
    putting_down: bool,
    continuing: bool,
    being_grappled: bool,
    grappling: bool,
    /// Original reset retains this strong slot; the role masks its getter.
    grappled_by: Option<GrappleRef>,
    target: Option<GrappleRef>,
    shared_type: Option<String>,
    anim_node: String,
    time: f32,
    fraction: f32,
    result: Option<String>,
    offset_forward: f32,
    offset_behaviour: String,
    deferred_offset: (f32, f32, f32),
    /// Who the ends are, for those that only know an id.
    target_id: i32,
    grappled_by_id: i32,
}

/// `$GrappledTarget`: the variables of the one grabbed as the animations of
/// the one who grabs read and write them. A copy: the character itself takes
/// what was written when the engine joins both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GrappledTarget {
    pub id: i32,
    pub x: f32,
    pub y: f32,
    /// Where it looks.
    pub forward: (f32, f32),
    pub on_floor: bool,
    pub fall_on_front: bool,
    /// The container it is thrown into.
    into: super::corpse::Carried,
    /// Its other variables, as they were last written.
    others: Vec<(String, VariableValue)>,
    /// Written since the last time it was told.
    written: Vec<(String, Option<VariableValue>)>,
    hold: HoldProgress,
}

impl GrappledTarget {
    fn write(&mut self, name: &str, value: Option<VariableValue>) {
        let as_bool = value.as_ref().is_some_and(|v| v.as_bool());
        if equals_ignore_case(name, "bOnFloor") {
            self.on_floor = as_bool;
        } else if equals_ignore_case(name, "fallOnFront") {
            self.fall_on_front = as_bool;
        } else {
            self.others.retain(|(n, _)| !equals_ignore_case(n, name));
            if let Some(value) = &value {
                self.others.push((name.to_string(), value.clone()));
            }
        }
        self.written.push((name.to_string(), value));
    }
}

impl AnimationVariableSource for GrappledTarget {
    fn get_variable(&self, handle: &AnimationVariableHandle) -> Option<VariableValue> {
        let name = handle.name();
        if equals_ignore_case(name, "bOnFloor") {
            return Some(VariableValue::Bool(self.on_floor));
        }
        if equals_ignore_case(name, "fallOnFront") {
            return Some(VariableValue::Bool(self.fall_on_front));
        }
        self.others.iter().find(|(n, _)| equals_ignore_case(n, name)).map(|(_, v)| v.clone())
    }
    fn set_existing_variable(&mut self, handle: &AnimationVariableHandle, value: VariableValue) -> bool {
        self.write(handle.name(), Some(value));
        true
    }
    fn set_variable(&mut self, name: &str, value: VariableValue) -> bool {
        self.write(name, Some(value));
        true
    }
    fn clear_variable(&mut self, name: &str) -> bool {
        self.write(name, None);
        true
    }
}

impl TracePayload for GrappleState {
    fn trace(&self, visitor: &mut TraceVisitor) {
        if let Some(target) = &self.target {
            visitor.owner(target);
        }
        // Count the raw strong reference even while its getter is masked.
        if let Some(grappler) = &self.grappled_by {
            visitor.owner(grappler);
        }
    }
    fn detach(&mut self) -> Option<Box<dyn Any>> {
        Some(Box::new((self.target.take(), self.grappled_by.take())))
    }
}

impl GrappleState {
    pub(super) fn new(kind: CharacterKind, zombie_reanimated: Rc<Cell<bool>>) -> GrappleRef {
        traceable(Self {
            kind,
            zombie_reanimated,
            do_grapple: false,
            picking_up: false,
            putting_down: false,
            continuing: false,
            being_grappled: false,
            grappling: false,
            grappled_by: None,
            target: None,
            shared_type: Some(String::new()),
            anim_node: String::new(),
            time: 0.0,
            fraction: 0.0,
            result: Some(String::new()),
            offset_forward: 0.0,
            offset_behaviour: "NONE".into(),
            deferred_offset: (0.0, 0.0, 0.0),
            target_id: 0,
            grappled_by_id: 0,
        })
    }

    fn reset(&mut self, result: Option<String>) -> Option<GrappleRef> {
        self.do_grapple = false;
        self.picking_up = false;
        self.putting_down = false;
        self.continuing = false;
        self.grappling = false;
        self.being_grappled = false;
        let old = self.target.take();
        self.result = result;
        self.shared_type = Some(String::new());
        self.anim_node.clear();
        self.time = 0.0;
        self.fraction = 0.0;
        self.offset_forward = 0.0;
        self.offset_behaviour = "NONE".into();
        self.deferred_offset = (0.0, 0.0, 0.0);
        old
    }

    fn share(&mut self, hold: Option<&GrappleHold>) {
        let Some(hold) = hold else { return self.anim_node.clear() };
        if self.anim_node != hold.node {
            self.anim_node.clone_from(&hold.node);
        }
        (self.time, self.fraction, self.offset_forward) = (hold.time, hold.fraction, hold.forward);
        let behaviour = match hold.behaviour {
            GrappleOffsetBehaviour::None => "NONE",
            GrappleOffsetBehaviour::Grappled => "GRAPPLED",
            GrappleOffsetBehaviour::GrappledTweenOutToNone => "GRAPPLED_TWEEN_OUT_TO_NONE",
            GrappleOffsetBehaviour::Grappler => "GRAPPLER",
            GrappleOffsetBehaviour::NoneTweenInGrappler => "NONE_TWEEN_IN_GRAPPLER",
        };
        if self.offset_behaviour != behaviour {
            self.offset_behaviour = behaviour.into();
        }
    }

    fn set_type(owner: &GrappleRef, value: Option<&str>) {
        let (target, grappler) = {
            let mut state = owner.borrow_mut();
            if state.shared_type.as_deref() == value {
                return;
            }
            state.shared_type = value.map(str::to_string);
            (
                state.grappling.then(|| state.target.clone()).flatten(),
                state
                    .being_grappled
                    .then(|| state.grappled_by.clone())
                    .flatten(),
            )
        };
        if let Some(target) = target {
            Self::set_type(&target, value);
        }
        if let Some(grappler) = grappler {
            Self::set_type(&grappler, value);
        }
        owner.borrow_mut().picking_up = false;
    }
}

impl<I: 'static> GameCharacter<I> {
    /// Exact original query: actual grappler role, real zombie endpoint,
    /// and that target's current canonical reanimated-only scalar.
    pub fn is_dragging_corpse(&self) -> bool {
        let target = {
            let state = self.grapple.borrow();
            if !state.grappling {
                return false;
            }
            state.target.clone()
        };
        target.is_some_and(|target| {
            let target = target.borrow();
            target.kind == CharacterKind::Zombie && target.zombie_reanimated.get()
        })
    }
    pub fn is_grappling(&self) -> bool {
        self.grapple.borrow().grappling
    }
    pub fn is_being_grappled(&self) -> bool {
        self.grapple.borrow().being_grappled
    }
    pub fn is_do_grapple(&self) -> bool {
        self.grapple.borrow().do_grapple
    }
    pub fn set_do_grapple(&self, value: bool) {
        self.grapple.borrow_mut().do_grapple = value;
    }
    pub fn is_do_continue_grapple(&self) -> bool {
        self.grapple.borrow().continuing
    }
    pub fn set_do_continue_grapple(&self, value: bool) {
        let mut state = self.grapple.borrow_mut();
        let old = state.continuing;
        state.continuing = value;
        if state.grappling && old && !value {
            state.putting_down = true;
        }
    }
    pub fn is_picking_up_body(&self) -> bool {
        self.grapple.borrow().picking_up
    }
    pub fn is_putting_down_body(&self) -> bool {
        self.grapple.borrow().putting_down
    }
    pub fn shared_grapple_type(&self) -> Option<String> {
        self.grapple.borrow().shared_type.clone()
    }
    pub fn set_shared_grapple_type(&self, value: Option<&str>) {
        GrappleState::set_type(&self.grapple, value);
    }
    pub fn shared_grapple_anim_node(&self) -> String {
        self.grapple.borrow().anim_node.clone()
    }
    pub fn shared_grapple_time(&self) -> f32 {
        self.grapple.borrow().time
    }
    pub fn shared_grapple_fraction(&self) -> f32 {
        self.grapple.borrow().fraction
    }
    pub fn grapple_result(&self) -> Option<String> {
        self.grapple.borrow().result.clone()
    }
    pub fn grapple_offset_forward(&self) -> f32 {
        self.grapple.borrow().offset_forward
    }
    pub fn grapple_offset_behaviour(&self) -> String {
        self.grapple.borrow().offset_behaviour.clone()
    }

    /// BaseGrappleable.setGrapplingTarget is intentionally one-sided and
    /// accepts null; it does not run AcceptGrapple or participant callbacks.
    pub fn set_grappling_target(&self, target: Option<&Self>, shared_type: Option<&str>) {
        let target = target.map(|target| target.grapple.clone());
        let old = {
            let mut state = self.grapple.borrow_mut();
            let old = state.reset(Some(String::new()));
            state.grappling = true;
            state.continuing = true;
            state.target = target;
            state.shared_type = shared_type.map(str::to_string);
            old
        };
        drop(old);
    }
    pub fn is_grappling_target(&self, target: Option<&Self>) -> bool {
        let state = self.grapple.borrow();
        let current = state.grappling.then_some(state.target.as_ref()).flatten();
        match (current, target) {
            (Some(current), Some(target)) => Rc::ptr_eq(current, &target.grapple),
            (None, None) => true,
            _ => false,
        }
    }
    pub fn reset_grapple_state_to_default(&self, result: Option<&str>) {
        let old = self.grapple.borrow_mut().reset(result.map(str::to_string));
        drop(old);
    }
}

/// What the animation of the one who grabs asks of both.
#[derive(Clone, Debug, PartialEq)]
pub struct GrappleHold {
    /// `m_MatchingGrappledAnimNode`: what the grabbed one plays meanwhile.
    pub node: String,
    pub time: f32,
    pub fraction: f32,
    pub behaviour: GrappleOffsetBehaviour,
    pub forward: f32,
    /// In degrees.
    pub yaw: f32,
    pub tween: f32,
}

/// How far the two are into their hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HoldProgress {
    node: String,
    elapsed: f32,
    /// Where the one that moves was when the hold began, seen from its place
    /// in it: what is left to walk.
    from: (f32, f32),
}

/// The place and the look of the one that goes with another at `(x, y)`
/// that looks at `(fx, fy)`: turned `yaw` degrees, and `forward` along that.
pub fn place_beside((x, y): (f32, f32), (fx, fy): (f32, f32), forward: f32, yaw: f32) -> ((f32, f32), (f32, f32)) {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let look = (fx * cos - fy * sin, fx * sin + fy * cos);
    ((x + look.0 * forward, y + look.1 * forward), look)
}

/// The signed angle from `(ax, ay)` to `(bx, by)`, in degrees.
fn bearing((ax, ay): (f32, f32), (bx, by): (f32, f32)) -> f32 {
    if (ax, ay) == (0.0, 0.0) || (bx, by) == (0.0, 0.0) {
        return 0.0;
    }
    (ax * by - ay * bx).atan2(ax * bx + ay * by).to_degrees()
}

impl<I: 'static> GameCharacter<I> {
    /// `target.Grappled(this, ...)` accepted: both know of each other.
    pub fn grab(&mut self, target: &mut Self, shared_type: &str) {
        self.let_go("");
        target.let_go("");
        self.set_grappling_target(Some(target), Some(shared_type));
        {
            let mut state = target.grapple.borrow_mut();
            state.being_grappled = true;
            state.grappled_by = Some(self.grapple.clone());
            state.grappled_by_id = self.id;
            state.shared_type = Some(shared_type.to_string());
        }
        let mut state = self.grapple.borrow_mut();
        state.target_id = target.id;
        state.picking_up = true;
        drop(state);
        self.grappled_target = Some(Box::default());
        self.look_at_grappled(target);
    }

    /// `LetGoOfGrappled(result)` / `GrapplerLetGo(grappler, result)`: the end
    /// of the grapple, from either of its ends.
    pub fn let_go(&self, result: &str) {
        let (target, grappler) = {
            let state = self.grapple.borrow();
            (
                state.grappling.then(|| state.target.clone()).flatten(),
                state.being_grappled.then(|| state.grappled_by.clone()).flatten(),
            )
        };
        for end in [target, grappler].into_iter().flatten() {
            let old = end.borrow_mut().reset(Some(result.to_string()));
            drop(old);
        }
        if self.is_grappling() || self.is_being_grappled() {
            self.reset_grapple_state_to_default(Some(result));
        }
    }

    /// `getGrapplingTarget()`'s id, while it holds someone.
    pub fn grappling_target_id(&self) -> Option<i32> {
        let state = self.grapple.borrow();
        (state.grappling && state.target.is_some()).then_some(state.target_id)
    }

    /// `getGrappledBy()`'s id, while someone holds it.
    pub fn grappled_by_id(&self) -> Option<i32> {
        let state = self.grapple.borrow();
        (state.being_grappled && state.grappled_by.is_some()).then_some(state.grappled_by_id)
    }

    /// `$GrappledTarget` as `target` is now.
    pub fn look_at_grappled(&mut self, target: &Self) {
        let Some(view) = self.grappled_target.as_mut() else { return };
        view.id = target.id;
        (view.x, view.y) = (target.vars.x, target.vars.y);
        view.forward = (target.vars.forward_x, target.vars.forward_y);
        view.on_floor = target.vars.on_floor;
        view.fall_on_front = target.environment.fall_on_front;
    }

    /// Whom this one holds, or held last, and what its animations wrote on it.
    pub fn take_grappled_writes(&mut self) -> Option<(i32, Vec<(String, Option<VariableValue>)>)> {
        let holding = self.grappling_target_id();
        let view = self.grappled_target.as_mut()?;
        view.id = holding.unwrap_or(view.id);
        Some((view.id, std::mem::take(&mut view.written)))
    }

    /// The one it held is gone.
    pub fn forget_grappled(&mut self) {
        self.grappled_target = None;
    }

    /// `throwGrappledIntoInventory(container)`: where the body goes.
    pub fn throw_grappled_into(&mut self, container: pz_inventory::shared::ContainerRef) {
        if let Some(view) = self.grappled_target.as_mut() {
            view.into.into = Some(container);
        }
    }

    /// Lets go of the body to throw it: `how` is the variable the animations
    /// ask for.
    pub fn throw_grappled(&mut self, how: &str) {
        self.set_variable_bool(how, true);
        self.set_do_grapple(false);
        self.set_do_continue_grapple(false);
    }

    /// Whoever holds this one knows its id, which a new one gets late.
    pub fn tell_grappler_id(&self) {
        let grappler = self.grapple.borrow().grappled_by.clone();
        if let Some(grappler) = grappler {
            grappler.borrow_mut().target_id = self.id;
        }
    }

    /// `getBearingFromGrappledTarget()`: on which side of the one it holds it
    /// is; 0 is in front of it.
    pub(super) fn bearing_from_grappled(&self) -> f32 {
        self.grappled_view().map_or(0.0, |t| bearing(t.forward, (self.vars.x - t.x, self.vars.y - t.y)))
    }

    /// `getBearingToGrappledTarget()`.
    pub(super) fn bearing_to_grappled(&self) -> f32 {
        self.grappled_view()
            .map_or(0.0, |t| bearing((self.vars.forward_x, self.vars.forward_y), (t.x - self.vars.x, t.y - self.vars.y)))
    }

    /// `$GrappledTarget`, while there is one.
    pub(super) fn grappled_view(&self) -> Option<&GrappledTarget> {
        self.grappled_target.as_deref().filter(|_| self.is_grappling())
    }

    /// The same to write on it, also in the last moments of the animation
    /// that let it go.
    pub(super) fn grappled_view_mut(&mut self) -> Option<&mut GrappledTarget> {
        self.grappled_target.as_deref_mut()
    }

    /// The node both share now (`setSharedGrappleAnimNode`, its time and its
    /// fraction), `None` when the one who grabs plays none.
    fn share_hold(&self, hold: Option<&GrappleHold>) {
        let target = {
            let mut state = self.grapple.borrow_mut();
            state.share(hold);
            state.target.clone()
        };
        if let Some(target) = target {
            target.borrow_mut().share(hold);
        }
    }

    /// Joins both for a frame of `dt` seconds in which the one who grabs
    /// (`self`) plays `hold`: the grabbed one goes with it or, while it is
    /// picked up, it goes to the grabbed one
    /// ([`Self::take_grapple_offset`]).
    pub fn hold_grappled(&mut self, target: &mut Self, hold: Option<&GrappleHold>, dt: f32) {
        self.share_hold(hold);
        let Some(hold) = hold else { return };
        let me = (self.vars.x, self.vars.y);
        let my_look = (self.vars.forward_x, self.vars.forward_y);
        let it = (target.vars.x, target.vars.y);
        let its_look = (target.vars.forward_x, target.vars.forward_y);
        let Some(view) = self.grappled_target.as_mut() else { return };
        if let Some(container) = view.into.into.take() {
            target.zombie.carried.into = Some(container);
        }
        let mut progress = std::mem::take(&mut view.hold);
        let began = progress.node != hold.node;
        if began {
            progress = HoldProgress { node: hold.node.clone(), ..Default::default() };
        }
        let before = tween(progress.elapsed, hold.tween);
        progress.elapsed += dt;
        let now = tween(progress.elapsed, hold.tween);
        match hold.behaviour {
            GrappleOffsetBehaviour::None => {}
            GrappleOffsetBehaviour::NoneTweenInGrappler | GrappleOffsetBehaviour::Grappler => {
                let (place, look) = place_beside(it, its_look, hold.forward, hold.yaw);
                if began {
                    progress.from = (place.0 - me.0, place.1 - me.1);
                }
                let step = now - before;
                self.grapple.borrow_mut().deferred_offset = (progress.from.0 * step, progress.from.1 * step, 0.0);
                if step > 0.0 {
                    self.set_forward_direction(look.0, look.1);
                }
            }
            GrappleOffsetBehaviour::Grappled | GrappleOffsetBehaviour::GrappledTweenOutToNone => {
                // Thrown, it goes on alone.
                if hold.behaviour == GrappleOffsetBehaviour::Grappled || now < 1.0 {
                    let (place, look) = place_beside(me, my_look, hold.forward, hold.yaw);
                    if began {
                        progress.from = (it.0 - place.0, it.1 - place.1);
                    }
                    let left = 1.0 - now;
                    target.put_at(place.0 + progress.from.0 * left, place.1 + progress.from.1 * left, self.vars.z);
                    target.set_forward_direction(look.0, look.1);
                }
            }
        }
        if let Some(view) = self.grappled_target.as_mut() {
            view.hold = progress;
        }
    }

    /// Puts it there, whatever is on the way.
    pub fn put_at(&mut self, x: f32, y: f32, z: f32) {
        let v = &mut self.vars;
        (v.x, v.y, v.z) = (x, y, z);
        (v.next_x, v.next_y) = (x, y);
        (v.last_x, v.last_y, v.last_z) = (x, y, z);
        self.path.current_square = Some((x.floor() as i32, y.floor() as i32, z.floor() as i32));
    }

    /// `getGrappleOffset`: what the hold moves this one by, once.
    pub(super) fn take_grapple_offset(&self) -> Option<(f32, f32)> {
        let mut state = self.grapple.try_borrow_mut().ok()?;
        if !state.grappling && !state.being_grappled {
            return None;
        }
        let (x, y, _) = std::mem::take(&mut state.deferred_offset);
        Some((x, y))
    }
}

/// How much of a tween of `time` seconds has gone.
fn tween(elapsed: f32, time: f32) -> f32 {
    if time <= 0.0 { 1.0 } else { (elapsed / time).clamp(0.0, 1.0) }
}

#[cfg(test)]
mod tests;
