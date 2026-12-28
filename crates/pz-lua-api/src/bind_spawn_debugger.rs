//! Build 42.22 `LuaManager$GlobalObject` entity-spawning and Kahlua
//! debugger/reflection globals:
//! - Spawning: `createRandomDeadBody`, `createZombie`, `addZombiesInOutfit`,
//!   `spawnHorde`, `addVehicle`, `addVehicleDebug`
//! - Debugger breakpoints: `hasDataBreakpoint`, `hasDataReadBreakpoint`,
//!   `toggleBreakOnChange`, `toggleBreakOnRead`
//! - Class reflection: `getNumClassFields`, `getClassField`,
//!   `getClassFieldVal`, `getNumClassFunctions`, `getClassFunction`,
//!   `getMethodParameterCount`, `getMethodParameter`
//! - Coroutine stack inspection: `getCoroutineTop`, `getCoroutineObjStack`,
//!   `getCoroutineCallframeStack`

use crate::bind_character_sim::character_value;
use crate::bind_characters::desc_arg;
use crate::bind_dead_body::dead_body_value;
use crate::bind_world::{square_coords, with_cell_square_mut};
use crate::expose::{bool_arg, expose_class, global, int_arg, num_arg, str_arg, JavaEnum};
use crate::lua_zombies::{self, Order};
use pz_kahlua::value::LuaObject;
use pz_kahlua::{TableRef, Thread, Value};
use pz_vehicles::lua::vehicle_value;
use pz_vehicles::vehicle::{BaseVehicle, VehicleRef};
use pz_world::save::visual::{CorpseVisual, HumanVisual, IsoDeadBody, MovingBase};
use pz_world::IsoDirections;
use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub const REFLECT_FIELD_CLASS: &str = "java.lang.reflect.Field";
pub const REFLECT_METHOD_CLASS: &str = "java.lang.reflect.Method";
pub const LUA_CALL_FRAME_CLASS: &str = "se.krka.kahlua.vm.LuaCallFrame";

#[derive(Default)]
struct SpawnDebuggerState {
    next_body_id: i16,
    write_breakpoints: HashMap<usize, HashSet<String>>,
    read_breakpoints: HashMap<usize, HashSet<String>>,
}

thread_local! {
    static STATE: RefCell<SpawnDebuggerState> = RefCell::new(SpawnDebuggerState::default());
}

pub(crate) fn reset_session_handles() {
    STATE.with(|s| *s.borrow_mut() = SpawnDebuggerState::default());
}

struct ReflectField {
    name: String,
    owner: String,
}

impl LuaObject for ReflectField {
    fn class_name(&self) -> &str {
        REFLECT_FIELD_CLASS
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct ReflectMethod {
    name: String,
    owner: String,
}

impl LuaObject for ReflectMethod {
    fn class_name(&self) -> &str {
        REFLECT_METHOD_CLASS
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct LuaCallFrameObj {
    filename: String,
    line: i32,
    description: String,
}

impl LuaObject for LuaCallFrameObj {
    fn class_name(&self) -> &str {
        LUA_CALL_FRAME_CLASS
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn dir_from_value(v: &Value) -> Option<IsoDirections> {
    match v {
        Value::Object(o) => o
            .as_any()
            .downcast_ref::<JavaEnum>()
            .filter(|e| e.class == crate::bind_iso_enums::ISO_DIRECTIONS)
            .and_then(|e| IsoDirections::from_name(e.name)),
        Value::Str(s) => IsoDirections::from_name(s),
        Value::Num(n) => IsoDirections::ALL.get((*n as usize) & 7).copied(),
        _ => None,
    }
}

/// `femaleChance`: `null` leaves it to the zombie.
pub(crate) fn chance_arg(c: &pz_kahlua::NativeCall<'_>, i: usize) -> Option<i32> {
    match c.arg(i) {
        Value::Num(n) => Some((n as i32).clamp(0, 100)),
        _ => None,
    }
}

/// The vehicle `script`: any at all with no name, and `None` if there is no
/// such script.
fn new_vehicle(thread: &mut Thread, script: &str) -> Option<VehicleRef> {
    let v = BaseVehicle::new();
    let script = match script.trim() {
        "" => v.choose_random_script()?.borrow().full_name(),
        _ if pz_vehicles::vehicle::find_vehicle_script(script).is_some() => script.to_string(),
        _ => {
            (thread.log)(&format!("No such vehicle script \"{script}\""));
            return None;
        }
    };
    v.set_script_name(&script);
    v.set_script(&script);
    Some(v)
}

/// `IsoChunk.doSpawnedVehiclesInInvalidPosition(v)`, which answers whether
/// the vehicle can be there: outside or on a parking space, and not on top of
/// another one. If it can, it enters the world.
fn enters_the_world(v: &VehicleRef) -> bool {
    let (x, y, z) = (v.x().floor() as i32, v.y().floor() as i32, v.z().floor() as i32);
    let parking = || crate::bind_world::read_world(|w| w.meta_grid.as_ref().is_some_and(|m| m.vehicle_zone_at(x, y, z).is_some())) == Some(true);
    let outside = crate::bind_world::square_queries::square_is_outside(x, y, z);
    // No answer: no such square.
    let Ok(outside) = outside else { return false };
    if !(outside || parking()) || !pz_vehicles::spawn::fits(v) {
        return false;
    }
    pz_vehicles::manager::add_to_world(v);
    true
}

fn breakpoint_key(v: &Value) -> String {
    match v {
        Value::Nil => "nil".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Num(n) => format!("{n}"),
        Value::Str(s) => s.to_string(),
        other => pz_kahlua::exec::java_value_of(other),
    }
}

fn table_of_value(thread: &Thread, v: &Value) -> Option<(TableRef, String)> {
    match v {
        Value::Table(t) => Some((t.clone(), "table".to_string())),
        Value::Object(o) => {
            let cls = o.class_name().to_string();
            let mt = thread.raw_metatable(v).ok().flatten()?;
            let idx = mt.get_str("__index");
            match idx {
                Value::Table(t) => Some((t, cls)),
                _ => Some((mt, cls)),
            }
        }
        _ => None,
    }
}

fn is_callable(v: &Value) -> bool {
    matches!(v, Value::Closure(_) | Value::Native(_))
}

fn collect_members(thread: &Thread, v: &Value, want_functions: bool) -> (String, Vec<String>) {
    let Some((tbl, owner)) = table_of_value(thread, v) else {
        return (String::new(), Vec::new());
    };
    let entries = tbl.try_entries().unwrap_or_default();
    let mut names = Vec::new();
    for (k, val) in entries {
        if let Value::Str(s) = k {
            if s.starts_with("__") {
                continue;
            }
            if is_callable(&val) == want_functions {
                names.push(s.to_string());
            }
        }
    }
    (owner, names)
}

pub fn register(thread: &mut Thread) {
    let field_cls = expose_class(thread, REFLECT_FIELD_CLASS, Some("java.lang.Object"));
    field_cls.method("getName", |c| {
        let name = match c.arg(0) {
            Value::Object(o) => o
                .as_any()
                .downcast_ref::<ReflectField>()
                .map(|f| f.name.clone()),
            _ => None,
        };
        Ok(c.push(name.map_or(Value::Nil, |s| Value::str(&s))))
    });
    field_cls.method("toString", |c| {
        let s = match c.arg(0) {
            Value::Object(o) => o
                .as_any()
                .downcast_ref::<ReflectField>()
                .map(|f| format!("{}.{}", f.owner, f.name)),
            _ => None,
        };
        Ok(c.push(s.as_deref().map_or(Value::Nil, Value::str)))
    });

    let method_cls = expose_class(thread, REFLECT_METHOD_CLASS, Some("java.lang.Object"));
    method_cls.method("getName", |c| {
        let name = match c.arg(0) {
            Value::Object(o) => o
                .as_any()
                .downcast_ref::<ReflectMethod>()
                .map(|m| m.name.clone()),
            _ => None,
        };
        Ok(c.push(name.as_deref().map_or(Value::Nil, Value::str)))
    });
    method_cls.method("toString", |c| {
        let s = match c.arg(0) {
            Value::Object(o) => o
                .as_any()
                .downcast_ref::<ReflectMethod>()
                .map(|m| format!("{}.{}()", m.owner, m.name)),
            _ => None,
        };
        Ok(c.push(s.as_deref().map_or(Value::Nil, Value::str)))
    });

    let frame_cls = expose_class(thread, LUA_CALL_FRAME_CLASS, Some("java.lang.Object"));
    frame_cls.method("getFilename", |c| {
        let s = match c.arg(0) {
            Value::Object(o) => o
                .as_any()
                .downcast_ref::<LuaCallFrameObj>()
                .map(|f| f.filename.clone()),
            _ => None,
        };
        Ok(c.push(s.as_deref().map_or(Value::Nil, Value::str)))
    });
    frame_cls.method("getLine", |c| {
        let line = match c.arg(0) {
            Value::Object(o) => o
                .as_any()
                .downcast_ref::<LuaCallFrameObj>()
                .map(|f| f.line)
                .unwrap_or(0),
            _ => 0,
        };
        Ok(c.push(line as f64))
    });
    frame_cls.method("toString", |c| {
        let s = match c.arg(0) {
            Value::Object(o) => o
                .as_any()
                .downcast_ref::<LuaCallFrameObj>()
                .map(|f| f.description.clone()),
            _ => None,
        };
        Ok(c.push(s.as_deref().map_or(Value::Nil, Value::str)))
    });

    // ---- Spawning globals --------------------------------------------------

    global(thread, "createRandomDeadBody", |c| {
        let (sx, sy, sz) = match square_coords(&c.arg(0)) {
            Some(pos) => pos,
            None if matches!(c.arg(0), Value::Num(_)) => {
                (int_arg(c, 0), int_arg(c, 1), int_arg(c, 2))
            }
            None => return Ok(c.push(Value::Nil)),
        };
        let id = STATE.with(|s| {
            let mut st = s.borrow_mut();
            st.next_body_id = st.next_body_id.wrapping_add(1).max(1);
            st.next_body_id
        });
        let body = IsoDeadBody {
            base: MovingBase {
                offset_x: 0.0,
                offset_y: 0.0,
                x: sx as f32 + 0.5,
                y: sy as f32 + 0.5,
                z: sz as f32,
                dir: 0,
                mod_data: None,
            },
            female: (id & 1) == 0,
            was_zombie: true,
            animal: None,
            object_id: (id, 0),
            persistent_outfit_id: 0,
            desc: None,
            visual: CorpseVisual::Human(Box::new(HumanVisual::new(0))),
            container: None,
            worn_items: Vec::new(),
            attached_items: Vec::new(),
            death_time: 0.0,
            reanimate_time: -1.0,
            fall_on_front: false,
            killed_by_fall: false,
            was_skeleton: false,
            angle: 0.0,
            zombie_rot_stage_at_death: 0,
            animal_rot_stage_at_death: 0,
            rotten_texture: String::new(),
            skel_inv_icon: String::new(),
            crawling: false,
            fake_dead: false,
            ragdoll: None,
            burn_timer: 0.0,
            runtime_mod_data: None,
            runtime: None,
        };
        let body_ref = Rc::new(RefCell::new(body));
        with_cell_square_mut(sx, sy, sz, |sq| {
            sq.push_corpse(body_ref.clone());
        });
        Ok(c.push(dead_body_value(&body_ref)))
    });

    // `createZombie(x, y, z, descriptor, palette, dir)`.
    global(thread, "createZombie", |c| {
        let descriptor = match c.arg(3) {
            Value::Nil => None,
            _ => Some((desc_arg(c, 3)?, int_arg(c, 4).max(1))),
        };
        let order = Order {
            x: num_arg(c, 0) as f32,
            y: num_arg(c, 1) as f32,
            z: num_arg(c, 2) as f32,
            descriptor,
            dir: dir_from_value(&c.arg(5)),
            ..Default::default()
        };
        let made = lua_zombies::make(c.thread, order)?;
        Ok(c.push(made.map_or(Value::Nil, |z| character_value(&z))))
    });

    // `addZombiesInOutfit(x, y, z, total, outfit, femaleChance[, crawler,
    // fallOnFront, fakeDead, knockedDown, invulnerable, sitting, health])`.
    global(thread, "addZombiesInOutfit", |c| {
        let (x, y, z) = (num_arg(c, 0).floor() as f32, num_arg(c, 1).floor() as f32, num_arg(c, 2) as f32);
        let total = int_arg(c, 3).max(0) as usize;
        let outfit = str_arg(c, 4);
        let health = match c.arg(12) {
            Value::Num(n) => n as f32,
            _ => 1.0,
        };
        // The first one in the middle of the square, the others around it.
        let spread = || 0.1 + pz_core::random::next(800) as f32 / 1000.0;
        let place = |i| if i == 0 { (x + 0.5, y + 0.5, z) } else { (x + spread(), y + spread(), z) };
        let made = lua_zombies::several(c.thread, total, outfit.as_deref(), chance_arg(c, 5), Some(health), place)?;
        let [crawler, on_front, fake_dead, knocked_down, invulnerable, sitting] =
            [6, 7, 8, 9, 10, 11].map(|i| c.nargs() > i && bool_arg(c, i));
        let ctx = crate::bind_character_sim::current_sim_context();
        for zombie in &made {
            let mut zombie = zombie.borrow_mut();
            zombie.vars.knocked_down |= knocked_down || crawler;
            if crawler {
                zombie.vars.crawling = true;
                zombie.zombie.can_walk = false;
                zombie.vars.on_floor = true;
                zombie.zombie.crawler_type = 1;
            }
            zombie.environment.fall_on_front |= on_front;
            zombie.vars.no_damage |= invulnerable;
            zombie.vars.sit_against_wall |= sitting;
            if fake_dead {
                zombie.set_fake_dead(&*ctx, true);
            }
        }
        Ok(c.push(lua_zombies::list(&made)))
    });

    // `spawnHorde(x1, y1, x2, y2, z, count)`.
    global(thread, "spawnHorde", |c| {
        let [x1, y1, x2, y2, z] = [0, 1, 2, 3, 4].map(|i| num_arg(c, i) as f32);
        let count = int_arg(c, 5).max(0) as usize;
        let along = |a: f32, b: f32| a.min(b) + (a - b).abs() * (pz_core::random::next(10_000) as f32 / 10_000.0);
        lua_zombies::several(c.thread, count, None, None, None, |_| (along(x1, x2), along(y1, y2), z))?;
        Ok(0)
    });

    global(thread, "addVehicle", |c| {
        let Some(v) = new_vehicle(c.thread, &str_arg(c, 0).unwrap_or_default()) else { return Ok(c.push(Value::Nil)) };
        let (x, y, z) = (int_arg(c, 1), int_arg(c, 2), int_arg(c, 3));
        let at = if x != 0 && y != 0 {
            (x as f32, y as f32, z as f32)
        } else {
            let p = crate::bind_players::player_instance();
            let p = p.as_ref().map(|p| p.borrow());
            p.map_or((0.0, 0.0, 0.0), |p| (p.vars.x, p.vars.y, 0.0))
        };
        pz_vehicles::spawn::put(&v, at, None);
        if !enters_the_world(&v) {
            (c.thread.log)(&format!("{} cannot be at {}, {}, {}", v.script_name(), at.0, at.1, at.2));
        }
        Ok(c.push(vehicle_value(&v)))
    });

    global(thread, "addVehicleDebug", |c| {
        let Some(v) = new_vehicle(c.thread, &str_arg(c, 0).unwrap_or_default()) else { return Ok(c.push(Value::Nil)) };
        if let Value::Num(skin) = c.arg(2) {
            v.set_skin_index(skin as i32);
        }
        let dir = dir_from_value(&c.arg(1)).unwrap_or_else(|| IsoDirections::ALL[pz_core::random::next(8) as usize]);
        let Some((x, y, z)) = square_coords(&c.arg(3)) else {
            return Err(pz_kahlua::LuaError::runtime("addVehicleDebug: there is no such square"));
        };
        pz_vehicles::spawn::put(&v, (x as f32, y as f32, z as f32), Some(dir));
        enters_the_world(&v);
        for part in v.parts() {
            part.set_general_condition(None, 1.3, 10.0);
        }
        v.st_mut().rust = 0.0;
        Ok(c.push(vehicle_value(&v)))
    });

    // ---- Debugger breakpoints ----------------------------------------------

    global(thread, "hasDataBreakpoint", |c| {
        let has = match c.arg(0) {
            Value::Table(t) => {
                let k = breakpoint_key(&c.arg(1));
                STATE.with(|s| {
                    s.borrow()
                        .write_breakpoints
                        .get(&t.ptr_id())
                        .is_some_and(|set| set.contains(&k))
                })
            }
            _ => false,
        };
        Ok(c.push(has))
    });

    global(thread, "hasDataReadBreakpoint", |c| {
        let has = match c.arg(0) {
            Value::Table(t) => {
                let k = breakpoint_key(&c.arg(1));
                STATE.with(|s| {
                    s.borrow()
                        .read_breakpoints
                        .get(&t.ptr_id())
                        .is_some_and(|set| set.contains(&k))
                })
            }
            _ => false,
        };
        Ok(c.push(has))
    });

    global(thread, "toggleBreakOnChange", |c| {
        if let Value::Table(t) = c.arg(0) {
            let k = breakpoint_key(&c.arg(1));
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                let entry = st.write_breakpoints.entry(t.ptr_id()).or_default();
                if !entry.remove(&k) {
                    entry.insert(k);
                }
            });
        }
        Ok(0)
    });

    global(thread, "toggleBreakOnRead", |c| {
        if let Value::Table(t) = c.arg(0) {
            let k = breakpoint_key(&c.arg(1));
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                let entry = st.read_breakpoints.entry(t.ptr_id()).or_default();
                if !entry.remove(&k) {
                    entry.insert(k);
                }
            });
        }
        Ok(0)
    });

    // ---- Class reflection globals ------------------------------------------

    global(thread, "getNumClassFields", |c| {
        let (_, fields) = collect_members(c.thread, &c.arg(0), false);
        Ok(c.push(fields.len() as f64))
    });

    global(thread, "getClassField", |c| {
        let idx = int_arg(c, 1);
        if idx < 0 {
            return Ok(c.push(Value::Nil));
        }
        let (owner, fields) = collect_members(c.thread, &c.arg(0), false);
        match fields.into_iter().nth(idx as usize) {
            Some(name) => Ok(c.push(Value::Object(Rc::new(ReflectField { name, owner })))),
            None => Ok(c.push(Value::Nil)),
        }
    });

    global(thread, "getClassFieldVal", |c| {
        let obj = c.arg(0);
        let field_name = match c.arg(1) {
            Value::Object(o) => o
                .as_any()
                .downcast_ref::<ReflectField>()
                .map(|f| f.name.clone()),
            Value::Str(s) => Some(s.to_string()),
            _ => None,
        };
        let Some(name) = field_name else {
            return Ok(c.push(Value::Nil));
        };
        let val = c.thread.table_get(&obj, &Value::str(&name))?;
        Ok(c.push(val))
    });

    global(thread, "getNumClassFunctions", |c| {
        let (_, funcs) = collect_members(c.thread, &c.arg(0), true);
        Ok(c.push(funcs.len() as f64))
    });

    global(thread, "getClassFunction", |c| {
        let idx = int_arg(c, 1);
        if idx < 0 {
            return Ok(c.push(Value::Nil));
        }
        let (owner, funcs) = collect_members(c.thread, &c.arg(0), true);
        match funcs.into_iter().nth(idx as usize) {
            Some(name) => Ok(c.push(Value::Object(Rc::new(ReflectMethod { name, owner })))),
            None => Ok(c.push(Value::Nil)),
        }
    });

    global(thread, "getMethodParameterCount", |c| {
        let count = match c.arg(0) {
            Value::Closure(cl) => cl.prototype.num_params as f64,
            _ => 0.0,
        };
        Ok(c.push(count))
    });

    global(thread, "getMethodParameter", |c| {
        let idx = int_arg(c, 1);
        if idx < 0 {
            return Ok(c.push(Value::Nil));
        }
        let param = match c.arg(0) {
            Value::Closure(cl) => cl
                .prototype
                .locvars
                .get(idx as usize)
                .map(|s| Value::str(s))
                .unwrap_or(Value::Nil),
            _ => Value::Nil,
        };
        Ok(c.push(param))
    });

    // ---- Coroutine stack inspection globals --------------------------------

    global(thread, "getCoroutineTop", |c| {
        let top = match c.arg(0) {
            Value::Coroutine(co) => co
                .borrow()
                .stack_trace
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count() as f64,
            _ => 0.0,
        };
        Ok(c.push(top))
    });

    global(thread, "getCoroutineObjStack", |c| {
        let idx = int_arg(c, 1);
        if idx < 0 {
            return Ok(c.push(Value::Nil));
        }
        let val = match c.arg(0) {
            Value::Coroutine(co) => co
                .borrow()
                .stack_trace
                .lines()
                .filter(|l| !l.trim().is_empty())
                .nth(idx as usize)
                .map(Value::str)
                .unwrap_or(Value::Nil),
            _ => Value::Nil,
        };
        Ok(c.push(val))
    });

    global(thread, "getCoroutineCallframeStack", |c| {
        let idx = int_arg(c, 1);
        if idx < 0 {
            return Ok(c.push(Value::Nil));
        }
        let frame = match c.arg(0) {
            Value::Coroutine(co) => co
                .borrow()
                .stack_trace
                .lines()
                .filter(|l| !l.trim().is_empty())
                .nth(idx as usize)
                .map(|line| {
                    Value::Object(Rc::new(LuaCallFrameObj {
                        filename: String::new(),
                        line: 0,
                        description: line.to_string(),
                    }))
                })
                .unwrap_or(Value::Nil),
            _ => Value::Nil,
        };
        Ok(c.push(frame))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pz_kahlua::stdlib;

    #[test]
    fn spawn_and_debugger_globals_lua() {
        reset_session_handles();
        pz_vehicles::manager::reset();

        let mut t = Thread::new(TableRef::new());
        stdlib::install(&mut t, None).unwrap();
        crate::bind_java_util::register(&mut t);
        crate::bind_dead_body::register(&mut t);
        crate::bind_characters::register_shared(&mut t);
        crate::bind_character_sim::register_shared(&mut t);
        crate::bind_vehicles::register(&mut t);
        crate::carrying::register(&mut t);
        register(&mut t);

        let src = r#"
            local function assert(v, msg)
                if not v then error(msg or "assertion failed") end
            end

            -- Dead body spawning (coordinate overload without a live cell)
            local body = createRandomDeadBody(10, 20, 0)
            assert(body ~= nil)
            assert(body:isZombie() == true)
            assert(body:getX() == 10.5 and body:getY() == 20.5 and body:getZ() == 0)

            -- What Lua keeps in a corpse stays in it
            assert(body:hasModData() == false)
            body:getModData()["lastPlayerGrabbed"] = 0
            assert(body:getModData()["lastPlayerGrabbed"] == 0 and body:hasModData())
            assert(body:getWeight() == 20 and body:isExistInTheWorld() == false)

            -- Zombie spawning
            local z = createZombie(12.25, 34.5, 0, nil, 1, nil)
            assert(z ~= nil)
            assert(z:getX() == 12.25 and z:getY() == 34.5)

            local list = addZombiesInOutfit(15, 25, 0, 3, "Generic", 50)
            assert(list:size() == 3)
            assert(list:get(0):getX() == 15.5)

            spawnHorde(10, 10, 14, 14, 0, 2)

            -- A car of no known script is not made
            assert(addVehicle("Base.NoSuchCar", 50, 60, 0) == nil)
            assert(addVehicleDebug("Base.NoSuchCar", nil, 2, nil) == nil)

            -- Data breakpoints
            local tbl = { hp = 100, name = "test", greet = function(a, b) return a end }
            assert(hasDataBreakpoint(tbl, "hp") == false)
            toggleBreakOnChange(tbl, "hp")
            assert(hasDataBreakpoint(tbl, "hp") == true)
            toggleBreakOnChange(tbl, "hp")
            assert(hasDataBreakpoint(tbl, "hp") == false)

            assert(hasDataReadBreakpoint(tbl, "name") == false)
            toggleBreakOnRead(tbl, "name")
            assert(hasDataReadBreakpoint(tbl, "name") == true)

            -- Reflection
            assert(getNumClassFields(tbl) == 2)
            local f0 = getClassField(tbl, 0)
            assert(f0 ~= nil)
            assert(getClassFieldVal(tbl, f0) ~= nil)
            assert(getNumClassFunctions(tbl) == 1)
            local m0 = getClassFunction(tbl, 0)
            assert(m0:getName() == "greet")
            assert(getMethodParameterCount(tbl.greet) == 2)

            -- Coroutine helpers
            local co = coroutine.create(function() coroutine.yield(1) end)
            assert(getCoroutineTop(co) == 0)
            assert(getCoroutineObjStack(co, 0) == nil)
            assert(getCoroutineCallframeStack(co, 0) == nil)
        "#;
        let f = stdlib::load_string(src, Some("spawn_debugger"), t.globals().clone()).unwrap();
        t.pcall(&f, &[]).unwrap();

        let (zombies, _) = lua_zombies::take();
        assert_eq!(zombies.len(), 6); // 1 createZombie + 3 addZombiesInOutfit + 2 spawnHorde
    }
}
