//! What a container's loot goes through once it has been rolled
//! (`doRollItem`, `rollContainerItem`): keys of the house or of a car
//! nearby, tapes, wear, rubbish, the insides of bags.

use pz_inventory::shared::{inventory_of, outermost_container_of, ContainerRef, ItemRef};
use pz_inventory::ItemKind;
use pz_kahlua::{LuaResult, Thread, Value};

use super::{call, class_is, roll_within, spawn_item, trigger, Target};
use crate::bind_item_container::{container_value, remove};
use crate::bind_items::as_loot::{self, chance, has_tag, script, tag, Neglect};
use crate::bind_items::item_value;
use crate::item_picker::{Distributions, PickerContainer, PickerRoom};
use crate::keys;

const DEAD_BODY: &str = "zombie.iso.objects.IsoDeadBody";

/// Whether the roll goes on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Then {
    GoOn,
    Stop,
}

/// What a roll knows of its container before it starts.
pub(super) struct Place {
    pub trash: bool,
    pub shop: bool,
    /// For sale here, whatever the list says.
    pub sold_here: bool,
    laundry: bool,
    dirty: bool,
    wet: bool,
}

impl Place {
    pub fn new(d: &Distributions, dist: &PickerContainer, tg: &Target, room: Option<&PickerRoom>) -> Self {
        let is = |class: &str, kind: &str| class_is(&tg.parent, class) || tg.kind == kind;
        let dryer = is("zombie.iso.objects.IsoClothingDryer", "clothingdryer");
        let washer = is("zombie.iso.objects.IsoClothingWasher", "clothingwasher");
        let mut wet = dryer && super::next_bool(5);
        let mut dirty = false;
        if washer {
            if super::next_bool(2) {
                wet = true;
            } else {
                dirty = true;
            }
        }
        let trash = dist.is_trash;
        let sold_here = is_shop(d, tg);
        let shop = !tg.is_corpse() && !trash && (dist.is_shop || sold_here || room.is_some_and(|r| r.is_shop));
        Self { trash, shop, sold_here, laundry: dryer || washer, dirty, wet }
    }
}

/// `ItemContainer.isShop()`.
pub(crate) fn is_shop(d: &Distributions, tg: &Target) -> bool {
    let Some(room) = tg.room.as_ref().and_then(|r| d.rooms.get(&r.name)) else { return false };
    let list = [tg.kind.as_str(), "other", "all"].iter().find_map(|k| room.containers.get(*k));
    room.is_shop || list.is_some_and(|c| c.is_shop)
}

/// `(rooms in the building, keys of it about already)`.
fn keys_about(at: Option<(i32, i32, i32)>) -> Option<(usize, usize, i32)> {
    let (x, y, z) = at?;
    let building = crate::bind_world::building_at(x, y, z)?;
    crate::bind_world::look_at_world(|w| {
        let def = w.meta_grid.as_ref()?.building_defs.get(building)?;
        Some((building, def.rooms.len(), def.key_spawned))
    })
}

/// A key of the house: it is this one's, as long as there are not too many
/// of it (one more every `rooms_each` rooms). Whether it stays.
fn house_key(key: &ItemRef, outer: &ContainerRef, at: Option<(i32, i32, i32)>, rooms_each: i32) -> bool {
    let Some((building, rooms, about)) = keys_about(at) else { return false };
    let most = (rooms as i32 / rooms_each + 1).max(2);
    if about > most || count_tag(outer, tag::BUILDING_KEY) > 1 {
        return false;
    }
    let Some(id) = keys::change_building(building, |def| {
        def.key_spawned = about + 1;
        def.key_id
    }) else {
        return false;
    };
    crate::bind_items::set_key_id(key, id);
    let (x, y, z) = at.unwrap_or_default();
    crate::bind_key_namer::name_key_at(&mut key.borrow_mut(), x, y, z);
    true
}

/// `getCountTagRecurse(tag)`.
pub(crate) fn count_tag(c: &ContainerRef, tag: &str) -> usize {
    let items = c.borrow().items.clone();
    items
        .iter()
        .map(|i| {
            let (is, inside) = {
                let i = i.borrow();
                (i.has_tag(tag), inventory_of(&i))
            };
            usize::from(is) + inside.map_or(0, |c| count_tag(&c, tag))
        })
        .sum()
}

fn is_car_key(item: &ItemRef) -> bool {
    has_tag(item, tag::CAR_KEY) || item.borrow().get_full_type() == "Base.CarKey"
}

/// A tape or a record gets what is on it. `Some` says how the roll ends when
/// there is nothing left to put on it.
fn media(t: &mut Thread, item: &ItemRef, c: &ContainerRef) -> LuaResult<Then> {
    let Some(kind) = script(item, |s| s.recorded_media_cat.clone()).flatten() else { return Ok(Then::GoOn) };
    let data = crate::bind_radio::random_media(&kind);
    if !data.is_nil() {
        call(t, &item_value(item), "setRecordedMediaData", &[data])?;
        return Ok(Then::GoOn);
    }
    remove(t, c, item)?;
    if kind.eq_ignore_ascii_case("Home-VHS") {
        let data = crate::bind_radio::random_media("Retail-VHS");
        if !data.is_nil() {
            if let Some(tape) = spawn_item(t, c, "Base.VHS_Retail")? {
                call(t, &item_value(&tape), "setRecordedMediaData", &[data])?;
            }
        }
    }
    Ok(Then::Stop)
}

/// `DoWeaponUpgrade`.
fn upgrade(t: &mut Thread, d: &Distributions, weapon: &ItemRef) -> LuaResult<()> {
    let kind = weapon.borrow().get_type().to_string();
    let Some(parts) = d.upgrades.get(&kind).filter(|p| !p.is_empty()) else { return Ok(()) };
    for _ in 0..super::rand(parts.len() as i32) {
        let name = &parts[super::rand(parts.len() as i32) as usize];
        if let Some(part) = crate::bind_items::try_create_item(name, 1.0)? {
            crate::bind_items::initialise_item(t, &part);
            call(t, &item_value(weapon), "attachWeaponPart", &[item_value(&part)])?;
        }
    }
    Ok(())
}

/// Something of a dead person with their name on it.
fn owned(t: &mut Thread, item: &ItemRef, parent: &Value) -> LuaResult<()> {
    if !class_is(parent, DEAD_BODY) {
        return Ok(());
    }
    for (tag, how) in [("base:applyownername", "nameAfterDescriptor"), ("base:monogramownername", "monogramAfterDescriptor")] {
        if has_tag(item, tag) {
            let who = call(t, parent, "getDescriptor", &[])?;
            call(t, &item_value(item), how, &[who])?;
            break;
        }
    }
    Ok(())
}

/// A map of somewhere.
fn is_map(item: &ItemRef) -> bool {
    matches!(&item.borrow().kind, ItemKind::Map { map_id, .. } if !map_id.is_empty())
}

/// The map of someone's hoard, perhaps.
fn stash(item: &ItemRef, dist: &PickerContainer, parent: &Value) {
    if !matches!(item.borrow().kind, ItemKind::Map { .. }) {
        return;
    }
    let likely = if dist.stash_chance > 0 { dist.stash_chance } else { 80 };
    crate::bind_stash::check_stash_item_in_world(item, likely, class_is(parent, DEAD_BODY));
}

/// `SpawnWith`: the other shoe, the other half of the suit.
fn along_with(t: &mut Thread, item: &ItemRef, c: &ContainerRef) -> LuaResult<()> {
    let Some(name) = script(item, |s| s.spawn_with.clone()).flatten().filter(|s| !s.is_empty()) else { return Ok(()) };
    if let Some(other) = spawn_item(t, c, &name)? {
        crate::bind_items::takes_after::copy_clothing(t, &other, item)?;
    }
    Ok(())
}

fn empty(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    let fluid = call(t, &item_value(item), "getFluidContainer", &[])?;
    call(t, &fluid, "Empty", &[]).map(|_| ())
}

fn frozen(t: &mut Thread, item: &ItemRef, kind: &str) -> LuaResult<()> {
    if kind == "freezer" && as_loot::is_food(item) && crate::bind_item_age::is_freezing(t, item)? {
        call(t, &item_value(item), "freeze", &[])?;
    }
    Ok(())
}

fn half_used(item: &ItemRef) {
    if as_loot::is_drainable(item) && chance(if has_tag(item, tag::LESS_FULL) { 80 } else { 40 }) {
        as_loot::randomize_uses(item);
    }
}

fn general_condition(t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
    call(t, &item_value(item), "randomizeGeneralCondition", &[]).map(|_| ())
}

/// Something whose edge or condition can be seen.
fn shows_wear(item: &ItemRef) -> bool {
    has_tag(item, tag::SHOW_CONDITION)
        || as_loot::is_weapon(item)
        || crate::item_tooltip::components::has_sharpness(&item.borrow())
}

/// `rollContainerItem`: fills a bag from a list, and the bags inside it.
pub(crate) fn fill_bag(t: &mut Thread, d: &Distributions, bag: &ItemRef, dist: &PickerContainer) -> LuaResult<()> {
    let Some(inside) = inventory_of(&bag.borrow()) else { return Ok(()) };
    let tg = Target::new(&inside);
    roll_within(t, d, dist, &tg, false)?;
    if let Some(junk) = &dist.junk {
        roll_within(t, d, junk, &tg, true)?;
    }
    Ok(())
}

fn filled(t: &mut Thread, bag: &ItemRef) {
    let Some(inside) = inventory_of(&bag.borrow()) else { return };
    let kind = bag.borrow().get_type().to_string();
    trigger(t, "OnFillContainer", &[Value::str("Container"), Value::str(&kind), container_value(&inside)]);
}

/// A bag that has just been made, with what its kind usually carries
/// (`ItemSpawner.spawnItem`).
pub(super) fn usual_contents(t: &mut Thread, d: &Distributions, bag: &ItemRef) -> LuaResult<()> {
    if !matches!(bag.borrow().kind, ItemKind::Container(_)) {
        return Ok(());
    }
    let kind = bag.borrow().get_type().to_string();
    if let Some(dist) = d.containers.get(&kind) {
        fill_bag(t, d, bag, dist)?;
        filled(t, bag);
    }
    Ok(())
}

/// More for a bag, as its list says or as its kind does now and then
/// (`often`). Whether it is still there.
fn bag_again(t: &mut Thread, d: &Distributions, bag: &ItemRef, dist: &PickerContainer, c: &ContainerRef, often: Option<bool>) -> LuaResult<bool> {
    if !matches!(bag.borrow().kind, ItemKind::Container(_)) {
        return Ok(true);
    }
    if let Some(own) = dist.bags.as_ref().filter(|_| !has_tag(bag, tag::BAGS_FILL_EXCEPTION)) {
        if let Some(inside) = inventory_of(&bag.borrow()) {
            roll_within(t, d, own, &Target::new(&inside), false)?;
        }
        filled(t, bag);
        return Ok(true);
    }
    let kind = bag.borrow().get_type().to_string();
    let Some(usual) = d.containers.get(&kind) else { return Ok(true) };
    let fills = match often {
        Some(may) => may && super::rand(usual.fill_rand) == 0,
        None => true,
    };
    if fills {
        fill_bag(t, d, bag, usual)?;
        let bare = inventory_of(&bag.borrow()).is_some_and(|i| i.borrow().items.is_empty());
        if bare && has_tag(bag, tag::NEVER_EMPTY) {
            remove(t, c, bag)?;
            return Ok(false);
        }
        filled(t, bag);
    }
    Ok(true)
}

/// Where everything around a bag is.
struct Around {
    outer: Option<ContainerRef>,
    parent: Value,
    at: Option<(i32, i32, i32)>,
}

impl Around {
    fn of(c: &ContainerRef) -> Self {
        let bag = c.borrow().containing_item.clone();
        let outer = bag.and_then(|b| outermost_container_of(&b));
        let parent = outer.as_ref().map(|o| crate::bind_item_container::parent_of(&o.borrow())).unwrap_or_default();
        let at = outer.as_ref().and_then(|o| {
            crate::bind_world::square_coords(&crate::bind_item_container::source_grid(o))
        });
        Self { outer, parent, at }
    }
}

/// What a thing found in a piece of furniture, a car or a dead person goes
/// through (`doRollItem`).
#[allow(clippy::too_many_arguments)]
pub(super) fn in_furniture(
    t: &mut Thread,
    d: &Distributions,
    item: &ItemRef,
    dist: &PickerContainer,
    tg: &Target,
    place: &Place,
    was_empty: bool,
    fills_bags: bool,
) -> LuaResult<Then> {
    let c = &tg.c;
    if !place.shop {
        stash(item, dist, &tg.parent);
    }
    frozen(t, item, &tg.kind)?;
    if matches!(item.borrow().kind, ItemKind::Key { .. }) && has_tag(item, tag::BUILDING_KEY) {
        // Whoever is dead has the key of their own house, if any.
        if tg.is_corpse() || !house_key(item, c, tg.coords, 10) {
            remove(t, c, item)?;
        }
    }
    if matches!(item.borrow().kind, ItemKind::Key { .. }) && is_car_key(item) {
        keys::car_key_as_loot(t, item, c)?;
    }
    if media(t, item, c)? == Then::Stop {
        return Ok(Then::Stop);
    }
    if !dist.no_auto_age {
        as_loot::auto_age(t, item)?;
    }
    if !place.trash {
        upgrade(t, d, item)?;
    }
    if !place.shop && !place.trash {
        half_used(item);
    }
    if was_empty {
        empty(t, item)?;
    }
    if !place.shop && !place.trash && shows_wear(item) && chance(40) {
        general_condition(t, item)?;
    }
    if !place.trash && as_loot::is_weapon(item) {
        if dist.gun_storage {
            as_loot::gun_rack(t, item, c, dist.dont_spawn_ammo)?;
        } else if !dist.dont_spawn_ammo && chance(90) {
            as_loot::firearm(t, item)?;
        }
    }
    if !place.shop {
        bag_again(t, d, item, dist, c, Some(fills_bags))?;
    }
    if (dist.cook_food || dist.can_burn) && as_loot::is_food(item) {
        let (cookable, becomes, minutes) =
            script(item, |s| (s.is_cookable, s.replace_on_cooked.is_some(), s.minutes_to_burn)).unwrap_or((false, false, 0));
        if cookable && !becomes {
            if dist.can_burn && minutes > 0 && chance(25) {
                as_loot::burn(item);
            } else {
                as_loot::cook(item);
                as_loot::auto_age(t, item)?;
            }
        }
    }
    if dist.is_trash {
        as_loot::neglect(t, item, Neglect::Trash)?;
    }
    if dist.is_worn {
        as_loot::neglect(t, item, Neglect::Worn)?;
    }
    if dist.is_rotten {
        as_loot::rot(t, item)?;
    }
    regional(item, tg.coords)?;
    if place.dirty {
        as_loot::clothes(t, item, 0, 75, 1, 0)?;
    }
    if place.wet {
        as_loot::clothes(t, item, 100, 0, 0, 0)?;
    }
    if !place.trash && !dist.is_worn {
        along_with(t, item, c)?;
    }
    owned(t, item, &tg.parent)?;
    if has_tag(item, tag::SPAWN_FULL_UNLESS_LAUNDRY) && !place.laundry {
        let most = item.borrow().get_max_uses();
        as_loot::set_uses(item, most);
    }
    as_loot::settle(t, item, place.sold_here && !place.trash && !tg.is_corpse())?;
    Ok(if dist.only_one { Then::Stop } else { Then::GoOn })
}

/// The papers of the region.
fn regional(item: &ItemRef, at: Option<(i32, i32, i32)>) -> LuaResult<()> {
    match at {
        Some((x, y, _)) if has_tag(item, tag::REGIONAL) => crate::bind_items::name_regional_paper(item, &region_at(x, y)),
        _ => Ok(()),
    }
}

/// `getSquareRegion()`.
fn region_at(x: i32, y: i32) -> String {
    keys::zone_name_at(x, y, "Region").unwrap_or_else(|| "General".into())
}

/// What a thing found in a bag goes through (`rollContainerItem`).
pub(super) fn in_bag(
    t: &mut Thread,
    d: &Distributions,
    item: &ItemRef,
    dist: &PickerContainer,
    tg: &Target,
    was_empty: bool,
) -> LuaResult<Then> {
    let c = &tg.c;
    let around = Around::of(c);
    if dist.max_map > 0 && is_map(item) {
        let maps = c.borrow().items.iter().filter(|i| is_map(i)).count();
        if maps as i32 > dist.max_map {
            remove(t, c, item)?;
        }
    }
    stash(item, dist, &around.parent);
    if !dist.is_trash {
        upgrade(t, d, item)?;
        if as_loot::is_weapon(item) && !dist.dont_spawn_ammo && chance(90) {
            as_loot::firearm(t, item)?;
        }
        if shows_wear(item) {
            general_condition(t, item)?;
        }
    }
    frozen(t, item, &tg.kind)?;
    half_used(item);
    if was_empty {
        empty(t, item)?;
    }
    if matches!(item.borrow().kind, ItemKind::Key { .. }) && has_tag(item, tag::BUILDING_KEY) {
        let kept = around.outer.as_ref().is_some_and(|outer| house_key(item, outer, around.at, 5));
        if around.outer.is_some() && !kept {
            remove(t, c, item)?;
        }
    }
    if media(t, item, c)? == Then::Stop {
        return Ok(Then::Stop);
    }
    bag_again(t, d, item, dist, c, None)?;
    if matches!(item.borrow().kind, ItemKind::Key { .. }) && is_car_key(item) {
        keys::car_key_as_loot(t, item, c)?;
    }
    if tg.kind != "freezer" {
        as_loot::auto_age(t, item)?;
    }
    if dist.is_trash {
        as_loot::neglect(t, item, Neglect::Trash)?;
    }
    if dist.is_worn {
        as_loot::neglect(t, item, Neglect::Worn)?;
    }
    regional(item, around.at)?;
    if !dist.is_worn && !dist.is_trash {
        along_with(t, item, c)?;
    }
    owned(t, item, &around.parent)?;
    if has_tag(item, tag::SPAWN_FULL_UNLESS_LAUNDRY) {
        let most = item.borrow().get_max_uses();
        as_loot::set_uses(item, most);
    }
    as_loot::settle(t, item, false)?;
    Ok(if dist.only_one { Then::Stop } else { Then::GoOn })
}

