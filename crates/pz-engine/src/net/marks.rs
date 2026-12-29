//! Numbers that say what a square has on it, to know when it has changed.
//!
//! A mark is only ever compared with another made in the same copy of the
//! game: of the square as it is and of the same square as another copy tells
//! of it. What each copy works out for itself (how old the food is, what
//! erodes, the blood) is left out.

use std::hash::{Hash, Hasher};

use pz_inventory::item::{InventoryItem, ItemKind};
use pz_inventory::moddata::ItemModData;
use pz_inventory::shared::{ContainerRef, ItemRef};
use pz_inventory::lua_table::{LuaKey, LuaTable, LuaValue};
use pz_kahlua::{TableRef, Value};
use pz_lua_api::bind_character_sim::LuaGameCharacter;
use pz_world::chunk::IsoGridSquare;
use pz_world::objects::{IsoObject, ItemContainer, ObjectKind};
use pz_inventory::SavedItem;
use pz_vehicles::part::PartItem;
use pz_vehicles::{PartRef, VehicleRef};
use pz_world::save::visual::IsoDeadBody;
use pz_world::sprite::IsoSpriteManager;
use rustc_hash::FxHasher;

/// What can be taken from a square: the items in its containers and on its
/// floor, and its corpses.
pub(super) type Ids = Vec<i64>;

fn put(h: &mut FxHasher, v: impl Hash) {
    v.hash(h);
}

/// A number that changes little by little, in steps.
fn steps(h: &mut FxHasher, v: f32, step: f32) {
    put(h, (v / step).round() as i64);
}

fn number(n: f64) -> u64 {
    if n == 0.0 { 0 } else { n.to_bits() }
}

fn saved_table(t: &LuaTable) -> u64 {
    let mut all = 0u64;
    for (k, v) in &t.entries {
        let mut h = FxHasher::default();
        match k {
            LuaKey::Str(s) => put(&mut h, s.as_str()),
            LuaKey::Num(n) => put(&mut h, number(*n)),
        }
        match v {
            LuaValue::Str(s) => put(&mut h, s.as_str()),
            LuaValue::Num(n) => put(&mut h, number(*n)),
            LuaValue::Bool(b) => put(&mut h, *b),
            LuaValue::Table(t) => put(&mut h, saved_table(t)),
            LuaValue::Unsaveable => continue,
        }
        all = all.wrapping_add(h.finish());
    }
    all
}

/// The same number for a table as Lua has it.
fn live_table(t: &TableRef, deep: u8) -> u64 {
    lua_table(t, deep, number)
}

fn lua_table(t: &TableRef, deep: u8, number: fn(f64) -> u64) -> u64 {
    let mut all = 0u64;
    let Ok(entries) = t.try_entries() else { return 0 };
    for (k, v) in entries {
        let mut h = FxHasher::default();
        match &k {
            Value::Str(s) => put(&mut h, &**s),
            Value::Num(n) => put(&mut h, number(*n)),
            _ => continue,
        }
        match &v {
            Value::Str(s) => put(&mut h, &**s),
            Value::Num(n) => put(&mut h, number(*n)),
            Value::Bool(b) => put(&mut h, *b),
            Value::Table(t) if deep < 8 => put(&mut h, lua_table(t, deep + 1, number)),
            _ => continue,
        }
        all = all.wrapping_add(h.finish());
    }
    all
}

fn table(t: Option<&ItemModData>) -> u64 {
    match t {
        Some(ItemModData::Archive(t)) => saved_table(t),
        Some(ItemModData::Live(t)) => live_table(t, 0),
        None => 0,
    }
}

/// What `i` is, without what is inside it.
pub(super) fn item(i: &InventoryItem) -> u64 {
    let mut h = FxHasher::default();
    let h = &mut h;
    put(h, (i.id, i.registry_id, i.uses, i.condition, i.activated, i.have_been_repaired, i.key_id));
    put(h, (i.current_ammo_count, i.max_capacity, i.recorded_media_index, i.favorite, i.custom_name));
    if i.custom_name {
        put(h, i.name.as_str());
    }
    put(h, table(i.table.as_ref()));
    if let Ok(Some(fluid)) = i.get_fluid_ref() {
        if let Some(f) = fluid.try_borrow().ok().as_ref().and_then(|f| f.fluid()) {
            steps(h, f.get_amount(), 0.02);
        }
    }
    match &i.kind {
        ItemKind::Food(f) => {
            steps(h, f.hung_change, 0.005);
            steps(h, f.thirst_change, 0.005);
            steps(h, f.heat, 0.5);
            put(h, (f.cooked, f.burnt, f.frozen, f.poison_power, f.spices.as_ref().map_or(0, Vec::len)));
        }
        ItemKind::Clothing(c) | ItemKind::AlarmClockClothing(c, _) => {
            steps(h, c.dirtyness, 5.0);
            steps(h, c.blood_level, 5.0);
            put(h, c.patches.as_ref().map_or(0, Vec::len));
        }
        ItemKind::Weapon(w) => {
            put(h, (w.contains_clip, w.round_chambered, w.is_jammed, w.spent_round_chambered, w.spent_round_count));
            for part in &w.attachments {
                put(h, item(part));
            }
        }
        ItemKind::Literature(l) => {
            put(h, l.already_read_pages);
            put(h, l.custom_pages.as_ref());
            put(h, l.locked_by.as_ref());
        }
        ItemKind::Key { key_id, number_of_key } => put(h, (*key_id, *number_of_key)),
        ItemKind::Radio(_, d) => put(h, (d.is_turned_on, d.channel, d.media_index, d.has_battery)),
        ItemKind::Map { symbols, .. } => put(h, symbols.as_slice()),
        _ => {}
    }
    if let ItemKind::AlarmClock(a) | ItemKind::AlarmClockClothing(_, a) = &i.kind {
        put(h, (a.alarm_hour, a.alarm_minutes, a.alarm_set));
    }
    h.finish()
}

/// The container inside `i`, if it is a bag that somebody has opened.
pub(super) fn inside(i: &InventoryItem) -> Option<ContainerRef> {
    match &i.kind {
        ItemKind::Container(c) => c.container.slot().cloned(),
        _ => None,
    }
}

fn item_and_inside(i: &InventoryItem, h: &mut FxHasher, ids: &mut Ids) {
    ids.push(i64::from(i.id));
    put(h, item(i));
    if let Some(c) = inside(i) {
        if let Ok(c) = c.try_borrow() {
            items(&c.items, &c.raw_items, h, ids);
        }
    }
}

fn items(live: &[ItemRef], raw: &[SavedItem], h: &mut FxHasher, ids: &mut Ids) {
    // In which order they are is nobody's business.
    let mut all = 0u64;
    for i in live {
        let Ok(i) = i.try_borrow() else { continue };
        let mut one = FxHasher::default();
        item_and_inside(&i, &mut one, ids);
        all = all.wrapping_add(one.finish());
    }
    all = all.wrapping_add(saved(raw, ids));
    put(h, (0xC0u8, all));
}

fn saved(raw: &[SavedItem], ids: &mut Ids) -> u64 {
    let mut all = 0u64;
    for i in raw {
        let mut one = FxHasher::default();
        match i {
            SavedItem::Item(i) => item_and_inside(i, &mut one, ids),
            SavedItem::Raw(bytes) => put(&mut one, bytes.as_slice()),
        }
        all = all.wrapping_add(one.finish());
    }
    all
}

fn container(c: &ContainerRef, h: &mut FxHasher, ids: &mut Ids) {
    if let Ok(c) = c.try_borrow() {
        items(&c.items, &c.raw_items, h, ids);
    }
}

fn saved_container(c: &ItemContainer, h: &mut FxHasher, ids: &mut Ids) {
    put(h, (0xC0u8, saved(&c.items, ids)));
}

/// What the containers of `o` hold.
pub(super) fn contents(o: &IsoObject, ids: &mut Ids) -> u64 {
    let mut h = FxHasher::default();
    if let ObjectKind::Mannequin(m) = &o.kind {
        match (&m.runtime_container, &m.container) {
            (Some(c), _) => container(c, &mut h, ids),
            (None, Some(c)) => saved_container(c, &mut h, ids),
            _ => {}
        }
    } else if let Some(r) = &o.runtime_containers {
        r.iter().for_each(|c| container(c, &mut h, ids));
    } else {
        o.containers().for_each(|c| saved_container(c, &mut h, ids));
    }
    h.finish()
}

/// What `o` is and how it is, without what it holds.
pub(super) fn object(o: &IsoObject, sprites: &IsoSpriteManager) -> u64 {
    let mut h = FxHasher::default();
    let h = &mut h;
    put(h, o.kind.native_class_name());
    match o.sprite.try_id(sprites) {
        Ok(id) if id > 0 => put(h, id),
        _ => put(h, o.sprite_name.as_ref().map(|n| format!("{n:?}"))),
    }
    put(h, (o.name.as_ref().map(|n| format!("{n:?}")), o.key_id, o.sheet_rope, o.moved_thumpable, o.uses_external_water_source));
    put(h, o.container_count());
    if let Some(c) = o.custom_color {
        c.iter().for_each(|c| steps(h, *c, 0.01));
    }
    put(h, match &o.runtime_mod_data {
        Some(t) => live_table(&t.0, 0),
        None => o.mod_data.as_ref().map_or(0, saved_table),
    });
    if let Ok(Some(fluid)) = o.components.get_ref(pz_entity::ComponentType::FluidContainer) {
        if let Some(f) = fluid.try_borrow().ok().as_ref().and_then(|f| f.fluid()) {
            steps(h, f.get_amount(), 0.5);
        }
    }
    match &o.kind {
        ObjectKind::Door(d) => put(h, format!("{d:?}")),
        ObjectKind::Curtain(c) => put(h, format!("{c:?}")),
        ObjectKind::Window(w) => put(h, format!("{w:?}")),
        ObjectKind::LightSwitch(s) => {
            put(h, (s.activated, s.can_be_modified, s.use_battery, s.has_battery, s.bulb_item.as_deref()));
            steps(h, s.power, 0.1);
        }
        ObjectKind::Barbecue(b) => {
            put(h, (b.has_propane_tank, b.lit, b.smouldering, b.fuel_amount_minutes / 10));
        }
        ObjectKind::Fireplace(f) => put(h, (f.lit, f.smouldering, f.fuel_amount_minutes / 10)),
        ObjectKind::Stove(s) => {
            put(h, (s.activated, s.broken));
            steps(h, s.max_temperature, 1.0);
        }
        ObjectKind::CombinationWasherDryer(w) | ObjectKind::StackedWasherDryer(w) => {
            put(h, (w.dryer_mode, w.washer.activated, w.dryer.activated));
        }
        ObjectKind::ClothingWasher(w) => put(h, w.activated),
        ObjectKind::ClothingDryer(d) => put(h, d.activated),
        ObjectKind::Radio(d) | ObjectKind::Television(d) => {
            put(h, (d.is_turned_on, d.channel, d.media_index, d.has_battery, d.is_battery_powered, d.headphone_type));
            steps(h, d.device_volume, 0.05);
        }
        ObjectKind::Mannequin(m) => put(h, (m.dir, m.pose.as_deref(), m.worn_items.len())),
        ObjectKind::Tree(t) => put(h, (t.size, t.damage)),
        ObjectKind::WorldInventory(w) => {
            let w = w.borrow();
            for v in [w.xoff, w.yoff, w.zoff] {
                steps(h, v, 0.01);
            }
            put(h, w.extended_placement);
        }
        ObjectKind::Thumpable(t) => {
            put(h, (t.open, t.locked, t.health / 5, t.max_health, t.paintable, t.can_be_plastered, t.can_barricade));
            put(h, (t.locked_by_key, t.locked_by_padlock, t.locked_by_code, t.have_fuel, t.light_source_on, t.is_container));
            put(h, (table(t.table.as_ref()), table(t.mod_data.as_ref())));
        }
        ObjectKind::Compost(c) => {
            steps(h, c.compost, 5.0);
            put(h, c.health);
        }
        ObjectKind::FeedingTrough(t) => {
            steps(h, t.water, 0.5);
            put(h, t.feeding_types.len());
        }
        ObjectKind::Barricade(b) => put(h, format!("{b:?}")),
        ObjectKind::Hutch(x) => put(h, x.master.as_ref().map(|m| (m.open, m.open_egg_hatch, m.animals.len()))),
        ObjectKind::Generator(g) => {
            put(h, (g.connected, g.activated, g.condition));
            steps(h, g.fuel, 0.5);
        }
        ObjectKind::CarBatteryCharger(c) => put(h, (c.activated, c.item.is_some(), c.battery.is_some())),
        _ => {}
    }
    h.finish()
}

/// What `body` is called in [`Ids`].
pub(super) fn corpse_id(b: &IsoDeadBody) -> i64 {
    1 << 40 | i64::from(b.object_id.0 as u16) | i64::from(b.object_id.1 as u8) << 16
}

/// How `b` lies, without what it carries.
pub(super) fn corpse(b: &IsoDeadBody) -> u64 {
    let mut h = FxHasher::default();
    let h = &mut h;
    put(h, corpse_id(b));
    for v in [b.base.x, b.base.y, b.base.z, b.angle, b.reanimate_time] {
        steps(h, v, 0.05);
    }
    put(h, (b.crawling, b.fake_dead, b.was_skeleton, b.fall_on_front));
    put(h, match &b.runtime_mod_data {
        Some(t) => live_table(&t.0, 0),
        None => b.base.mod_data.as_ref().map_or(0, saved_table),
    });
    h.finish()
}

pub(super) fn corpse_contents(b: &IsoDeadBody, ids: &mut Ids) -> u64 {
    let mut h = FxHasher::default();
    match (&b.runtime, &b.container) {
        (Some(r), _) => container(&r.container, &mut h, ids),
        (None, Some(c)) => saved_container(c, &mut h, ids),
        _ => {}
    }
    h.finish()
}

/// The item that lies on the floor as `o`.
pub(super) fn on_the_floor(o: &IsoObject) -> Option<ItemRef> {
    match &o.kind {
        ObjectKind::WorldInventory(w) => w.borrow().item.item_ref(),
        _ => None,
    }
}

/// The square's own: what is not an object.
pub(super) fn own(sq: &IsoGridSquare) -> u64 {
    let mut h = FxHasher::default();
    put(&mut h, (sq.burnt_out, match &sq.runtime_mod_data {
        Some(t) => live_table(&t.0, 0),
        None => sq.mod_data.as_ref().map_or(0, saved_table),
    }));
    h.finish()
}

/// All of it, and what can be taken from it.
pub(super) fn square(sq: &IsoGridSquare, sprites: &IsoSpriteManager) -> (u64, Ids) {
    let mut ids = Ids::new();
    if sq.objects.is_empty() && sq.static_moving.is_empty() {
        return (own(sq), ids);
    }
    let mut h = FxHasher::default();
    put(&mut h, own(sq));
    for o in &sq.objects {
        let Ok(o) = o.try_borrow() else { continue };
        put(&mut h, (object(&o, sprites), contents(&o, &mut ids)));
        if let Some(i) = on_the_floor(&o) {
            if let Ok(i) = i.try_borrow() {
                item_and_inside(&i, &mut h, &mut ids);
            }
        }
    }
    let mut bodies = 0u64;
    for b in &sq.static_moving {
        let Ok(b) = b.try_borrow() else { continue };
        ids.push(corpse_id(&b));
        let mut one = FxHasher::default();
        put(&mut one, (corpse(&b), corpse_contents(&b, &mut ids)));
        bodies = bodies.wrapping_add(one.finish());
    }
    put(&mut h, bodies);
    (h.finish(), ids)
}

/// How an animal is, without where it is or what it is about. What it feels
/// and what grows on it goes in steps.
pub(super) fn animal(a: &LuaGameCharacter) -> u64 {
    let mut h = FxHasher::default();
    let h = &mut h;
    let Some(f) = a.animal_fields() else { return 0 };
    let (an, d) = (&f.animal, &f.animal.data);
    put(h, (an.animal_type.as_deref(), d.breed.as_ref().and_then(|b| b.name.as_deref()), an.custom_name.as_deref()));
    put(h, a.descriptor.as_ref().is_some_and(|d| d.borrow().is_female()));
    put(h, (d.can_have_milk, d.pregnant, d.fertilized, d.age, an.milk_removed, an.wild, an.on_hook, an.item_id));
    put(h, (an.pet_timer > 0.0, an.mother_id, an.genetic_disorder.len(), an.full_genome.len()));
    put(h, (d.attached_player.is_some(), d.attached_player.and_then(pz_lua_api::live_animals::view::character_id), f.lured_by));
    let tied = d.attached_tree.is_some().then_some((d.attached_tree_x, d.attached_tree_y));
    put(h, tied.unwrap_or((an.attach_back_to_tree_x, an.attach_back_to_tree_y)));
    put(h, a.path.vehicle);
    steps(h, a.health, 0.02);
    steps(h, a.stats.get(&f.hunger), 0.1);
    steps(h, a.stats.get(&f.thirst), 0.1);
    steps(h, an.stress_level, 5.0);
    steps(h, d.milk_qty, 0.5);
    steps(h, d.wool_qty, 0.5);
    steps(h, d.size, 0.02);
    steps(h, d.weight.max(0.1).ln(), 0.05);
    let mut trusts = 0u64;
    for (who, much) in &an.player_acceptance {
        let mut one = FxHasher::default();
        put(&mut one, who);
        steps(&mut one, *much, 5.0);
        trusts = trusts.wrapping_add(one.finish());
    }
    put(h, trusts);
    put(h, a.saved_mod_data().ok().flatten().as_ref().map_or(0, saved_table));
    h.finish()
}

/// A part of a car: what it is like and what is in it. What wears out or
/// runs out little by little goes in steps.
pub(super) fn car_part(p: &PartRef, ids: &mut Ids) -> u64 {
    let mut h = FxHasher::default();
    let h = &mut h;
    let st = p.st();
    match &st.item {
        Some(PartItem::Item(i)) => {
            if let Ok(i) = i.try_borrow() {
                item_and_inside(&i, h, ids);
            }
        }
        Some(PartItem::Raw(i)) => put(h, saved(std::slice::from_ref(i), ids)),
        None => put(h, 0u8),
    }
    if let Some(c) = &st.container {
        container(c, h, ids);
    }
    put(h, st.mod_data.as_ref().map_or(0, |t| lua_table(t, 0, |n| (n * 5.0).round() as i64 as u64)));
    if let Some(d) = &st.device_data {
        put(h, (d.is_turned_on, d.channel, d.media_index, d.has_battery, d.headphone_type));
        steps(h, d.device_volume, 0.05);
    }
    put(h, st.door.map(|d| (d.open, d.locked, d.lock_broken)));
    put(h, st.window.map(|w| w.open));
    put(h, st.light.as_ref().map(|l| (l.active, l.focusing)));
    put(h, (st.created, st.condition, st.mechanic_skill_installer));
    h.finish()
}

/// What a car is like, but for its parts, where it is and how it goes.
pub(super) fn car(v: &VehicleRef) -> u64 {
    let mut h = FxHasher::default();
    let h = &mut h;
    let engine = v.engine_part().map(|_| v.with_engine(|e| (e.loudness, e.quality, e.power)));
    let st = v.st();
    put(h, (engine, st.skin_index, st.key_id, st.key_spawned, st.headlights_on, st.sound_horn_on, st.sound_back_move_on));
    put(h, (st.front_end_durability, st.rear_end_durability, st.current_front_end_durability, st.current_rear_end_durability));
    put(h, (st.lightbar_lights_mode.mode, st.lightbar_siren_mode, st.key_is_on_door, st.hotwired, st.hotwired_broken));
    put(h, (st.keys_in_ignition, st.alarmed, st.alarm.start_time > 0.0, st.previously_entered, st.previously_moved));
    put(h, st.ignition_switch.first().and_then(|k| Some(k.try_borrow().ok()?.id)));
    for v in [st.rust, st.color_hue, st.color_saturation, st.color_value, st.regulator_speed] {
        steps(h, v, 0.02);
    }
    let mut blood: Vec<_> = st.blood_intensity.iter().map(|(place, much)| (place.as_str(), *much)).collect();
    blood.sort_unstable();
    put(h, blood);
    put(h, st.vehicle_towing_id);
    if st.vehicle_towing_id != -1 {
        put(h, (st.tow_attachment_self.as_deref(), st.tow_attachment_other.as_deref()));
    }
    put(h, st.mod_data.as_ref().map_or(0, |t| live_table(t, 0)));
    h.finish()
}
