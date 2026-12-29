//! Less common things Lua asks of a character: forcing doors, the corpses
//! and containers around it, its firearm's mode, fire, contextual actions,
//! and what the player marked as unwanted.
//!
//! Each answers as the original does.

use super::{chr_of, float_arg, LuaGameCharacterRef, ISO_GAME_CHARACTER_CLASS, ISO_PLAYER_CLASS};
use crate::bind_java_util::{list_value, JavaList};
use crate::expose::{bool_arg, expose_class, int_arg, str_arg, ClassBuilder};
use crate::bind_misc_classes::Vector2;
use crate::item_tooltip::chr::{call_or, perk_level, static_field};
use crate::item_tooltip::tr;
use pz_kahlua::{LuaResult, Thread, Value};
use pz_world::square::IsoDirections;

fn yes(t: &mut Thread, obj: &Value, name: &str) -> LuaResult<bool> {
    Ok(call_or(t, obj, name, &[], Value::Bool(false))?.truthy())
}

/// A Lua array or a Java list, as values.
fn elements(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => o.as_any().downcast_ref::<JavaList>().map(JavaList::snapshot).unwrap_or_default(),
        Value::Table(t) => (1..).map(|i| t.rawget(&Value::from(i))).take_while(|v| !v.is_nil()).collect(),
        _ => Vec::new(),
    }
}

/// The containers of the objects of `square`.
fn containers_on(t: &mut Thread, square: &Value) -> LuaResult<Vec<Value>> {
    let objects = call_or(t, square, "getObjects", &[], Value::Nil)?;
    let mut out = Vec::new();
    for object in elements(&objects) {
        out.extend(containers_of(t, &object)?);
    }
    Ok(out)
}
fn containers_of(t: &mut Thread, object: &Value) -> LuaResult<Vec<Value>> {
    let n = call_or(t, object, "getContainerCount", &[], Value::Num(0.0))?.as_num().unwrap_or(0.0) as i32;
    let mut out = Vec::new();
    for i in 0..n {
        let container = call_or(t, object, "getContainerByIndex", &[Value::from(i)], Value::Nil)?;
        if !container.is_nil() {
            out.push(container);
        }
    }
    Ok(out)
}

/// Which containers the corpse menus want.
#[derive(Clone, Copy)]
enum Want {
    /// Room for the body the character carries.
    Room,
    /// A body inside.
    Body,
}
fn wanted(t: &mut Thread, chr: &Value, container: &Value, want: Want) -> LuaResult<bool> {
    Ok(match want {
        Want::Body => yes(t, container, "containsHumanCorpse")?,
        Want::Room => {
            let args = [chr.clone(), Value::Num(20.0)];
            call_or(t, container, "hasRoomFor", &args, Value::Bool(false))?.truthy()
        }
    })
}

fn corpses(b: &ClassBuilder, p: &ClassBuilder) {
    for (name, want) in [
        ("getSuitableContainersToDropCorpseInSquare", Want::Room),
        ("getSuitableContainersWithHumanCorpseInSquare", Want::Body),
    ] {
        b.method(name, move |c| {
            let (this, square, found) = (c.arg(0), c.arg(1), c.arg(2));
            let found = if found.is_nil() { list_value(Vec::new()) } else { found };
            for container in containers_on(c.thread, &square)? {
                if wanted(c.thread, &this, &container, want)? {
                    if let Value::Object(o) = &found {
                        if let Some(list) = o.as_any().downcast_ref::<JavaList>() {
                            list.push(container)?;
                        }
                    }
                }
            }
            Ok(c.push(found))
        });
    }
    for (name, want) in [
        ("getContextWorldSuitableContainersToDropCorpseInObjects", Want::Room),
        ("getContextWorldContainersWithHumanCorpse", Want::Body),
    ] {
        b.method(name, move |c| {
            let this = c.arg(0);
            let mut out: Vec<Value> = Vec::new();
            for object in elements(&c.arg(1)) {
                for container in containers_of(c.thread, &object)? {
                    if !out.iter().any(|o| o.raw_equals(&container)) && wanted(c.thread, &this, &container, want)? {
                        out.push(container);
                    }
                }
            }
            Ok(c.push(list_value(out)))
        });
    }
    // The nearest body on the ground within a step.
    p.method("findClosestCorpseOnGroundToPickup", |c| {
        let (x, y, z) = {
            let chr = chr_of(c)?;
            let o = chr.borrow();
            (o.vars.x, o.vars.y, o.vars.z.floor() as i32)
        };
        let mut best: Option<(f32, pz_world::save::visual::DeadBodyRef)> = None;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let at = (x.floor() as i32 + dx, y.floor() as i32 + dy, z);
                let bodies = crate::bind_world::with_cell_square(at.0, at.1, at.2, |s| s.static_moving.to_vec());
                for body in bodies.unwrap_or_default() {
                    let d = {
                        let b = body.borrow();
                        (b.base.x - x).powi(2) + (b.base.y - y).powi(2)
                    };
                    if d <= 1.5 * 1.5 && best.as_ref().is_none_or(|(near, _)| d < *near) {
                        best = Some((d, body));
                    }
                }
            }
        }
        Ok(c.push(best.map(|(_, b)| crate::bind_dead_body::dead_body_value(&b)).unwrap_or_default()))
    });
    // `burnCorpse(body)`: a fire where it lies.
    b.method("burnCorpse", |c| {
        let body = c.arg(1);
        let square = call_or(c.thread, &body, "getSquare", &[], Value::Nil)?;
        if square.is_nil() {
            return Ok(0);
        }
        let Value::Table(fires) = c.thread.globals().get_str("IsoFireManager") else { return Ok(0) };
        let start = fires.get_str("StartFire");
        let cell = crate::bind_world::current_cell();
        c.thread.call1(&start, &[cell, square, Value::Bool(true), Value::Num(100.0), Value::Num(700.0)])?;
        Ok(0)
    });
}

fn hands(b: &ClassBuilder) {
    // `isPrimaryEquipped(type)`: the item in the main hand, by full or
    // short type.
    b.method("isPrimaryEquipped", |c| {
        let Some(wanted) = str_arg(c, 1) else { return Ok(c.push(false)) };
        let item = chr_of(c)?.borrow().items.primary_hand_item();
        let v = item.is_some_and(|i| {
            let i = i.borrow();
            i.get_full_type() == *wanted || i.get_type() == &*wanted
        });
        Ok(c.push(v))
    });
    b.method("getPrimaryHandType", |c| {
        let item = chr_of(c)?.borrow().items.primary_hand_item();
        Ok(c.push(item.map(|i| Value::from(i.borrow().get_type().to_string())).unwrap_or_default()))
    });
    b.method("setFireMode", |c| {
        let mode = c.arg(1);
        let item = chr_of(c)?.borrow().items.primary_hand_item();
        if let Some(item) = item {
            let item = crate::bind_items::item_value(&item);
            call_or(c.thread, &item, "setFireMode", &[mode], Value::Nil)?;
        }
        Ok(0)
    });
    // `hasAwkwardHands()`: thick gloves, or somebody who is all thumbs.
    b.method("hasAwkwardHands", |c| {
        let sm = crate::bind_registry::shared_script_manager();
        let chr = chr_of(c)?;
        let o = chr.borrow();
        Ok(c.push(o.is_wearing_awkward_gloves(&sm) || o.has_trait(&sm, "ALL_THUMBS").unwrap_or(false)))
    });
    // `addCombatMuscleStrain(item[, hitCount[, multiplier]])`.
    b.method("addCombatMuscleStrain", |c| {
        let item = crate::bind_items::item_arg_value(&c.arg(1)).map(|i| i.borrow().clone());
        let hits = if c.nargs() > 2 { int_arg(c, 2) } else { 1 };
        let scale = if c.nargs() > 3 { float_arg(c, 3) } else { 1.0 };
        crate::bind_states::with_state_cx(c, |chr, cx| {
            chr.add_combat_muscle_strain(cx.sm, cx.chars, cx.ctx, item.as_ref(), hits, scale);
        })?;
        Ok(0)
    });
}

fn getters(b: &ClassBuilder, p: &ClassBuilder) {
    b.method("isSeatedInVehicle", |c| {
        let v = chr_of(c)?.borrow().path.vehicle.is_some();
        Ok(c.push(v))
    });
    // `isDriving()`: at the wheel of a car that moves.
    b.method("isDriving", |c| {
        let this = c.arg(0);
        let vehicle = call_or(c.thread, &this, "getVehicle", &[], Value::Nil)?;
        if vehicle.is_nil() {
            return Ok(c.push(false));
        }
        let wheel = call_or(c.thread, &vehicle, "isDriver", &[this], Value::Bool(false))?.truthy();
        let stopped = call_or(c.thread, &vehicle, "isStopped", &[], Value::Bool(true))?.truthy();
        Ok(c.push(wheel && !stopped))
    });
    p.method("isLookingWhileInVehicle", |c| {
        let chr = chr_of(c)?;
        let o = chr.borrow();
        Ok(c.push(o.path.vehicle.is_some() && o.environment.looking_while_in_vehicle))
    });
    // `isEnduranceSufficientForAction()`: not at the last level of
    // tiredness.
    b.method("isEnduranceSufficientForAction", |c| {
        let sm = crate::bind_registry::shared_script_manager();
        let v = chr_of(c)?.borrow().moodle_level(&sm, "ENDURANCE") < 4;
        Ok(c.push(v))
    });
    b.method("getReadPrintMedia", |c| {
        let chr = chr_of(c)?;
        let ids = chr.borrow().read_print_media.keys().map(Value::from).collect();
        Ok(c.push(list_value(ids)))
    });
    // How far the blows of a builder carry: less with skill.
    for (name, perk) in [("getHammerSoundMod", "Woodwork"), ("getWeldingSoundMod", "MetalWelding")] {
        b.method(name, move |c| {
            let this = c.arg(0);
            let perks = c.thread.globals().get_str("Perks");
            let perk = if perks.is_nil() { Value::Nil } else { c.thread.table_get(&perks, &Value::str(perk))? };
            let level = call_or(c.thread, &this, "getPerkLevel", &[perk], Value::Num(0.0))?;
            let v = match level.as_num().unwrap_or(0.0) as i32 {
                0 | 1 => 1.0,
                2 => 0.8,
                3 => 0.6,
                _ => 0.4,
            };
            Ok(c.push(Value::Num(v)))
        });
    }
    b.method("getAnimationTimeDelta", |c| {
        let v = super::current_sim_context().multiplier() / 60.0;
        Ok(c.push(Value::Num(f64::from(v))))
    });
    // `getFatigueMod()`: less with the fitness.
    b.method("getFatigueMod", |c| {
        let this = c.arg(0);
        let level = perk_level(c.thread, &this, "Fitness")?;
        let v = [1.0, 0.95, 0.92, 0.89, 0.87, 0.85, 0.83, 0.81, 0.79, 0.77, 0.75].get(level.max(0) as usize);
        Ok(c.push(Value::Num(v.copied().unwrap_or(1.0))))
    });
    b.method("getRunSpeedModifier", |c| {
        let v = chr_of(c)?.borrow().player.run_speed_modifier;
        Ok(c.push(Value::Num(f64::from(v))))
    });
    b.method("calculateBaseSpeed", |c| {
        let mut v = 0.8;
        crate::bind_states::with_state_cx(c, |chr, cx| v = chr.calculate_base_speed(cx))?;
        Ok(c.push(Value::Num(f64::from(v))))
    });
    // `faceThisObjectAlt(object)`: a door is faced where its leaf is now,
    // which is where its curtain hangs; the rest as always.
    b.method("faceThisObjectAlt", |c| {
        let (this, object) = (c.arg(0), c.arg(1));
        let point = Vector2::new(0.0, 0.0);
        if !crate::bind_globals::instance_of(&object, "IsoDoor") {
            call_or(c.thread, &this, "faceThisObject", &[object], Value::Nil)?;
            return Ok(0);
        }
        let point = Value::Object(std::rc::Rc::new(point));
        call_or(c.thread, &object, "getFacingPositionAlt", &[point.clone()], Value::Nil)?;
        let (Some(x), Some(y)) = (
            call_or(c.thread, &point, "getX", &[], Value::Nil)?.as_num(),
            call_or(c.thread, &point, "getY", &[], Value::Nil)?.as_num(),
        ) else { return Ok(0) };
        call_or(c.thread, &this, "faceLocationF", &[Value::Num(x), Value::Num(y)], Value::Nil)?;
        Ok(0)
    });
    b.method("getAnimationDebug", |c| Ok(c.push("")));
    b.method("getDebugMonitor", |c| Ok(c.push(Value::Nil)));
    // A development window's recorder: nothing to attach in the game.
    for name in ["setDebugMonitor", "setAnimRecorderActive"] {
        b.method(name, |_| Ok(0));
    }
    b.method("getSitOnFurnitureDirection", |c| {
        let dir = chr_of(c)?.borrow().path.sit_on_furniture_direction;
        Ok(c.push(dir.map_or(Value::Nil, |d| {
            crate::expose::enum_value(crate::bind_iso_enums::ISO_DIRECTIONS, &format!("{d:?}"))
        })))
    });
    b.method("setSitOnFurnitureDirection", |c| {
        let dir = match c.arg(1) {
            Value::Object(o) => IsoDirections::from_name(&o.to_lua_string()),
            _ => None,
        };
        chr_of(c)?.borrow_mut().path.sit_on_furniture_direction = dir;
        Ok(0)
    });
    b.method("setNoDamage", |c| {
        let v = bool_arg(c, 1);
        chr_of(c)?.borrow_mut().vars.no_damage = v;
        Ok(0)
    });
    b.method("isCloseKilled", |c| {
        let v = chr_of(c)?.borrow().vars.close_killed;
        Ok(c.push(v))
    });
    b.method("getLastHitPart", |c| {
        let v = chr_of(c)?.borrow().vars.last_hit_part;
        Ok(c.push(v.to_string()))
    });
    for name in ["setCurrentSquare", "setCurrent"] {
        b.method(name, |c| {
            let pos = crate::bind_world::square_coords(&c.arg(1));
            chr_of(c)?.borrow_mut().path.current_square = pos;
            Ok(0)
        });
    }
    // `setCurrentSquareFromPosition([x, y[, z]])`: the square there, or the
    // first below it.
    b.method("setCurrentSquareFromPosition", |c| {
        let chr = chr_of(c)?;
        let (x, y, z) = {
            let chr = chr.borrow();
            let or = |i: usize, v: f32| c.arg(i).as_num().map_or(v, |n| n as f32);
            (or(1, chr.vars.x), or(2, chr.vars.y), or(3, chr.vars.z))
        };
        let (x, y, z) = (x.floor() as i32, y.floor() as i32, z.floor() as i32);
        let there = |z: i32| crate::bind_world::square_coords(&crate::bind_world::square_value(x, y, z));
        let square = there(z).or_else(|| (0..=z).rev().find_map(there));
        chr.borrow_mut().path.current_square = square;
        Ok(0)
    });
    b.method("setLastHeardSound", |c| {
        let at = [1, 2, 3].map(|i| crate::expose::int_arg(c, i));
        chr_of(c)?.borrow_mut().zombie.last_heard_sound = at.into();
        Ok(0)
    });
    // `applyDamage(n)`: less health, whoever they are.
    b.method("applyDamage", |c| {
        let n = crate::expose::num_arg(c, 1) as f32;
        let ctx = crate::bind_character_sim::current_sim_context();
        let chr = chr_of(c)?;
        let mut chr = chr.borrow_mut();
        let left = (chr.health - n).max(0.0);
        chr.set_health(&*ctx, left);
        Ok(0)
    });
    b.method("playBloodSplatterSound", |c| {
        let this = c.arg(0);
        call_or(c.thread, &this, "playSoundLocal", &[Value::str("BloodSplatter")], Value::Nil)?;
        Ok(0)
    });
    b.method("setHurtSound", |c| {
        let v = crate::expose::str_arg(c, 1).map(|s| s.to_string()).unwrap_or_default();
        chr_of(c)?.borrow_mut().zombie.hurt_sound = v;
        Ok(0)
    });
    b.method("isBeingGrappled", |c| {
        let v = chr_of(c)?.borrow().is_being_grappled();
        Ok(c.push(v))
    });
    b.method("splatBloodFloorBig", |c| {
        let chr = chr_of(c)?;
        let at = {
            let chr = chr.borrow();
            chr.path.current_square.map(|_| (chr.vars.x, chr.vars.y, chr.vars.z, pz_core::random::next(20)))
        };
        if let Some(at) = at {
            crate::new_chunk::splat(&[at])?;
        }
        Ok(0)
    });
    // Whether nobody sees them: what is not on a player's screen is not drawn.
    b.method("isSceneCulled", |c| {
        let v = chr_of(c)?.borrow().is_visible_to_player.iter().all(|seen| !seen);
        Ok(c.push(v))
    });
    // The square an explosive that is thrown should reach: it goes where the
    // mouse is here, and nobody asks for this one.
    b.method("setAttackTargetSquare", |_| Ok(0));
    // `setSolid(on)`: whether others run into them.
    b.method("setSolid", |c| {
        let v = bool_arg(c, 1);
        chr_of(c)?.borrow_mut().vars.not_solid = !v;
        Ok(0)
    });
    // `onHitByVehicle(vehicle, speed, dir, where)`.
    b.method("onHitByVehicle", |c| {
        let pair = |v: Value| match &v {
            Value::Object(o) => o.as_any().downcast_ref::<crate::bind_misc_classes::Vector2>().map_or((0.0, 0.0), |v| (v.x.get(), v.y.get())),
            _ => (0.0, 0.0),
        };
        let vehicle = c.arg(1);
        let driver = call_or(c.thread, &vehicle, "getDriver", &[], Value::Nil)?;
        let driver = crate::bind_character_sim::chr_from_value(&driver).map(|d| d.borrow().id);
        let hit = pz_characters::character::vehicles::VehicleHit {
            speed: crate::expose::num_arg(c, 2) as f32,
            dir: pair(c.arg(3)),
            at: pair(c.arg(4)),
            first: true,
            driver,
        };
        crate::bind_states::with_state_cx(c, |chr, cx| chr.on_hit_by_vehicle(&hit, cx))?;
        Ok(0)
    });
    b.method("setDoContinueGrapple", |c| {
        let v = bool_arg(c, 1);
        chr_of(c)?.borrow().set_do_continue_grapple(v);
        Ok(0)
    });
    b.method("setDoGrappleLetGo", |c| {
        let chr = chr_of(c)?;
        let chr = chr.borrow();
        chr.set_do_grapple(false);
        chr.set_do_continue_grapple(false);
        Ok(0)
    });
}

/// The square ahead of a character towards `dir`, and what can be climbed
/// or forced between both.
pub(crate) fn between(chr: &LuaGameCharacterRef, dir: IsoDirections) -> LuaResult<Option<pz_pathfind::mover::ObjectRef>> {
    use pz_characters::character::state::StateWorld;
    let Some((x, y, z)) = chr.borrow().path.current_square else { return Ok(None) };
    let (dx, dy) = dir.delta();
    crate::bind_climb::with_query_world(|w| {
        Ok(StateWorld::<crate::bind_characters::LuaItem>::hoppable_between(w, (x, y, z), (x + dx, y + dy, z)))
    })
}

fn deeds(b: &ClassBuilder, p: &ClassBuilder) {
    // `triggerContextualAction(name, ...)`: `Hook.ContextualAction`.
    b.method("triggerContextualAction", |c| {
        let mut args = vec![c.arg(1), c.arg(0)];
        args.extend((2..c.nargs()).map(|i| c.arg(i)));
        crate::contextual_action::trigger_from_lua(c.thread, &args);
        Ok(0)
    });
    p.method("hopFence", |c| {
        let Value::Object(o) = c.arg(1) else { return Ok(c.push(false)) };
        let test = bool_arg(c, 2);
        let Some(dir) = IsoDirections::from_name(&o.to_lua_string()) else { return Ok(c.push(false)) };
        let chr = chr_of(c)?;
        let can = between(&chr, dir)?.is_some();
        if can && !test {
            pz_pathfind::mover::PathMover::climb_over_fence(&mut *chr.borrow_mut(), dir);
        }
        Ok(c.push(can))
    });
    // `getContextDoorOrWindowOrWindowFrame(dir)`: what the interact key
    // would use towards `dir`.
    p.method("getContextDoorOrWindowOrWindowFrame", |c| {
        let dir = match c.arg(1) {
            Value::Object(o) => IsoDirections::from_name(&o.to_lua_string()),
            _ => None,
        };
        let chr = chr_of(c)?;
        let query = {
            let o = chr.borrow();
            o.path.current_square.map(|square| pz_characters::character::player::context::ContextQuery {
                chr: o.id,
                square,
                facing: o.vars.dir,
                x: o.vars.x,
                y: o.vars.y,
                shift: false,
                ticks_since_pressed_movement: 0.0,
                grappling: o.is_dragging_corpse(),
                time_pressed_context: 0.0,
                ignore_auto_vault: o.vars.ignore_auto_vault,
            })
        };
        let (Some(query), Some(dir)) = (query, dir) else { return Ok(c.push(Value::Nil)) };
        let found = crate::bind_climb::with_query_world(|w| Ok(w.context_door_or_window_object_at(&query, dir)))?;
        let v = found.map(|o| crate::contextual_action::object_value_of(o)).transpose()?.unwrap_or_default();
        Ok(c.push(v))
    });
    // `SetOnFire()`/`setOnFire(on)`: the flag; the flames and the damage
    // are the character's own update.
    b.method("SetOnFire", |c| {
        burn(&chr_of(c)?, true);
        Ok(0)
    });
    b.method("setOnFire", |c| {
        let on = bool_arg(c, 1);
        burn(&chr_of(c)?, on);
        Ok(0)
    });
    // `Callout()` and, from the wheel of gestures, `Callout(gesture)`.
    b.method("Callout", |c| {
        let this = c.arg(0);
        if c.nargs() > 1 && !call_or(c.thread, &this, "isCanShout", &[], Value::Bool(true))?.truthy() {
            return Ok(0);
        }
        let chr = chr_of(c)?;
        call_out(c.thread, &this, &chr)?;
        if bool_arg(c, 1) {
            let hand = call_or(c.thread, &this, "getPrimaryHandItem", &[], Value::Nil)?;
            let with = noise_maker(c.thread, &this, hand)?.map(|(sound, _, first)| {
                format!("{}_{}", sound.as_str().unwrap_or_default(), if first { "primary" } else { "secondary" })
            });
            chr.borrow_mut().vars.shout_type = with.unwrap_or_default();
            call_or(c.thread, &this, "playEmote", &[Value::str("shout")], Value::Nil)?;
        }
        Ok(0)
    });
    // `ReadLiterature(book)`: the mood it leaves, what it teaches, and one
    // use of it if it is read only once.
    b.method("ReadLiterature", |c| {
        let (this, book) = (c.arg(0), c.arg(1));
        if book.is_nil() {
            return Ok(0);
        }
        let t = &mut *c.thread;
        let stats = call_or(t, &this, "getStats", &[], Value::Nil)?;
        let change = call_or(t, &book, "getStressChange", &[], Value::Num(0.0))?;
        let stress = static_field(t, "CharacterStat", "STRESS");
        call_or(t, &stats, "add", &[stress, change], Value::Nil)?;
        let damage = call_or(t, &this, "getBodyDamage", &[], Value::Nil)?;
        call_or(t, &damage, "JustReadSomething", &[book.clone()], Value::Nil)?;
        for recipe in elements(&call_or(t, &book, "getLearnedRecipes", &[], Value::Nil)?) {
            call_or(t, &this, "learnRecipe", &[recipe], Value::Nil)?;
        }
        let once = static_field(t, "ItemTag", "CONSUME_ON_READ");
        if !once.is_nil() && call_or(t, &book, "hasTag", &[once], Value::Bool(false))?.truthy() {
            call_or(t, &book, "Use", &[], Value::Nil)?;
        }
        Ok(0)
    });
    // `updateEquippedRadioFreq()`: the devices in the hands listen where
    // they are tuned already.
    b.method("updateEquippedRadioFreq", |_| Ok(0));
    b.method("getBodyDamageRemote", |c| {
        let this = c.arg(0);
        let v = call_or(c.thread, &this, "getBodyDamage", &[], Value::Nil)?;
        Ok(c.push(v))
    });
}

/// What somebody shouts: a word and their voice, or whatever they carry to
/// make noise with. In a low voice if they go crouched.
fn call_out(t: &mut Thread, this: &Value, chr: &LuaGameCharacterRef) -> LuaResult<()> {
    let hand = call_or(t, this, "getPrimaryHandItem", &[], Value::Nil)?;
    let megaphone = static_field(t, "ItemTag", "MEGAPHONE");
    let loud = !hand.is_nil() && !megaphone.is_nil() && call_or(t, &hand, "hasTag", &[megaphone], Value::Bool(false))?.truthy();
    let mut radius = if loud { 90 } else { 30 };
    let mut text = String::new();
    let mut voice = None;
    let one = crate::bind_misc::random_below(3);
    let tutorial = crate::bind_core::shared_core().borrow().is_tutorial().unwrap_or(false);
    let sneaking = chr.borrow().environment.sneaking;
    if tutorial {
        text = tr("IGUI_PlayerText_CalloutTutorial");
        voice = Some("ShoutHey");
    } else if sneaking {
        radius = if loud { 18 } else { 6 };
        text = tr(["IGUI_PlayerText_Callout1Sneak", "IGUI_PlayerText_Callout2Sneak", "IGUI_PlayerText_Callout3Sneak"][one as usize % 3]);
        voice = Some(match (one == 2, loud) {
            (false, false) => "WhisperPsst",
            (false, true) => "WhisperMegaphonePsst",
            (true, false) => "WhisperHey",
            (true, true) => "WhisperMegaphoneHey",
        });
    } else if let Some((sound, times, _)) = noise_maker(t, this, hand)? {
        call_or(t, this, "playSound", &[sound], Value::Nil)?;
        radius = (radius as f32 * times) as i32;
    } else {
        text = tr(["IGUI_PlayerText_Callout1New", "IGUI_PlayerText_Callout2New", "IGUI_PlayerText_Callout3New"][one as usize % 3]);
        voice = Some(if loud { "ShoutMegaphoneHey" } else { "ShoutHey" });
    }
    if let Some(voice) = voice {
        call_or(t, this, "playerVoiceSound", &[Value::str(voice)], Value::Nil)?;
    }
    let request = {
        let chr = chr.borrow();
        chr.world_sound_request(radius, radius, false).with_source(Some(chr.sound_source()))
    };
    crate::bind_zombie::emit_world_sound(t, request, this.clone(), crate::bind_zombie::NoiseKind::Once)?;
    call_or(t, this, "SayShout", &[Value::str(&text)], Value::Nil)?;
    chr.borrow_mut().environment.call_out = true;
    Ok(())
}

/// A whistle or the like, in the hands or worn: its sound, how much further
/// than a voice it carries, and whether it is in the first hand.
fn noise_maker(t: &mut Thread, this: &Value, hand: Value) -> LuaResult<Option<(Value, f32, bool)>> {
    let mut candidates = vec![hand, call_or(t, this, "getSecondaryHandItem", &[], Value::Nil)?];
    let worn = call_or(t, this, "getWornItems", &[], Value::Nil)?;
    let n = call_or(t, &worn, "size", &[], Value::Num(0.0))?.as_num().unwrap_or(0.0) as i32;
    for i in 0..n {
        candidates.push(call_or(t, &worn, "getItemByIndex", &[Value::from(i)], Value::Nil)?);
    }
    for (i, item) in candidates.into_iter().enumerate() {
        let sound = call_or(t, &item, "getShoutType", &[], Value::Nil)?;
        if !sound.is_nil() {
            let times = call_or(t, &item, "getShoutMultiplier", &[], Value::Num(1.0))?.as_num().unwrap_or(1.0);
            return Ok(Some((sound, times as f32, i == 0)));
        }
    }
    Ok(None)
}

pub(super) fn burn(chr: &LuaGameCharacterRef, on: bool) {
    let mut o = chr.borrow_mut();
    o.vars.on_fire = on;
    o.body_damage.is_on_fire = on;
}

fn player(p: &ClassBuilder) {
    // `setUnwanted(type, unwanted)`: what `isUnwanted` reads.
    p.method("setUnwanted", |c| {
        let Some(id) = str_arg(c, 1) else { return Ok(0) };
        let unwanted = bool_arg(c, 2);
        let table = chr_of(c)?.borrow_mut().get_mod_data();
        table.rawset(Value::str(&format!("itemUnwanted:{id}")), Value::Bool(unwanted));
        Ok(0)
    });
    p.method("nullifyAiming", |c| {
        chr_of(c)?.borrow_mut().vars.is_aiming = false;
        Ok(0)
    });
    p.method("getCardinalDirection", |c| {
        let angle = {
            let chr = chr_of(c)?;
            let chr = chr.borrow();
            chr.vars.forward_y.atan2(chr.vars.forward_x)
        };
        let i = crate::bind_iso_enums::cardinal_from_angle_index(angle);
        let name = ["N", "NW", "W", "SW", "S", "SE", "E", "NE"][i & 7];
        Ok(c.push(crate::expose::enum_value(crate::bind_iso_enums::ISO_DIRECTIONS, name)))
    });
    p.method("isAuthorizeMeleeAction", |c| {
        let v = chr_of(c)?.borrow().player.authorize_hand_to_hand_action;
        Ok(c.push(v))
    });
    p.method("setAuthorizeShoveStomp", |c| {
        let v = bool_arg(c, 1);
        chr_of(c)?.borrow_mut().player.authorize_hand_to_hand = v;
        Ok(0)
    });
    for name in ["isSaveFileInUse", "isSeeNonPvpZone", "checkZonesInterception"] {
        p.method(name, |c| Ok(c.push(false)));
    }
    p.method("getRole", |c| Ok(c.push(crate::shared_world::role::plain())));
    for name in [
        "addSelectedZoneForHighlight", "resetSelectedZonesForHighlight", "setSeeNonPvpZone", "setRole",
        "setOffSetXUI", "setOffSetYUI", "startReceivingBodyDamageUpdates", "stopReceivingBodyDamageUpdates",
        "setMeleeHitSurface",
    ] {
        p.method(name, |_| Ok(0));
    }
    p.method("playRangedWeaponShootSound", |c| {
        let shot = str_arg(c, 1).map_or(Ok(0), |name| chr_of(c).map(|chr| crate::bind_eat::shot(&chr, &name)))?;
        Ok(c.push(shot as f64))
    });
    p.method("isPlayingAttackLoopSound", |c| {
        let name = str_arg(c, 1).unwrap_or_default();
        let v = crate::bind_eat::burst_goes_on(&chr_of(c)?, &name);
        Ok(c.push(v))
    });
    p.method("startAttackLoopSound", |c| {
        if let Some(name) = str_arg(c, 1) {
            crate::bind_eat::start_burst(&chr_of(c)?, &name);
        }
        Ok(0)
    });
    p.method("stopPlayerVoiceSound", |c| {
        let line = str_arg(c, 1).unwrap_or_default();
        crate::bind_eat::stop_voice(&chr_of(c)?, &line);
        Ok(0)
    });
    p.method("AttemptAttack", |c| {
        chr_of(c)?.borrow_mut().player.asked_to_attack = Some(None);
        Ok(c.push(false))
    });
    p.method("DoAttack", |c| {
        let click_sound = str_arg(c, 2).map(|s| s.to_string());
        chr_of(c)?.borrow_mut().player.asked_to_attack = Some(click_sound);
        Ok(c.push(false))
    });
}

/// `sendObjectChange(change[, table | key, value, ...])`: with one machine
/// playing, what is sent comes back to the same character.
fn changes(b: &ClassBuilder) {
    b.method("sendObjectChange", |c| {
        let (this, change) = (c.arg(0), c.arg(1));
        let name = match &change {
            Value::Str(s) => s.to_string(),
            v => call_or(c.thread, v, "getName", &[], Value::Nil)?.as_str().unwrap_or_default().to_string(),
        };
        // `{ success = true }`, or the same as pairs of arguments.
        let given = |key: &str| match c.arg(2) {
            Value::Table(t) => t.get_str(key),
            _ => (2..c.nargs()).step_by(2).find(|&i| c.arg(i).as_str() == Some(key)).map_or(Value::Nil, |i| c.arg(i + 1)),
        };
        let nothing: &[Value] = &[];
        match name.as_str() {
            // The mechanics window waits for it to say how it went.
            "mechanicActionDone" => {
                let success = Value::Bool(given("success").truthy());
                super::fire_event(c.thread, "OnMechanicActionDone", &[this, success]);
            }
            "wakeUp" => drop(call_or(c.thread, &this, "forceAwake", nothing, Value::Nil)?),
            "StopBurning" => drop(call_or(c.thread, &this, "StopBurning", nothing, Value::Nil)?),
            "Cough" => drop(call_or(c.thread, &this, "triggerCough", nothing, Value::Nil)?),
            "AddZombieKill" => {
                let kills = call_or(c.thread, &this, "getZombieKills", nothing, Value::Num(0.0))?.as_num().unwrap_or(0.0);
                call_or(c.thread, &this, "setZombieKills", &[Value::Num(kills + 1.0)], Value::Nil)?;
            }
            "exitVehicle" => {
                let vehicle = call_or(c.thread, &this, "getVehicle", nothing, Value::Nil)?;
                call_or(c.thread, &vehicle, "exit", &[this.clone()], Value::Nil)?;
            }
            "setHaloNote" => {
                let args = ["note", "r", "g", "b", "dispTime"].map(given);
                call_or(c.thread, &this, "setHaloNote", &args, Value::Nil)?;
            }
            _ => {}
        }
        Ok(0)
    });
}

pub(super) fn register(thread: &mut Thread) {
    let b = expose_class(thread, ISO_GAME_CHARACTER_CLASS, None);
    changes(&b);
    let p = expose_class(thread, ISO_PLAYER_CLASS, Some(ISO_GAME_CHARACTER_CLASS));
    corpses(&b, &p);
    hands(&b);
    getters(&b, &p);
    deeds(&b, &p);
    player(&p);
}

#[cfg(test)]
mod tests;
