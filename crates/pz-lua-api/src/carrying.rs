//! Bodies in someone's hands: `pickUpCorpse`, `pickUpCorpseItem` and the
//! ways to throw one, and corpses inside items (`IsoDeadBody.getItem()`).
//!
//! While it is carried a corpse is a zombie that does nothing
//! ([`crate::lua_zombies::risen`]); the corpse itself waits in it and goes
//! back to the ground as it was. The animations of the game say when each
//! thing happens; the engine moves the body along with the player.

use std::cell::RefCell;
use std::rc::Rc;

use pz_inventory::io::{Reader, Writer};
use pz_inventory::shared::{ContainerRef, ItemRef};
use pz_kahlua::{LuaError, LuaResult, NativeCall, Thread, Value};
use pz_world::save::visual::{DeadBodyRef, IsoDeadBody};
use pz_world::save::WORLD_VERSION;
use pz_world::square::IsoDirections;

use crate::bind_character_sim::{chr_of, LuaGameCharacterRef, ISO_GAME_CHARACTER_CLASS, ISO_PLAYER_CLASS};
use crate::bind_dead_body::{dead_body_of, dead_body_value, ISO_DEAD_BODY};
use crate::bind_world_object::borrowed;
use crate::expose::{expose_class, str_arg};
use crate::item_tooltip::chr::call_or;

/// The variables the animations of throwing a body wait for.
pub const OUT_WINDOW: &str = "GrappleThrowOutWindow";
pub const OVER_FENCE: &str = "GrappleThrowOverFence";
const INTO_CONTAINER: &str = "GrappleThrowIntoContainer";

/// `sharedGrappleType` of a body taken out of a container.
const FROM_ITEM: &str = "PickUpCorpseItem";

/// The room a body takes in a container.
pub const WEIGHT: f64 = 20.0;

thread_local! {
    /// The squares where a corpse was taken from or left, for the flies.
    static CHANGED: RefCell<Vec<(i32, i32, i32)>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn reset_session_handles() {
    CHANGED.with(|c| c.borrow_mut().clear());
    let fallen = FALLEN.with(|f| std::mem::take(&mut *f.borrow_mut()));
    drop(fallen);
}

/// The squares whose corpses changed since the last time.
pub fn take_changed() -> Vec<(i32, i32, i32)> {
    CHANGED.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

fn square_of(body: &DeadBodyRef) -> LuaResult<(i32, i32, i32)> {
    let b = body.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?;
    Ok((b.base.x.floor() as i32, b.base.y.floor() as i32, b.base.z.floor() as i32))
}

/// Takes the corpse off its square; whether it was on it.
pub(crate) fn take_up(body: &DeadBodyRef) -> LuaResult<bool> {
    let (x, y, z) = square_of(body)?;
    let taken = crate::bind_world::with_world_state_cell(|w| {
        let Ok(mut w) = w.try_borrow_mut() else { return false };
        let w = &mut *w;
        let (Some(cell), Some(meta)) = (w.cell.as_mut(), w.meta_grid.as_ref()) else { return false };
        let Some(square) = cell.get_grid_square(x, y, z) else { return false };
        {
            let mut square = square.borrow_mut();
            let Some(i) = square.static_moving.iter().position(|b| Rc::ptr_eq(b, body)) else { return false };
            square.static_moving.remove(i);
        }
        if let Err(e) = pz_world::dead_body::corpse_count::corpse_removed(cell, meta, x, y, z) {
            eprintln!("CorpseCount.corpseRemoved: {e:?}");
        }
        true
    });
    if taken {
        CHANGED.with(|c| c.borrow_mut().push((x, y, z)));
    }
    Ok(taken)
}

/// `square:addCorpse(body, ...)`: the corpse moves there.
pub(crate) fn lay_on((x, y, z): (i32, i32, i32), body: &DeadBodyRef) -> LuaResult<bool> {
    {
        let mut b = body.try_borrow_mut().map_err(|_| borrowed("IsoDeadBody"))?;
        let inside = |v: f32, at: i32| if v.floor() as i32 == at { v } else { at as f32 + 0.5 };
        (b.base.x, b.base.y, b.base.z) = (inside(b.base.x, x), inside(b.base.y, y), z as f32);
    }
    let done = crate::lua_zombies::put_down((x, y, z), body);
    if done {
        CHANGED.with(|c| c.borrow_mut().push((x, y, z)));
    }
    Ok(done)
}

/// `IsoDeadBody.getItem()`: an item that has the corpse inside, the same
/// one for as long as somebody has it.
pub fn item_with(body: &DeadBodyRef) -> LuaResult<Option<ItemRef>> {
    if let Some(item) = crate::butchering::made_of(body) {
        return Ok(Some(item));
    }
    let mut w = Writer::new();
    w.i32(WORLD_VERSION);
    let kind = {
        let b = body.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?;
        let class = crate::world_mannequins::moveable::with_save_tables(|t| t.class_id("DeadBody"))
            .ok_or_else(|| LuaError::runtime("the tables to save a corpse are not loaded"))?;
        crate::bind_items::with_factory_env(|items, _| b.save(&mut w, class, items))
            .map_err(|e| LuaError::runtime(format!("IsoDeadBody.getItem: {e}")))?;
        match &b.animal {
            Some(_) => "Base.CorpseAnimal",
            None if b.female => "Base.CorpseFemale",
            None => "Base.CorpseMale",
        }
    };
    let Some(item) = crate::bind_items::try_create_item(kind, 1.0)? else { return Ok(None) };
    crate::butchering::dress_item(&*body.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?, &item)?;
    item.borrow_mut().byte_data = Some(w.buf);
    crate::butchering::belong(body, &item);
    Ok(Some(item))
}

/// `item.loadCorpseFromByteData(null)`: the corpse an item has inside.
pub fn body_in(item: &pz_inventory::InventoryItem) -> Option<IsoDeadBody> {
    let bytes = item.byte_data.as_ref()?;
    let mut r = Reader::new(bytes);
    let read = crate::world_mannequins::moveable::with_save_tables(|t| {
        crate::bind_items::with_factory_env(|items, _| {
            let version = r.i32()?;
            // The serialise and class bytes.
            (r.bool()?, r.i8()?);
            IsoDeadBody::load(&mut r, version, t, (64.0, 192.0), items)
        })
    })?;
    read.map_err(|e| eprintln!("The corpse in {} could not be read: {e}", item.get_full_type())).ok()
}

/// `square.tryAddCorpseToWorld(item, x, y)`: the corpse an item has inside
/// lies on the square. `None` when it has none.
pub(crate) fn lay_from(item: &ItemRef, at: (i32, i32, i32), dx: f32, dy: f32) -> LuaResult<Option<DeadBodyRef>> {
    use pz_inventory::floor_drop::FloorWorld;
    let Some(mut body) = body_in(&*item.try_borrow().map_err(|_| borrowed("InventoryItem"))?) else { return Ok(None) };
    let height = crate::bind_character_sim::FloorAccess::capture().and_then(|f| f.apparent_z(at, dx, dy));
    let z = height.unwrap_or(at.2 as f32);
    (body.base.x, body.base.y, body.base.z) = (at.0 as f32 + dx, at.1 as f32 + dy, z);
    let body = Rc::new(RefCell::new(body));
    if !crate::lua_zombies::put_down(at, &body) {
        return Ok(None);
    }
    CHANGED.with(|c| c.borrow_mut().push(at));
    Ok(Some(body))
}

/// Whether what `item` is on the floor is not an item: a corpse, a
/// generator or an animal.
pub fn stands_by_itself(item: &pz_inventory::InventoryItem) -> bool {
    item.is_human_corpse() || item.is_animal_corpse() || is_generator(item)
        || item.template.class == pz_inventory::template::ItemClass::Animal
}

pub(crate) fn is_generator(item: &pz_inventory::InventoryItem) -> bool {
    item.get_full_type().contains(".Generator")
        || item.has_tag("base:generator") && item.template.world_object_sprite.is_some()
}

struct Fallen {
    item: ItemRef,
    at: (i32, i32, i32),
    x: f32,
    y: f32,
}

thread_local! {
    /// What was let go of while the world was busy and is not an item on the
    /// floor ([`stands_by_itself`]).
    static FALLEN: RefCell<Vec<Fallen>> = const { RefCell::new(Vec::new()) };
}

/// `item` falls on the square as what it is, as soon as the world is free.
pub fn let_fall(item: &ItemRef, at: (i32, i32, i32), x: f32, y: f32) {
    FALLEN.with(|f| f.borrow_mut().push(Fallen { item: item.clone(), at, x, y }));
}

/// The maggots of a corpse that rots.
pub fn maggots(thread: &mut Thread, place: pz_world::dead_body::update::Maggots, poisonous: bool) -> LuaResult<()> {
    use pz_world::dead_body::update::Maggots;
    let Some(item) = crate::bind_items::try_create_item("Base.Maggots", 1.0)? else { return Ok(()) };
    crate::bind_items::initialise_item(thread, &item);
    if let (true, pz_inventory::item::ItemKind::Food(food)) = (poisonous, &mut item.borrow_mut().kind) {
        food.poison_power = 5;
    }
    match place {
        Maggots::In(body) => {
            let container = body.try_borrow_mut().ok().and_then(|mut b| b.runtime_container());
            if let Some(container) = container {
                crate::bind_item_container::add_item(thread, &container, Some(item))?;
            }
        }
        // `Rand.Next(10) / 10` in whole numbers: always its corner.
        Maggots::Around(at) => let_fall(&item, at, 0.0, 0.0),
    }
    Ok(())
}

/// Puts what fell since the last time in the world.
pub fn stand_what_fell(t: &mut Thread) -> LuaResult<()> {
    for f in FALLEN.with(|f| std::mem::take(&mut *f.borrow_mut())) {
        let square = crate::bind_world::square_value(f.at.0, f.at.1, f.at.2);
        let args = [
            crate::bind_items::item_value(&f.item),
            Value::Num(f64::from(f.x)),
            Value::Num(f64::from(f.y)),
            Value::Num(0.0),
        ];
        crate::item_tooltip::chr::call_or(t, &square, "AddWorldInventoryItem", &args, Value::Nil)?;
    }
    Ok(())
}

/// `pickUpCorpse(body, type)`: the corpse is in the hands of `chr` from now
/// on, and what follows is the animations'.
fn pick_up(chr: &LuaGameCharacterRef, body: &DeadBodyRef, how: &str) -> LuaResult<()> {
    if chr.borrow().is_grappling() || body.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?.animal.is_some() {
        return Ok(());
    }
    let mut z = crate::lua_zombies::risen(body)?;
    z.zombie.carried.body = Some(body.clone());
    z.zombie.set_reanimated_for_grapple_only(true);
    (z.zombie.reanimated_player, z.zombie.fake_dead, z.zombie.inactive) = (false, false, false);
    z.vars.crawling = false;
    z.path.collidable = false;
    chr.try_borrow_mut().map_err(|_| borrowed("IsoGameCharacter"))?.grab(&mut z, how);
    crate::lua_zombies::enter(z);
    take_up(body)?;
    Ok(())
}

/// Throws the body `chr` carries, with its back to where it goes.
pub(crate) fn throw(chr: &LuaGameCharacterRef, how: &str, dir: Option<IsoDirections>) {
    let mut chr = chr.borrow_mut();
    if !chr.is_dragging_corpse() {
        return;
    }
    if let Some((x, y)) = dir.map(IsoDirections::delta) {
        chr.set_forward_direction(-x as f32, -y as f32);
    }
    chr.throw_grappled(how);
}

/// `throwGrappledIntoInventory(container)`.
fn throw_into(t: &mut Thread, chr: &LuaGameCharacterRef, container: &Value) -> LuaResult<()> {
    let Some(inside) = crate::bind_item_container::container_of_value(container) else { return Ok(()) };
    let parent = call_or(t, container, "getParent", &[], Value::Nil)?;
    let mut place = [None; 2];
    if !parent.is_nil() {
        for (v, name) in place.iter_mut().zip(["getX", "getY"]) {
            *v = call_or(t, &parent, name, &[], Value::Nil)?.as_num();
        }
    }
    let half = if pz_vehicles::lua::vehicle_from_value(&parent).is_some() { 0.0 } else { 0.5 };
    let mut chr = chr.try_borrow_mut().map_err(|_| borrowed("IsoGameCharacter"))?;
    if !chr.is_dragging_corpse() {
        return Ok(());
    }
    if let [Some(x), Some(y)] = place {
        let away = (chr.vars.x - x as f32 - half, chr.vars.y - y as f32 - half);
        if away.0.hypot(away.1) > 0.01 {
            chr.set_forward_direction(away.0, away.1);
        }
    }
    chr.throw_grappled_into(inside);
    chr.throw_grappled(INTO_CONTAINER);
    Ok(())
}

/// A body thrown into `container` gets there: its item, if there was room.
pub fn deposit(t: &mut Thread, container: &ContainerRef, body: &DeadBodyRef) -> LuaResult<bool> {
    let into = crate::bind_item_container::container_value(container);
    let chr = crate::bind_players::player_instance().map(|p| crate::bind_character_sim::character_value(&p)).unwrap_or_default();
    let room = call_or(t, &into, "hasRoomFor", &[chr, Value::Num(WEIGHT)], Value::Bool(true))?.truthy();
    if !room {
        return Ok(false);
    }
    let Some(item) = item_with(body)? else { return Ok(false) };
    call_or(t, &into, "AddItem", &[crate::bind_items::item_value(&item)], Value::Nil)?;
    crate::bind_character_sim::fire_event(t, "OnContainerUpdate", &[]);
    Ok(true)
}

fn body_arg(c: &NativeCall<'_>, i: usize) -> LuaResult<DeadBodyRef> {
    dead_body_of(&c.arg(i)).ok_or_else(|| LuaError::runtime("expected an IsoDeadBody"))
}

fn direction(v: &Value) -> Option<IsoDirections> {
    match v {
        Value::Object(o) => IsoDirections::from_name(&o.to_lua_string()),
        _ => None,
    }
}

pub(crate) fn register(thread: &mut Thread) {
    let b = &expose_class(thread, ISO_GAME_CHARACTER_CLASS, None);
    b.method("getGrapplingTarget", |c| {
        let id = chr_of(c)?.borrow().grappling_target_id();
        let v = id.and_then(crate::zombies_at_hand::by_id).unwrap_or_default();
        Ok(c.push(v))
    });
    b.method("pickUpCorpse", |c| {
        let (chr, body) = (chr_of(c)?, body_arg(c, 1)?);
        let how = str_arg(c, 2).unwrap_or_else(|| "BwdDrag".into());
        pick_up(&chr, &body, &how)?;
        crate::bind_character_sim::fire_event(c.thread, "OnContainerUpdate", &[]);
        Ok(0)
    });
    // The item has left its container already.
    b.method("pickUpCorpseItem", |c| {
        let chr = chr_of(c)?;
        let item = crate::bind_world_object::item_argument(&c.arg(1))?;
        let Some(mut body) = body_in(&item.borrow()) else { return Ok(0) };
        {
            let o = chr.borrow();
            (body.base.x, body.base.y, body.base.z) = (o.vars.x, o.vars.y, o.vars.z);
            body.angle = o.anim_angle_radians();
        }
        pick_up(&chr, &Rc::new(RefCell::new(body)), FROM_ITEM)?;
        Ok(0)
    });
    b.method("throwGrappledTargetOutWindow", |c| {
        throw(&chr_of(c)?, OUT_WINDOW, None);
        Ok(0)
    });
    b.method("throwGrappledOverFence", |c| {
        throw(&chr_of(c)?, OVER_FENCE, direction(&c.arg(2)));
        Ok(0)
    });
    b.method("throwGrappledIntoInventory", |c| {
        let (chr, container) = (chr_of(c)?, c.arg(1));
        throw_into(c.thread, &chr, &container)?;
        Ok(0)
    });
    for class in [ISO_GAME_CHARACTER_CLASS, ISO_PLAYER_CLASS] {
        let b = &expose_class(thread, class, None);
        b.method("canThrowCorpseOver", |c| {
            let Some(dir) = direction(&c.arg(1)) else { return Ok(c.push(false)) };
            let chr = chr_of(c)?;
            let v = chr.borrow().is_dragging_corpse();
            let v = v && crate::bind_character_sim::deeds::between(&chr, dir)?.is_some();
            Ok(c.push(v))
        });
    }
    let b = &expose_class(thread, ISO_DEAD_BODY, None);
    b.method("getItem", |c| {
        let item = item_with(&body_arg(c, 0)?)?;
        Ok(c.push(item.map(|i| crate::bind_items::item_value(&i)).unwrap_or_default()))
    });
    b.method("getModData", |c| {
        let body = body_arg(c, 0)?;
        let mut body = body.try_borrow_mut().map_err(|_| borrowed("IsoDeadBody"))?;
        let table = body.install_runtime_mod_data().map_err(|e| LuaError::runtime(e.to_string()))?;
        Ok(c.push(Value::Table(table)))
    });
    b.method("transmitModData", |_| Ok(0));
    b.method("hasModData", |c| {
        let body = body_arg(c, 0)?;
        let body = body.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?;
        let v = body.runtime_mod_data.as_ref().is_some_and(|t| !t.0.is_empty()) || body.base.mod_data.is_some();
        Ok(c.push(v))
    });
    b.method("getWeight", |c| {
        let body = body_arg(c, 0)?;
        let body = body.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?;
        Ok(c.push(body.animal.as_ref().map_or(WEIGHT, |a| f64::from(a.weight))))
    });
    b.method("isExistInTheWorld", |c| {
        let body = body_arg(c, 0)?;
        let (x, y, z) = square_of(&body)?;
        let v = crate::bind_world::with_cell_square(x, y, z, |s| s.static_moving.iter().any(|b| Rc::ptr_eq(b, &body)));
        Ok(c.push(v.unwrap_or(false)))
    });
    for name in ["removeFromWorld", "removeFromSquare"] {
        b.method(name, |c| {
            let body = body_arg(c, 0)?;
            if take_up(&body)? {
                crate::bind_character_sim::fire_event(c.thread, "OnContainerUpdate", &[]);
            }
            Ok(0)
        });
    }
}

/// `square:removeCorpse(body, remote)` and `square:addCorpse(body, remote)`.
pub(crate) fn square_method(c: &mut NativeCall<'_>, pos: (i32, i32, i32), add: bool) -> LuaResult<bool> {
    let Some(body) = dead_body_of(&c.arg(1)) else { return Ok(false) };
    let done = if add {
        take_up(&body)?;
        lay_on(pos, &body)?
    } else {
        take_up(&body)?
    };
    if done {
        crate::bind_character_sim::fire_event(c.thread, "OnContainerUpdate", &[dead_body_value(&body)]);
    }
    Ok(done)
}
