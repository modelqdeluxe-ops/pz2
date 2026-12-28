//! Bodies in someone's hands, as the world sees them: every frame the body
//! goes where the animation of the one who carries it says, and when it is
//! let go it is a corpse again, on the ground, in a container or on the
//! other side of a window.

use pz_characters::character::grapple::GrappleHold;
use pz_lua_api::bind_character_sim::LuaGameCharacter;
use pz_lua_api::lua_manager::LuaManager;
use pz_world::square_mutation::MutationEnv;

use crate::iso_world::IsoWorld;
use crate::sim::FrameSim;
use crate::world_models::WorldModels;

/// Beyond this nobody holds anybody: one of them was taken elsewhere.
const ARMS_LENGTH: f32 = 3.0;

/// What the animation of `id` asks of the body it holds.
fn hold_of(models: &WorldModels, id: i32) -> Option<GrappleHold> {
    let (player, animator) = models.animation(id)?;
    let (node, time, fraction) = animator.grappler_node(player)?;
    Some(GrappleHold {
        node: node.matching_grappled_anim_node.clone(),
        time,
        fraction,
        behaviour: node.grappler_offset_behaviour,
        forward: node.grapple_offset_forward,
        yaw: node.grapple_offset_yaw,
        tween: node.grapple_tween_in_time,
    })
}

/// The first square with a floor at or below `(x, y, z)`.
pub(crate) fn floor_below(env: &MutationEnv<'_>, x: i32, y: i32, z: i32) -> Option<i32> {
    let lowest = env.cell.chunks.get(&(x.div_euclid(8), y.div_euclid(8)))?.min_level;
    let floor = (lowest..=z).rev().find(|&z| {
        env.cell.get_grid_square(x, y, z).is_some_and(|s| s.borrow().treat_as_solid_floor(env.sprites))
    });
    // Nothing under it, as on the edge of a map: where it is.
    floor.or_else(|| env.cell.get_grid_square(x, y, z).map(|_| z))
}

impl IsoWorld {
    /// After the players' animations and before the zombies': each body in
    /// a player's hands hears what the animation said, and both are put in
    /// their places.
    pub(crate) fn join_carried(&mut self, models: &mut WorldModels, dt: f32) {
        // One picked up in this very frame is not in the world yet.
        self.take_in_lua_zombies();
        for p in crate::world_update::local_players().into_iter().flatten() {
            let Ok(mut chr) = p.try_borrow_mut() else { continue };
            let Some((id, written)) = chr.take_grappled_writes() else { continue };
            let Some(body) = self.zombies.iter_mut().find(|z| z.id == id) else {
                chr.let_go("");
                chr.forget_grappled();
                continue;
            };
            let body: &mut LuaGameCharacter = body;
            for (name, value) in written {
                hear(body, &name, value);
            }
            if !chr.is_grappling() {
                continue;
            }
            let apart = (chr.vars.x - body.vars.x).hypot(chr.vars.y - body.vars.y);
            if chr.path.vehicle.is_some() || chr.is_dead() || apart > ARMS_LENGTH {
                chr.let_go("");
                continue;
            }
            let hold = hold_of(models, chr.id);
            // Stopped before it was up: nothing holds it any longer.
            if hold.is_none() && !chr.is_do_continue_grapple() {
                chr.let_go("");
                continue;
            }
            chr.hold_grappled(body, hold.as_ref(), dt);
            if let Some((player, animator)) = models.animation_mut(body.id) {
                if body.is_thrown_body() {
                    // In the air it turns as its own animation says.
                    let thrower = (chr.vars.forward_x, chr.vars.forward_y);
                    let from = *body.zombie.carried.thrown_from.get_or_insert(thrower.1.atan2(thrower.0));
                    player.set_turning_from(Some(from));
                    let angle = player.angle();
                    body.set_forward_direction(angle.cos(), angle.sin());
                } else {
                    body.zombie.carried.thrown_from = None;
                    player.set_turning_from(None);
                }
                player.set_target_and_current_direction(body.vars.forward_x, body.vars.forward_y);
                if let Some(hold) = &hold {
                    animator.play_along(player, &hold.node, hold.fraction);
                }
            }
            chr.look_at_grappled(body);
        }
    }

    /// What was dropped and is not an item on the floor.
    fn stand_what_fell(&mut self, lua: &mut LuaManager) {
        if let Err(e) = pz_lua_api::carrying::stand_what_fell(&mut lua.thread) {
            self.log_update_error(format!("AddWorldInventoryItem: {e}"));
        }
    }

    /// The bodies thrown into a container that have got there.
    pub(crate) fn store_thrown_bodies(&mut self, lua: &mut LuaManager) {
        self.stand_what_fell(lua);
        // Nobody has thrown anything: there is no need to look at each.
        if !pz_characters::character::zombie::DEPOSITED.swap(false, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let there: Vec<i32> = self.zombies.iter().filter(|z| z.zombie.deposited).map(|z| z.id).collect();
        for id in there {
            let Some(at) = self.zombies.iter().position(|z| z.id == id) else { continue };
            let z = &mut self.zombies[at];
            z.zombie.deposited = false;
            let (Some(body), Some(into)) = (z.zombie.carried.body.clone(), z.zombie.carried.into.take()) else { continue };
            match pz_lua_api::carrying::deposit(&mut lua.thread, &into, &body) {
                Ok(true) => {
                    let Some(mut z) = self.take_zombie_out(id) else { continue };
                    z.let_go("");
                    z.lie_down_again();
                }
                // No room after all: it stays at its foot.
                Ok(false) => {}
                Err(e) => self.log_update_error(format!("throwGrappledIntoInventory: {e}")),
            }
        }
    }

    /// Every body in the air or in someone's hands goes to the ground: what
    /// is saved is a corpse.
    pub(crate) fn put_bodies_down(&mut self, lua: &mut LuaManager, sim: &FrameSim) {
        self.stand_what_fell(lua);
        let carried: Vec<i32> = self.zombies.iter().filter(|z| z.is_carried_body()).map(|z| z.id).collect();
        if carried.is_empty() {
            return;
        }
        for z in self.zombies.iter().filter(|z| z.is_carried_body()) {
            z.let_go("");
        }
        if let Err(e) = self.zombies_become_corpses(lua, sim, carried) {
            self.log_update_error(format!("a carried body could not be put down: {e:?}"));
        }
    }
}

/// Does `what` with the bodies people carry on the ground under them: in
/// the save they are corpses, and whoever carries them goes on.
pub(crate) fn lying<R>(cell: &mut pz_world::chunk::IsoCell, bodies: &[pz_world::save::visual::DeadBodyRef], what: impl FnOnce(&mut pz_world::chunk::IsoCell) -> R) -> R {
    let mut on = Vec::new();
    for body in bodies {
        let (x, y, z) = {
            let at = &body.borrow().base;
            (at.x.floor() as i32, at.y.floor() as i32, at.z.floor() as i32)
        };
        let square = (0..=z.max(0)).rev().find(|z| cell.get_grid_square(x, y, *z).is_some());
        let Some(square) = square.and_then(|z| cell.get_grid_square_mut(x, y, z)) else { continue };
        square.borrow_mut().push_corpse(body.clone());
        on.push((x, y, z, body));
    }
    let done = what(cell);
    for (x, y, z, body) in on {
        for z in (0..=z.max(0)).rev() {
            if let Some(square) = cell.get_grid_square_mut(x, y, z) {
                let mut square = square.borrow_mut();
                if let Some(at) = square.static_moving.iter().position(|other| std::rc::Rc::ptr_eq(other, body)) {
                    square.static_moving.remove(at);
                }
            }
        }
    }
    done
}

/// `$GrappledTarget.name=value`.
fn hear(body: &mut LuaGameCharacter, name: &str, value: Option<pz_anim::VariableValue>) {
    use pz_anim::AnimationVariableSource;
    let on = value.as_ref().is_some_and(|v| v.as_bool());
    if name.eq_ignore_ascii_case("bOnFloor") {
        body.vars.on_floor = on;
    } else if name.eq_ignore_ascii_case("fallOnFront") {
        body.environment.fall_on_front = on;
    } else {
        match value {
            Some(value) => {
                body.set_variable(name, value);
            }
            None => {
                AnimationVariableSource::clear_variable(body, name);
            }
        }
    }
}
