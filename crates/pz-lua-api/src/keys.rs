//! Whose keys are where: those of a car, in its ignition, its glove box, a
//! drawer close by, somebody who is dead or the ground; and those of the
//! houses, on the dead who lived there.

use pz_inventory::shared::{containing_item, inventory_of, ContainerRef, ItemRef};
use pz_kahlua::{LuaResult, NativeCall, Thread, Value};
use pz_vehicles::manager;
use pz_vehicles::vehicle::{BaseVehicle, VehicleRef};
use pz_world::defs::BuildingDef;
use std::cell::RefCell;
use std::collections::VecDeque;

use crate::bind_character_sim::{chr_from_value, LuaGameCharacterRef};
use crate::bind_item_container::{add_item, part_container, remove};
use crate::bind_item_picker::count_tag;
use crate::bind_items::as_loot::{chance, tag};
use crate::bind_world::{building_at, look_at_world, square_value};
use crate::expose::expose_class;
use crate::item_tooltip::chr::call_or;

type At = (i32, i32, i32);

const KEY_RING: &str = "Base.KeyRing";
const HOUSE_KEY: &str = "Base.Key1";
const CAR_KEY: &str = "Base.CarKey";

/// Where people leave the keys of the car.
const DRAWERS: [&str; 13] = [
    "counter", "officedrawers", "shelves", "desk", "filingcabinet", "locker", "metal_shelves", "tent", "shelter",
    "sidetable", "plankstash", "wardrobe", "dresser",
];
/// How far from the car they are.
const AROUND: i32 = 10;

thread_local! {
    /// The dead who have just come and may have the key of a house.
    static NEWCOMERS: RefCell<VecDeque<i32>> = const { RefCell::new(VecDeque::new()) };
}

/// The dead with these ids may have the key of a house: seen to when there
/// is time ([`next_newcomer`]).
pub fn newcomers(ids: &[i32]) {
    NEWCOMERS.with(|n| n.borrow_mut().extend(ids));
}

/// Whether somebody is still to be looked over.
pub fn any_newcomer() -> bool {
    NEWCOMERS.with(|n| !n.borrow().is_empty())
}

/// Another world.
pub fn reset() {
    NEWCOMERS.with(|n| n.borrow_mut().clear());
}

/// Gives the next of them the key of a house, if it is to have one. `false`
/// when there is nobody left. Needs the zombies at hand.
pub fn next_newcomer(t: &mut Thread) -> LuaResult<bool> {
    let Some(id) = NEWCOMERS.with(|n| n.borrow_mut().pop_front()) else { return Ok(false) };
    if let Some(z) = crate::zombies_at_hand::by_id(id).as_ref().and_then(chr_from_value) {
        house_key_for(t, &z)?;
    }
    Ok(true)
}

// ---- the map --------------------------------------------------------------------------------

/// Changes a building of the map; `None` while somebody else looks at it.
pub(crate) fn change_building<R>(building: usize, f: impl FnOnce(&mut BuildingDef) -> R) -> Option<R> {
    crate::bind_world::with_world_state_cell(|w| {
        let mut w = w.try_borrow_mut().ok()?;
        w.meta_grid.as_mut()?.building_defs.get_mut(building).map(f)
    })
}

/// The name of the zone of kind `kind` at a place.
pub(crate) fn zone_name_at(x: i32, y: i32, kind: &str) -> Option<String> {
    look_at_world(|w| {
        let meta = w.meta_grid.as_ref()?;
        let zones = meta.get_zones_at(x, y, 0);
        let zone = zones.iter().map(|id| &meta.zone_defs[id.0 as usize]).find(|z| z.zone_type == kind)?;
        Some(zone.name.clone())
    })
}

/// `AmbientStreamManager.getNearestBuilding`.
pub(crate) fn nearest_building(x: f32, y: f32) -> Option<usize> {
    let cell = |v: f32| (v / 256.0).floor() as i32;
    look_at_world(|w| {
        let meta = w.meta_grid.as_ref()?;
        let mut nearest: Option<(f32, usize)> = None;
        for cy in cell(y) - 1..=cell(y) + 1 {
            for cx in cell(x) - 1..=cell(x) + 1 {
                let Some(there) = meta.get_cell_data(cx, cy).filter(|c| c.info.is_some()) else { continue };
                for id in &there.buildings {
                    let b = &meta.building_defs[id.0 as usize];
                    let side = |p: f32, from: i32, to: i32| (p - from as f32).abs().min((p - to as f32).abs());
                    let far = side(x, b.x, b.x2).hypot(side(y, b.y, b.y2));
                    if nearest.is_none_or(|(d, _)| far < d) {
                        nearest = Some((far, id.0 as usize));
                    }
                }
            }
        }
        nearest.map(|n| n.1)
    })
}

/// What a building is asked about.
struct Building {
    key: i32,
    explored: bool,
    rooms: Vec<String>,
}

fn building(id: usize) -> Option<Building> {
    look_at_world(|w| {
        let meta = w.meta_grid.as_ref()?;
        let def = meta.building_defs.get(id)?;
        let rooms = || def.rooms.iter().map(|r| &meta.room_defs[r.0 as usize]);
        Some(Building {
            key: def.key_id,
            explored: rooms().all(|r| r.explored),
            rooms: rooms().map(|r| r.name.to_string()).collect(),
        })
    })
}

/// `BuildingDef.getFreeSquareInRoom()`.
pub(crate) fn free_square_in(t: &mut Thread, building: usize) -> LuaResult<Option<At>> {
    let mut squares: Vec<At> = look_at_world(|w| {
        let (Some(meta), Some(cell)) = (w.meta_grid.as_ref(), w.cell.as_ref()) else { return Vec::new() };
        let Some(def) = meta.building_defs.get(building) else { return Vec::new() };
        let mut all = Vec::new();
        for room in def.rooms.iter().map(|r| &meta.room_defs[r.0 as usize]) {
            for r in &room.rects {
                for x in r.x..r.x + r.w {
                    all.extend((r.y..r.y + r.h).map(|y| (x, y, room.level)));
                }
            }
        }
        all.retain(|&(x, y, z)| cell.get_grid_square(x, y, z).is_some());
        all
    });
    // Any free one will do, so they are tried in any order.
    while !squares.is_empty() {
        let at = squares.swap_remove(pz_core::random::next(squares.len() as i32) as usize);
        if call_or(t, &square_value(at.0, at.1, at.2), "isFree", &[Value::Bool(false)], Value::Nil)?.truthy() {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

// ---- making them ---------------------------------------------------------------------------

fn make(t: &mut Thread, kind: &str) -> LuaResult<Option<ItemRef>> {
    let item = crate::bind_items::try_create_item(kind, 1.0)?;
    if let Some(item) = &item {
        crate::bind_items::initialise_item(t, item);
    }
    Ok(item)
}

/// `KeyLootNew`, from none to four, as the chance out of a hundred of each
/// place a car's key may be in.
fn odds() -> f64 {
    loot() * 25.0
}

fn loot() -> f64 {
    crate::bind_sandbox::current_double("KeyLootNew").unwrap_or(0.6)
}

fn likely(percent: f64) -> bool {
    f64::from(pz_core::random::next(100)) < percent
}

/// `keyNamerVehicle`.
pub(crate) fn name_after_car(item: &ItemRef, v: &BaseVehicle) {
    let of_a_ring = {
        let i = item.borrow();
        i.get_type() == "KeyRing" || i.has_tag("base:keyring")
    };
    if of_a_ring {
        return;
    }
    let Some(car) = v.script().map(|s| {
        let s = s.borrow();
        s.car_model_name().or_else(|| s.name()).map(str::to_string)
    }).flatten() else {
        return;
    };
    let kind = item.borrow().get_full_type();
    let what = crate::bind_items::script_display_name(&kind).unwrap_or_default();
    let name = format!(
        "{} - {}",
        crate::bind_text::translate(&what),
        crate::bind_text::translate(&format!("IGUI_VehicleName{car}"))
    );
    item.borrow_mut().set_name(&name);
}

/// The key opens this car, and says so: its name and its colour are the
/// car's.
fn cut_for(key: &ItemRef, v: &BaseVehicle) {
    crate::bind_items::set_key_id(key, v.key_id());
    name_after_car(key, v);
    let (hue, saturation, value) = {
        let st = v.st();
        (st.color_hue, st.color_saturation, st.color_value)
    };
    let [r, g, b] = crate::bind_misc_classes::hsb_to_rgb(hue, saturation * 0.5, value).map(|c| c as f32 / 255.0);
    let mut key = key.borrow_mut();
    (key.color_red, key.color_green, key.color_blue) = (r, g, b);
    key.custom_color = true;
}

/// `createVehicleKey()`.
pub(crate) fn car_key(t: &mut Thread, v: &BaseVehicle) -> LuaResult<Option<ItemRef>> {
    let key = make(t, CAR_KEY)?;
    if let Some(key) = &key {
        cut_for(key, v);
    }
    Ok(key)
}

/// `tryCreateBuildingKey`.
pub(crate) fn building_key(t: &mut Thread, id: usize) -> LuaResult<Option<ItemRef>> {
    let Some(b) = building(id).filter(|b| b.key != -1) else { return Ok(None) };
    let Some(key) = make(t, HOUSE_KEY)? else { return Ok(None) };
    crate::bind_items::set_key_id(&key, b.key);
    if let Some((x, y, z)) = free_square_in(t, id)? {
        crate::bind_key_namer::name_key_at(&mut key.borrow_mut(), x, y, z);
    }
    Ok(Some(key))
}

/// `tryCreateKeyRing`: some cars have one of their own.
fn key_ring(t: &mut Thread, v: &BaseVehicle) -> LuaResult<Option<ItemRef>> {
    let own = v.script().and_then(|s| {
        let s = s.borrow();
        let own = s.special_key_ring().filter(|r| !r.is_empty())?;
        let most = odds().max(f64::from(s.special_key_ring_chance()));
        likely(most).then(|| own[pz_core::random::next(own.len() as i32) as usize].clone())
    });
    let ring = make(t, own.as_deref().unwrap_or(KEY_RING))?;
    Ok(ring.filter(|r| inventory_of(&r.borrow()).is_some()))
}

fn into(t: &mut Thread, c: &ContainerRef, item: &ItemRef) -> LuaResult<()> {
    add_item(t, c, Some(item.clone())).map(|_| ())
}

/// `randomlyAddNearestBuildingKeyToContainer`.
fn key_of_the_nearest(t: &mut Thread, v: &BaseVehicle, c: &ContainerRef) -> LuaResult<()> {
    if !likely(odds()) {
        return Ok(());
    }
    if let Some(id) = nearest_building(v.x(), v.y()) {
        if let Some(key) = building_key(t, id)? {
            into(t, c, &key)?;
        }
    }
    Ok(())
}

/// The key on a ring, together with that of a house at times: `home`, when
/// it is known, else that of the nearest.
fn on_a_ring(t: &mut Thread, v: &BaseVehicle, key: &ItemRef, home: Option<Option<usize>>) -> LuaResult<Option<ItemRef>> {
    let Some(ring) = key_ring(t, v)? else { return Ok(None) };
    let Some(inside) = inventory_of(&ring.borrow()) else { return Ok(None) };
    into(t, &inside, key)?;
    match home {
        None => key_of_the_nearest(t, v, &inside)?,
        Some(Some(id)) if pz_core::random::next(10) != 0 => {
            if let Some(key) = building_key(t, id)? {
                into(t, &inside, &key)?;
            }
        }
        Some(_) => {}
    }
    Ok(Some(ring))
}

fn issued(v: &BaseVehicle) {
    v.st_mut().key_spawned = 1;
}

/// The key, loose or on its ring.
fn key_or_ring(t: &mut Thread, v: &BaseVehicle, home: Option<Option<usize>>) -> LuaResult<Option<ItemRef>> {
    let Some(key) = car_key(t, v)? else { return Ok(None) };
    issued(v);
    if likely(odds()) {
        if let Some(ring) = on_a_ring(t, v, &key, home)? {
            return Ok(Some(ring));
        }
    }
    Ok(Some(key))
}

// ---- where a car's key is ------------------------------------------------------------------

fn glove_box(v: &BaseVehicle) -> Option<ContainerRef> {
    v.part_by_id("GloveBox").as_ref().and_then(part_container)
}

/// `addKeyToGloveBox()`.
pub(crate) fn in_glove_box(t: &mut Thread, v: &BaseVehicle) -> LuaResult<()> {
    if v.st().key_spawned != 0 {
        return Ok(());
    }
    let Some(inside) = glove_box(v) else { return Ok(()) };
    let Some(key) = key_or_ring(t, v, None)? else { return Ok(()) };
    into(t, &inside, &key)?;
    if inventory_of(&key.borrow()).is_none() {
        key_of_the_nearest(t, v, &inside)?;
    }
    Ok(())
}

/// `addBuildingKeyToGloveBox(square)`.
fn house_key_in_glove_box(t: &mut Thread, v: &BaseVehicle, house: usize) -> LuaResult<()> {
    let Some(inside) = glove_box(v) else { return Ok(()) };
    let Some(key) = building_key(t, house)? else { return Ok(()) };
    if likely(odds()) {
        if let Some(ring) = key_ring(t, v)? {
            let on_it = inventory_of(&ring.borrow());
            if let Some(on_it) = on_it {
                into(t, &on_it, &key)?;
                return into(t, &inside, &ring);
            }
        }
    }
    into(t, &inside, &key)
}

/// `putKeyToContainer`: the car's key goes in there, on a ring with that of
/// the house at times.
pub(crate) fn in_container(t: &mut Thread, v: &BaseVehicle, c: &ContainerRef, at: Option<At>) -> LuaResult<()> {
    let home = at.and_then(|(x, y, z)| building_at(x, y, z)).filter(|&b| building(b).is_some_and(|b| b.key != -1));
    if let Some(key) = key_or_ring(t, v, Some(home))? {
        into(t, c, &key)?;
    }
    Ok(())
}

/// `putKeyToWorld`: on the ground.
pub(crate) fn on_the_ground(t: &mut Thread, v: &BaseVehicle, at: At) -> LuaResult<()> {
    if let Some(key) = key_or_ring(t, v, None)? {
        crate::world_actions::place(at, &key, 0.0, 0.0, 0.0)?;
    }
    Ok(())
}

/// Somebody's kit without a key of their own.
fn has_no_car(script: &str) -> bool {
    script.contains("Burnt") || script == "Trailer" || script == "TrailerAdvert"
}

fn short(v: &BaseVehicle) -> String {
    let name = v.script_name();
    name.rsplit('.').next().unwrap_or_default().to_string()
}

fn a_door_opens(v: &BaseVehicle) -> bool {
    v.parts().iter().any(|p| {
        let side = p.id().is_some_and(|id| id.contains("Left") || id.contains("Right"));
        side && p.st().door.is_some_and(|d| !d.locked || d.open)
    })
}

/// `addKeyToWorld(crashed)`.
pub(crate) fn somewhere(t: &mut Thread, v: &BaseVehicle, crashed: bool) -> LuaResult<()> {
    let untouched = {
        let st = v.st();
        !st.previously_entered && !st.previously_moved
    };
    if !untouched || v.is_hotwired() || v.is_burnt() || has_no_car(&short(v)) {
        return Ok(());
    }
    let crashed = crashed || v.is_in_traffic_jam();
    if !v.is_smashed() && a_door_opens(v) {
        if likely(odds()) {
            if let Some(key) = car_key(t, v)? {
                v.put_key_in_ignition(key, -1);
                issued(v);
            }
            return Ok(());
        }
        if likely(odds()) {
            return in_glove_box(t, v);
        }
    }
    let (x, y, z) = (v.x().floor() as i32, v.y().floor() as i32, v.z().floor() as i32);
    if crate::bind_world::is_there(x, y, z) {
        nearby(t, v, (x, y, z), crashed || v.is_smashed())?;
    }
    Ok(())
}

/// `addKeyToSquare`: three looks around, each from any of the corners, and
/// then the ground.
fn nearby(t: &mut Thread, v: &BaseVehicle, (x, y, z): At, crashed: bool) -> LuaResult<bool> {
    fn way(from: i32) -> Vec<i32> {
        if chance(50) {
            (from - AROUND..from + AROUND).collect()
        } else {
            (from - AROUND + 1..=from + AROUND).rev().collect()
        }
    }
    // What is around does not change from one look to the next, but a
    // zombie may have the key this time.
    let drawers = if crashed { Vec::new() } else { drawers_around((x, y, z)) };
    let near = |p: f32, of: i32| (p.floor() as i32 - of).abs() <= AROUND;
    let square = |z: &crate::bind_character_sim::LuaGameCharacter| {
        (z.vars.x.floor() as i32, z.vars.y.floor() as i32, z.vars.z.floor() as i32)
    };
    let dead: Vec<(At, Value)> =
        crate::zombies_at_hand::which(|o| near(o.vars.x, x) && near(o.vars.y, y) && o.vars.z.floor() as i32 == z)
            .into_iter()
            .filter_map(|v| Some((square(&chr_from_value(&v)?.borrow()), v)))
            .collect();
    for _ in 0..3 {
        if drawers.is_empty() && dead.is_empty() {
            break;
        }
        for x in way(x) {
            for y in way(y) {
                for c in drawers.iter().filter(|d| d.0 == (x, y, z)).map(|d| &d.1) {
                    if in_a_drawer(t, v, c, (x, y, z))? {
                        return Ok(true);
                    }
                }
                for who in dead.iter().filter(|d| d.0 == (x, y, z)).map(|d| &d.1) {
                    if on_somebody(t, v, who)? {
                        return Ok(true);
                    }
                }
            }
        }
    }
    let tried = std::mem::replace(&mut v.st_mut().attempted_key_drop, true);
    if !tried && likely(odds()) {
        for _ in 0..100 {
            let near = |c: i32| c - AROUND + pz_core::random::next(AROUND * 2);
            let at = (near(x), near(y), z);
            if crate::new_chunk::open_floor(t, at)? {
                on_the_ground(t, v, at)?;
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The pieces of furniture around a car that may have its key.
fn drawers_around((x, y, z): At) -> Vec<(At, ContainerRef)> {
    let mut found = Vec::new();
    look_at_world(|w| {
        let Some(cell) = w.cell.as_ref() else { return };
        for x in x - AROUND..=x + AROUND {
            for y in y - AROUND..=y + AROUND {
                let Some(square) = cell.get_grid_square(x, y, z) else { continue };
                let Ok(square) = square.try_borrow() else { continue };
                for object in &square.objects {
                    let Ok(object) = object.try_borrow() else { continue };
                    let Some(c) = object.runtime_containers.as_ref().and_then(|all| all.iter().next()) else { continue };
                    let Ok(inside) = c.try_borrow() else { continue };
                    // A container is filled as soon as it is there: nobody
                    // has looked in it while nobody has taken anything.
                    if DRAWERS.contains(&inside.kind.as_str()) && !(inside.explored && inside.has_been_looted) {
                        found.push(((x, y, z), c.clone()));
                    }
                }
            }
        }
    });
    found
}

/// `trySpawnVehicleKeyInObject`.
fn in_a_drawer(t: &mut Thread, v: &BaseVehicle, c: &ContainerRef, at: At) -> LuaResult<bool> {
    if count_tag(c, tag::CAR_KEY) > 0 || crate::bind_item_picker::is_shop(c) {
        return Ok(false);
    }
    in_container(t, v, c, v.square_coords())?;
    let home = v.square_coords().and_then(|(x, y, z)| building_at(x, y, z)).or_else(|| building_at(at.0, at.1, at.2));
    if likely(odds()) {
        if let Some(home) = home {
            house_key_in_glove_box(t, v, home)?;
        }
    }
    Ok(true)
}

/// `trySpawnVehicleKeyOnZombie`.
pub(crate) fn on_somebody(t: &mut Thread, v: &BaseVehicle, who: &Value) -> LuaResult<bool> {
    let Some(z) = chr_from_value(who) else { return Ok(false) };
    let (outfit, skeleton) = kit(&z);
    if skeleton || !carries_keys(outfit.as_deref(), true) || !drives(outfit.as_deref(), v) {
        return Ok(false);
    }
    let Some(key) = car_key(t, v)? else { return Ok(false) };
    issued(v);
    let own = v.script().is_some_and(|s| {
        let s = s.borrow();
        s.has_special_key_ring() && likely(odds().max(f64::from(s.special_key_ring_chance())))
    });
    let mut what = key.clone();
    if own || chance(50) {
        if let Some(ring) = on_a_ring(t, v, &key, None)? {
            what = ring;
        }
    }
    z.borrow_mut().zombie.items_to_spawn_at_death.push(what);
    Ok(true)
}

/// `trySpawnKey(crashed)`: a car that has just appeared.
pub fn of_a_new_car(t: &mut Thread, v: &VehicleRef, crashed: bool) -> LuaResult<()> {
    if v.script().is_none_or(|s| s.borrow().never_spawn_key()) || v.st().key_spawned == 1 {
        return Ok(());
    }
    if crate::bind_sandbox::current_bool("VehicleEasyUse").unwrap_or(false) {
        return in_glove_box(t, v);
    }
    let kind = pz_vehicles::vehicle_type::type_from_name(&v.vehicle_type());
    let likely = kind.map_or(70, |k| k.chance_to_spawn_key);
    if pz_core::random::next(100) <= likely {
        somewhere(t, v, crashed)?;
    }
    Ok(())
}

/// `spawnLootCarKey`: a car key among the things of a container is that of
/// one of the cars around, or it goes.
pub(crate) fn car_key_as_loot(t: &mut Thread, key: &ItemRef, c: &ContainerRef) -> LuaResult<()> {
    let mut outer = c.clone();
    while let Some(next) = containing_item(&outer).and_then(|b| pz_inventory::shared::container_of(&b)) {
        outer = next;
    }
    let car = (count_tag(&outer, tag::CAR_KEY) <= 2).then(any_car).flatten().filter(|v| {
        let name = short(v);
        !v.st().previously_moved && !name.contains("Smashed") && !has_no_car(&name)
    });
    let Some(v) = car else { return remove(t, c, key).map(|_| ()) };
    cut_for(key, &v);
    v.st_mut().previously_moved = true;
    issued(&v);
    let home = crate::bind_world::square_coords(&crate::bind_item_container::source_grid(&outer))
        .and_then(|(x, y, z)| building_at(x, y, z));
    if let Some(home) = home.filter(|_| likely(loot())) {
        house_key_in_glove_box(t, &v, home)?;
    }
    Ok(())
}

fn any_car() -> Option<VehicleRef> {
    let all = manager::cell_vehicles();
    (!all.is_empty()).then(|| all[pz_core::random::next(all.len() as i32) as usize].clone())
}

// ---- who carries keys ----------------------------------------------------------------------

/// How somebody is dressed, and whether they are but bones.
fn kit(z: &LuaGameCharacterRef) -> (Option<String>, bool) {
    let z = z.borrow();
    let outfit = z.zombie.outfit_name.clone().or_else(|| z.human_visual.as_ref().and_then(|v| v.outfit.clone()));
    (outfit, z.skeleton && z.human_visual.is_some())
}

/// `shouldZombieHaveKey`.
pub(crate) fn carries_keys(outfit: Option<&str>, bandits: bool) -> bool {
    let Some(o) = outfit else { return true };
    let never = ["Inmate", "Backpacker", "Stripper", "Naked"].iter().any(|n| o.contains(n))
        || ["Bathrobe", "Bedroom", "Hobbo", "HockeyPyscho", "HospitalPatient", "Swimmer"].contains(&o);
    !never && (bandits || !o.contains("Evacuee") && o != "Bandit")
}

/// `checkZombieKeyForVehicle`: whether somebody dressed like that would
/// drive this car.
fn drives(outfit: Option<&str>, v: &BaseVehicle) -> bool {
    let name = short(v);
    let Some(outfit) = outfit.filter(|_| !has_no_car(&name)) else { return false };
    let own = v.script().and_then(|s| s.borrow().zombie_type().map(<[String]>::to_vec));
    if own.as_ref().is_some_and(|own| own.iter().any(|o| o == outfit)) || outfit.contains("Survivalist") {
        return true;
    }
    own.is_none() && suits(outfit, &name, v.st().skin_index)
}

/// Who drives what, for the cars that do not say it themselves.
fn suits(outfit: &str, car: &str, skin: i32) -> bool {
    let is = |names: &[&str]| names.iter().any(|n| outfit.contains(n));
    let of = |names: &[&str]| names.iter().any(|n| car.contains(n));
    for own in ["Fire", "Police", "Spiffo"] {
        match (car.contains(own), outfit.contains(own)) {
            (true, true) => return true,
            (false, false) => {}
            _ => return false,
        }
    }
    let van = |paint: i32| car.contains("VanSpecial") && skin == paint;
    if of(&["Ranger"]) || of(&["Lights"]) && skin == 0 {
        return is(&["Ranger"]);
    }
    if of(&["Lights"]) && skin == 1 || van(0) || of(&["Fossoil"]) {
        return is(&["ConstructionWorker", "Fossoil", "Foreman", "Mechanic", "MetalWorker"]);
    }
    if is(&["Postal"]) {
        return of(&["Mail"]) || van(2);
    }
    if of(&["Mccoy"]) || van(1) {
        return is(&["Foreman", "Mccoy"]);
    }
    if of(&["Taxi"]) {
        return is(&["Generic"]);
    }
    if is(&["Cook", "Security", "Waiter"]) {
        return of(&["Normal", "Small"]);
    }
    if is(&["Farmer", "Fisherman", "Hunter"]) {
        return of(&["Pickup", "OffRoad", "SUV"]) || ["Trailer_Horsebox", "Trailer_Livestock"].contains(&car);
    }
    if is(&["Teacher"]) {
        return of(&["Normal", "Small", "StationWagon", "SUV"]);
    }
    if is(&["Young", "Student"]) && !(of(&["Small"]) && chance(50)) {
        return false;
    }
    const WELL_OFF: [&str; 6] = ["Classy", "Doctor", "Dress", "Generic", "Golfer", "OfficeWorker"];
    if of(&["Luxury", "Modern", "SUV"]) {
        return is(&WELL_OFF) || is(&["Foreman", "Priest", "Thug", "Trader", "FitnessInstructor"]);
    }
    if of(&["Sports"]) {
        return is(&WELL_OFF)
            || is(&["Trader", "Bandit", "Biker", "Redneck", "Veteran", "Thug", "Foreman"]);
    }
    if of(&["Small", "StationWagon"]) && is(&["Foreman", "Classy", "Doctor", "Golfer", "Trader", "Biker"])
        || of(&["Pickup", "Van"]) && is(&["Classy", "Doctor", "Golfer", "Trader"])
    {
        return false;
    }
    if is(&["ConstructionWorker", "Fossoil"]) {
        return of(&["Pickup", "Offroad"]);
    }
    if of(&["OffRoad"]) {
        return is(&["Classy", "Doctor", "Generic", "Golfer", "Foreman", "Trader", "Biker", "Redneck"]);
    }
    if is(&["Redneck", "Thug", "Veteran"]) {
        return of(&["Normal", "Pickup", "Offroad", "Small"]);
    }
    !is(&["Biker"]) || of(&["Normal", "Pickup", "Offroad"])
}

/// `checkZombieKeyForBuilding`: whether somebody dressed like that would
/// live or work there.
fn belongs(outfit: Option<&str>, rooms: &[String]) -> bool {
    let Some(o) = outfit else { return false };
    let is = |names: &[&str]| names.iter().any(|n| o.contains(n));
    let has = |room: &str| rooms.iter().any(|r| r == room);
    let home = has("bedroom") && has("livingroom") && has("kitchen");
    if o.contains("Survivalist") || o == "Security" {
        return true;
    }
    if o == "Young" || o == "Student" || is(&["Generic", "Dress"]) {
        return home;
    }
    if is(&["Army", "Ghillie"]) && (has("armyhanger") || has("armystorage"))
        || is(&["Police"]) && has("policestorage")
        || is(&["PrisonGuard"]) && has("prisoncells")
        || is(&["AmbulanceDriver", "Doctor", "Nurse", "Pharmacist"]) && has("hospitalroom")
    {
        return true;
    }
    if is(&["Fireman", "Police", "Ranger", "AmbulanceDriver", "Ghillie", "PrisonGuard", "Tourist"]) {
        return false;
    }
    if is(&["Army"]) {
        return has("bedroom");
    }
    // Anybody else may have worked anywhere but in a cell.
    !(has("prisoncells") || has("policestorage"))
}

/// `checkAndSpawnZombieForBuildingKey`.
fn house_key_for(t: &mut Thread, z: &LuaGameCharacterRef) -> LuaResult<bool> {
    let (outfit, skeleton) = kit(z);
    if skeleton || !carries_keys(outfit.as_deref(), false) {
        return Ok(false);
    }
    let (x, y, at) = {
        let z = z.borrow();
        let floor = |v: f32| v.floor() as i32;
        (z.vars.x, z.vars.y, (floor(z.vars.x), floor(z.vars.y), floor(z.vars.z)))
    };
    let inside = building_at(at.0, at.1, at.2).filter(|&b| building(b).is_some_and(|b| b.key != -1));
    let home = match inside {
        Some(id) => Some(id),
        None => match nearest_building(x, y) {
            Some(id) if building(id).is_some_and(|b| !b.explored) && free_square_in(t, id)?.is_some() => Some(id),
            _ => None,
        },
    };
    let Some(id) = home else { return Ok(false) };
    let Some(b) = building(id) else { return Ok(false) };
    if !belongs(outfit.as_deref(), &b.rooms) {
        return Ok(false);
    }
    if inside.is_some() {
        let room = crate::bind_world::square_room_info(at.0, at.1, at.2).map(|r| r.name).unwrap_or_default();
        let guard = outfit.as_deref().is_some_and(|o| o.contains("Police") || o == "PrisonGuard");
        if room == "cells" || room == "prisoncells" && !guard {
            return Ok(false);
        }
    }
    house_key_on(t, z, id)
}

/// `spawnBuildingKeyOnZombie`: loose, or on a ring that may have that of a
/// car too.
pub(crate) fn house_key_on(t: &mut Thread, z: &LuaGameCharacterRef, id: usize) -> LuaResult<bool> {
    let often = (loot() * 50.0).min(90.0);
    let ring = if likely(often) { make(t, KEY_RING)? } else { None };
    let Some(b) = building(id) else { return Ok(false) };
    let Some(key) = make(t, HOUSE_KEY)? else { return Ok(false) };
    crate::bind_items::set_key_id(&key, b.key);
    if let Some((x, y, z)) = free_square_in(t, id)? {
        crate::bind_key_namer::name_key_at(&mut key.borrow_mut(), x, y, z);
    }
    let on_it = ring.as_ref().and_then(|r| inventory_of(&r.borrow()));
    let mut what = key.clone();
    if let (Some(ring), Some(on_it)) = (ring, on_it) {
        into(t, &on_it, &key)?;
        if likely(often) {
            let outfit = kit(z).0;
            let good = |v: &VehicleRef| {
                let st = v.st();
                !st.previously_moved && st.key_spawned == 0 && v.script().is_some_and(|s| !s.borrow().never_spawn_key())
            };
            let (x, y) = {
                let z = z.borrow();
                (z.vars.x, z.vars.y)
            };
            let near = manager::with_cell_vehicles(|all| {
                all.iter().find(|v| (v.x() - x).abs() < 4.0 && (v.y() - y).abs() < 4.0).cloned()
            });
            let car = near.filter(|v| good(v) && drives(outfit.as_deref(), v)).or_else(any_car);
            if let Some(v) = car.filter(|v| good(v) && drives(outfit.as_deref(), v)) {
                if let Some(key) = car_key(t, &v)? {
                    issued(&v);
                    v.st_mut().previously_moved = true;
                    into(t, &on_it, &key)?;
                }
            }
        }
        what = ring;
    }
    z.borrow_mut().zombie.items_to_spawn_at_death.push(what);
    Ok(true)
}

// ---- for the scripts -----------------------------------------------------------------------

fn vehicle(c: &NativeCall<'_>) -> LuaResult<VehicleRef> {
    pz_vehicles::lua::vehicle_from_value(&c.arg(0)).ok_or_else(|| pz_kahlua::LuaError::runtime("expected a vehicle"))
}

/// A square given as an argument.
fn square_arg(c: &NativeCall<'_>, n: usize) -> Option<At> {
    crate::bind_world::square_coords(&c.arg(n))
}

pub fn register(thread: &mut Thread) {
    let b = expose_class(thread, pz_vehicles::lua::BASE_VEHICLE_CLASS, None);
    b.method("createVehicleKey", |c| {
        let v = vehicle(c)?;
        let key = car_key(c.thread, &v)?;
        Ok(c.push(key.map(|k| crate::bind_items::item_value(&k)).unwrap_or_default()))
    });
    b.method("addKeyToGloveBox", |c| {
        let v = vehicle(c)?;
        in_glove_box(c.thread, &v)?;
        Ok(0)
    });
    b.method("addKeyToWorld", |c| {
        let (v, crashed) = (vehicle(c)?, c.arg(1).truthy());
        somewhere(c.thread, &v, crashed)?;
        Ok(0)
    });
    b.method("trySpawnKey", |c| {
        let (v, crashed) = (vehicle(c)?, c.arg(1).truthy());
        of_a_new_car(c.thread, &v, crashed)?;
        Ok(0)
    });
    b.method("putKeyToContainer", |c| {
        let (v, inside, at) = (vehicle(c)?, crate::bind_item_container::container_of_value(&c.arg(1)), square_arg(c, 2));
        if let Some(inside) = inside {
            in_container(c.thread, &v, &inside, at)?;
        }
        Ok(0)
    });
    b.method("putKeyToWorld", |c| {
        let v = vehicle(c)?;
        if let Some(at) = square_arg(c, 1) {
            on_the_ground(c.thread, &v, at)?;
        }
        Ok(0)
    });
    b.method("addBuildingKeyToGloveBox", |c| {
        let v = vehicle(c)?;
        if let Some(home) = square_arg(c, 1).and_then(|(x, y, z)| building_at(x, y, z)) {
            house_key_in_glove_box(c.thread, &v, home)?;
        }
        Ok(0)
    });
    b.method("keyNamerVehicle", |c| {
        let v = vehicle(c)?;
        if let Some(key) = crate::bind_items::item_arg_value(&c.arg(1)) {
            name_after_car(&key, &v);
        }
        Ok(0)
    });
    b.method("checkZombieKeyForVehicle", |c| {
        let v = vehicle(c)?;
        let good = chr_from_value(&c.arg(1)).is_some_and(|z| drives(kit(&z).0.as_deref(), &v));
        Ok(c.push(good))
    });
    b.method("trySpawnVehicleKeyOnZombie", |c| {
        let (v, who) = (vehicle(c)?, c.arg(1));
        let given = on_somebody(c.thread, &v, &who)?;
        Ok(c.push(given))
    });
    let b = expose_class(thread, "zombie.characters.IsoZombie", None);
    b.method("shouldZombieHaveKey", |c| {
        let bandits = c.arg(1).truthy();
        let has = chr_from_value(&c.arg(0)).is_some_and(|z| {
            let (outfit, skeleton) = kit(&z);
            !skeleton && carries_keys(outfit.as_deref(), bandits)
        });
        Ok(c.push(has))
    });
    b.method("addItemToSpawnAtDeath", |c| {
        let item = crate::bind_items::item_arg_value(&c.arg(1));
        if let (Some(z), Some(item)) = (chr_from_value(&c.arg(0)), item) {
            z.borrow_mut().zombie.items_to_spawn_at_death.push(item);
        }
        Ok(0)
    });
}

#[cfg(test)]
mod tests;
