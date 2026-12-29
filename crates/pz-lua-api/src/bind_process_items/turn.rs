//! What an item does by itself while the game goes on: the `update()` and
//! `finishupdate()` of `InventoryItem` and its kinds. Food warms, cooks and
//! hatches ([`super::cooking`], [`super::eggs`]); lamps burn what they hold;
//! wet cloths dry, or soak in the rain; what is on the fire boils.

use crate::bind_character_sim::fire_event;
use crate::bind_item_container as bags;
use crate::bind_items::outcomes::use_once;
use crate::bind_items::{as_loot::script, item_value, try_create_item};
use crate::item_tooltip::chr::{call_or, instance_of, is_player, static_field};
use pz_inventory::shared::{container_of, outermost_container_of, ContainerRef, ItemRef};
use pz_inventory::{ItemClass, ItemKind};
use pz_kahlua::{LuaResult, Thread, Value};
use std::collections::HashMap;
use std::rc::Rc;

const CHARACTER: &str = "zombie.characters.IsoGameCharacter";
const BARBECUE: &str = "zombie.iso.objects.IsoBarbecue";
const FIREPLACE: &str = "zombie.iso.objects.IsoFireplace";
/// How hot it has to be to cook.
pub(super) const COOKS: f32 = 1.6;
/// `Food.offAgeMax` of what never goes off.
const KEEPS: i32 = 1_000_000_000;
/// How long food goes between two looks at its heat.
const LOOK: f32 = 10.0;
/// And when it is as warm as what is around it.
const SETTLED: f32 = 60.0;

/// What becomes of the item in the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Then {
    Stays,
    /// It has nothing more to do by itself.
    Done,
}

/// The time and weather of one pass over the items, and the heat of the
/// containers met in it.
pub(super) struct Turn {
    /// `getMultiplier()`.
    pub by: f32,
    pub minute: i32,
    pub hour: i32,
    /// The clock has moved a minute since the last pass.
    pub new_minute: bool,
    /// `getRainIntensity()`; 0 when it does not rain.
    pub rain: f32,
    /// `DaysForRottenFoodRemoval`; -1 when rotten food stays.
    pub removal: i32,
    /// There are sandbox options to read (not in every test).
    pub ages: bool,
    pub heat: HashMap<usize, (f32, bool)>,
}

impl Turn {
    pub fn new(by: f32, new_minute: bool) -> Self {
        let time = crate::bind_climate::shared_game_time();
        let (minute, hour) = {
            let time = time.borrow();
            (time.minutes(), time.hour())
        };
        let rain = crate::bind_character_sim::with_sim_context(|ctx| {
            if ctx.is_raining() { ctx.rain_intensity() } else { 0.0 }
        });
        let removal = crate::bind_sandbox::current_int("DaysForRottenFoodRemoval");
        Self { by, minute, hour, new_minute, rain, removal: removal.unwrap_or(-1), ages: removal.is_some(), heat: HashMap::new() }
    }

    /// `getTemperature()` and `isTemperatureChanging()`.
    pub fn heat_of(&mut self, t: &mut Thread, c: &ContainerRef) -> LuaResult<(f32, bool)> {
        let key = Rc::as_ptr(c) as *const () as usize;
        if let Some(known) = self.heat.get(&key) {
            return Ok(*known);
        }
        let new = (bags::temperature(t, c)?, bags::is_temperature_changing(t, c)?);
        self.heat.insert(key, new);
        Ok(new)
    }

    pub fn update(&mut self, t: &mut Thread, item: &ItemRef) -> LuaResult<Then> {
        let Ok(class) = item.try_borrow().map(|i| i.template.class) else { return Ok(Then::Stays) };
        let then = match class {
            ItemClass::AlarmClock | ItemClass::AlarmClockClothing => super::alarms::update(t, item)?,
            // They have their own.
            ItemClass::Radio => Then::Stays,
            ItemClass::Food => self.food(t, item)?,
            ItemClass::Drainable => {
                self.drainable(t, item)?;
                self.drainable_done(t, item)?
            }
            ItemClass::Clothing => clothing(t, item)?,
            _ => {
                if self.base(t, item)? {
                    return Ok(Then::Done);
                }
                self.base_done(t, item)?
            }
        };
        Ok(then)
    }

    // ---- food ----

    fn food(&mut self, t: &mut Thread, item: &ItemRef) -> LuaResult<Then> {
        let look = {
            let Ok(mut i) = item.try_borrow_mut() else { return Ok(Then::Stays) };
            let id = i.id;
            let clock = &mut i.clock;
            clock.since += self.by / 1.6;
            if clock.wait == 0.0 {
                clock.wait = 1.0 + id.rem_euclid(LOOK as i32) as f32;
            }
            let look = clock.since >= clock.wait;
            let ItemKind::Food(f) = &i.kind else { return Ok(Then::Stays) };
            // Most of the food there is lies cold somewhere.
            if !look && !self.new_minute && f.heat <= COOKS {
                return Ok(Then::Stays);
            }
            look
        };
        if look {
            if item.borrow().has_tag("base:alreadycooked") {
                self.with_food(item, |f| f.set_cooked(true));
            }
            self.warm(t, item)?;
        }
        if super::eggs::hatches(self, t, item)? {
            return Ok(Then::Done);
        }
        let outer = outermost_container_of(item);
        if let Some(outer) = &outer {
            if super::cooking::cook(self, t, item, outer)? {
                return Ok(Then::Done);
            }
        }
        if self.new_minute && self.ages && super::cooking::rot(self, t, item, outer.as_ref())? {
            return Ok(Then::Done);
        }
        if !look && !self.new_minute {
            return Ok(Then::Stays);
        }
        self.food_done(t, item)
    }

    pub fn with_food<R>(&self, item: &ItemRef, f: impl FnOnce(&mut pz_inventory::item::FoodData) -> R) -> Option<R> {
        match &mut item.try_borrow_mut().ok()?.kind {
            ItemKind::Food(food) => Some(f(food)),
            _ => None,
        }
    }

    /// `updateTemperature()`.
    fn warm(&mut self, t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
        let since = {
            let mut i = item.borrow_mut();
            i.clock.wait = LOOK;
            std::mem::take(&mut i.clock.since)
        };
        let around = match outermost_container_of(item) {
            Some(c) => self.heat_of(t, &c)?.0,
            None => 1.0,
        };
        let settled = self.with_food(item, |f| {
            // A cold egg will not hatch.
            if f.fertilized && f.heat < 0.5 {
                f.fertilized = false;
            }
            f.heat = towards(f.heat, around, since);
            (f.heat - around).abs() < 0.001
        });
        if settled == Some(true) && around < COOKS {
            item.borrow_mut().clock.wait = SETTLED;
        }
        Ok(())
    }

    /// `Food.finishupdate()`; on the floor, unless `shouldUpdateInWorld()`.
    fn food_done(&mut self, t: &mut Thread, item: &ItemRef) -> LuaResult<Then> {
        let (heat, cookable, tainted, rots, fertilized) = {
            let i = item.borrow();
            let ItemKind::Food(f) = &i.kind else { return Ok(Then::Stays) };
            let replaced = f.replace_on_rotten.as_ref().is_some_and(|r| !r.is_empty());
            let rots = f.off_age_max != KEEPS && (replaced || self.removal != -1);
            (f.heat, f.is_cookable, f.tainted, rots, f.fertilized)
        };
        let bag = container_of(item);
        let floor = on_floor(item);
        if bag.is_none() && floor.is_none() {
            return Ok(Then::Done);
        }
        if cookable || rots {
            return Ok(Then::Stays);
        }
        if let Some(bag) = &bag {
            let (around, changing) = self.heat_of(t, bag)?;
            if heat != around || changing || tainted && around > 1.0 {
                return Ok(Then::Stays);
            }
        }
        Ok(if floor.is_some() && (heat != 1.0 || fertilized) { Then::Stays } else { Then::Done })
    }

    // ---- what runs on something ----

    /// `DrainableComboItem.update()`. The original can also cook one; no
    /// item of the game asks for it.
    pub fn drainable(&mut self, t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
        let bag = container_of(item);
        let heat = item.borrow().drainable_heat.unwrap_or(1.0);
        match outermost_container_of(item) {
            Some(outer) => {
                let around = self.heat_of(t, &outer)?.0;
                if heat != around {
                    item.borrow_mut().drainable_heat = Some(towards(heat, around, self.by));
                }
            }
            None if bag.is_none() && heat != 1.0 => item.borrow_mut().drainable_heat = Some(settle(heat, self.by)),
            None => (),
        }
        self.burn(t, item, bag.as_ref())?;
        self.soak(t, item)
    }

    /// The uses that go by themselves: a lamp in the hand, a candle.
    pub fn burn(&mut self, t: &mut Thread, item: &ItemRef, bag: Option<&ContainerRef>) -> LuaResult<()> {
        let rules = script(item, |s| (s.use_while_equipped, s.use_while_unequipped, s.ticks_per_equip_use()));
        let Some((equipped, unequipped, ticks)) = rules else { return Ok(()) };
        let (uses, on, switch) = {
            let i = item.borrow();
            (i.uses, i.is_activated(), i.can_be_activated())
        };
        if equipped && uses > 0 && (on || !switch) {
            let who = bag.map_or(Value::Nil, bags::parent);
            let v = item_value(item);
            let at_hand = is_player(&who)
                && (call_or(t, &who, "isHandItem", &[v.clone()], Value::Nil)?.truthy()
                    || call_or(t, &who, "isAttachedItem", &[v.clone()], Value::Nil)?.truthy());
            if at_hand {
                let now = self.minute / 10 * 10;
                let last = std::mem::replace(&mut item.borrow_mut().clock.last_use, now);
                if last != now && last > -1 {
                    use_once(t, item)?;
                }
            } else if switch {
                // Put away, it goes out.
                call_or(t, &v, "setActivated", &[Value::Bool(false)], Value::Nil)?;
                call_or(t, &v, "playDeactivateSound", &[], Value::Nil)?;
            }
        }
        if unequipped && uses > 0 && (on || !switch) && ticks > 0.0 {
            item.borrow_mut().clock.ticks += self.by;
            loop {
                {
                    let mut i = item.borrow_mut();
                    if i.clock.ticks < ticks {
                        break;
                    }
                    i.clock.ticks -= ticks;
                    if i.uses <= 0 {
                        continue;
                    }
                }
                use_once(t, item)?;
            }
        }
        // Spent by somebody else.
        let left = {
            let i = item.borrow();
            i.uses <= 0 && (i.get_replace_on_deplete().is_some() || !i.is_keep_on_deplete())
        };
        if left && container_of(item).is_some() {
            use_once(t, item)?;
        }
        Ok(())
    }

    /// `updateTowelWetness()`: a dry towel left out in the rain.
    fn soak(&mut self, t: &mut Thread, item: &ItemRef) -> LuaResult<()> {
        let wetter = self.rain > 0.0 && is_towel(item, false) && out_in_the_open(t, item)?;
        if !wetter {
            item.borrow_mut().clock.wetness = 0.0;
            return Ok(());
        }
        let left = {
            let mut i = item.borrow_mut();
            let one = i.instance_use_delta();
            i.clock.wetness += 0.5 * self.rain / 1000.0 * self.by;
            let gone = (i.clock.wetness / one) as i32;
            i.clock.wetness -= gone as f32 * one;
            (i.uses - gone).max(0)
        };
        if left != item.borrow().uses {
            crate::bind_items::as_loot::set_uses(item, left);
        }
        if left <= 0 {
            let wet = item.borrow().get_replace_on_deplete_full_type();
            if let Some(wet) = wet.map(|w| try_create_item(&w, 1.0)).transpose()?.flatten() {
                swap_on_floor(t, item, &wet)?;
            }
        }
        Ok(())
    }

    fn drainable_done(&mut self, t: &mut Thread, item: &ItemRef) -> LuaResult<Then> {
        let heat = item.borrow().drainable_heat.unwrap_or(1.0);
        if let Some(bag) = container_of(item) {
            let (around, changing) = self.heat_of(t, &bag)?;
            let fire = bag.borrow().kind == "campfire" || instance_of(&bags::parent(&bag), BARBECUE);
            if heat != around || changing || fire {
                return Ok(Then::Stays);
            }
        } else if on_floor(item).is_some() && heat != 1.0 {
            return Ok(Then::Stays);
        }
        let soaks = is_towel(item, false) && out_in_the_open(t, item)?;
        Ok(if soaks { Then::Stays } else { Then::Done })
    }

    // ---- everything else ----

    /// `InventoryItem.update()`: whether another item took its place.
    fn base(&mut self, t: &mut Thread, item: &ItemRef) -> LuaResult<bool> {
        if crate::live_objects::is_wet(&item.borrow()) {
            let dry = {
                let mut i = item.borrow_mut();
                i.wet_cooldown -= self.by;
                i.wet_cooldown <= 0.0
            };
            if dry && dries(t, item)? {
                return Ok(true);
            }
        }
        let fluid = has_fluid(item);
        if fluid {
            if let Some(outer) = outermost_container_of(item) {
                self.boil(t, item, &outer)?;
            }
        }
        let heat = item.borrow().item_heat;
        if heat != 1.0 && (container_of(item).is_none() || on_floor(item).is_some()) {
            item.borrow_mut().item_heat = settle(heat, self.by);
        }
        if self.rain > 0.0 && is_towel(item, true) && out_in_the_open(t, item)? {
            item.borrow_mut().wet_cooldown += self.rain * 4.0 * self.by;
        }
        if matches!(item.borrow().kind, ItemKind::Weapon(_)) {
            self.weapon_lamp(item);
        }
        Ok(false)
    }

    /// What holds a fluid takes the heat of the fire, and boils.
    fn boil(&mut self, t: &mut Thread, item: &ItemRef, outer: &ContainerRef) -> LuaResult<()> {
        let around = self.heat_of(t, outer)?.0;
        let mut heat = item.borrow().item_heat;
        if around == 1.0 && heat < 1.0 {
            heat = (heat + 0.001 * self.by).min(around);
        }
        if heat > around {
            heat = (heat - 0.001 * self.by).max(around.max(0.2));
        }
        if heat < around {
            let cooks = {
                let i = item.borrow();
                i.has_tag("base:cookable") || i.has_tag("base:cookablemicrowave") && outer.borrow().kind == "microwave"
            };
            if cooks {
                heat = (heat + around / 1000.0 * self.by).min(around.min(3.0));
            }
        }
        if heat != item.borrow().item_heat {
            item.borrow_mut().item_heat = heat;
        }
        if heat <= COOKS {
            return Ok(());
        }
        let liquid = call_or(t, &item_value(item), "getFluidContainer", &[], Value::Nil)?;
        if liquid.is_nil() || call_or(t, &liquid, "isEmpty", &[], Value::Bool(true))?.truthy() {
            return Ok(());
        }
        let fluid = |t: &Thread, name: &str| static_field(t, "Fluid", name);
        let holds = |t: &mut Thread, name: &str| -> LuaResult<bool> {
            let f = fluid(t, name);
            Ok(!f.is_nil() && call_or(t, &liquid, "contains", &[f], Value::Nil)?.truthy())
        };
        if holds(t, "TaintedWater")? {
            let bad = fluid(t, "TaintedWater");
            let old = call_or(t, &liquid, "getSpecificFluidAmount", &[bad.clone()], Value::Num(0.0))?;
            let old = old.as_num().unwrap_or(0.0);
            let boiled = old.min(f64::from(0.01 * self.by));
            call_or(t, &liquid, "adjustSpecificFluidAmount", &[bad, Value::Num(old - boiled)], Value::Nil)?;
            let good = fluid(t, "Water");
            call_or(t, &liquid, "addFluid", &[good, Value::Num(boiled)], Value::Nil)?;
        }
        if holds(t, "Petrol")? {
            call_or(t, &liquid, "removeFluid", &[], Value::Nil)?;
            if let Some(bag) = container_of(item) {
                if !is_open_fire(t, &bag)? {
                    catch_fire(t, &bag)?;
                }
            }
        }
        Ok(())
    }

    fn base_done(&mut self, t: &mut Thread, item: &ItemRef) -> LuaResult<Then> {
        let (heat, wet) = {
            let i = item.borrow();
            (i.item_heat, crate::live_objects::is_wet(&i))
        };
        if wet {
            return Ok(Then::Stays);
        }
        if on_floor(item).is_some() {
            return Ok(if heat != 1.0 { Then::Stays } else { Then::Done });
        }
        if let (true, Some(bag)) = (has_fluid(item), container_of(item)) {
            let (around, changing) = self.heat_of(t, &bag)?;
            if heat != 1.0 || heat != around || changing {
                return Ok(Then::Stays);
            }
        }
        Ok(Then::Done)
    }

    /// The lamp on a gun has a battery of its own (`WeaponPart.update()`),
    /// and the gun shines as long as it does.
    pub fn weapon_lamp(&self, item: &ItemRef) {
        let Ok(mut i) = item.try_borrow_mut() else { return };
        let now = self.minute / 10 * 10;
        let ItemKind::Weapon(w) = &mut i.kind else { return };
        let mut shines = None;
        for part in &mut w.attachments {
            if part.activated {
                if part.uses <= 0 {
                    part.activated = false;
                } else {
                    let last = std::mem::replace(&mut part.clock.last_use, now);
                    if last != now && last > -1 {
                        part.uses -= 1;
                    }
                }
            }
            if part.is_torch_cone() && shines.is_none() {
                shines = Some(part.activated);
            }
        }
        if let Some(on) = shines {
            i.activated = on;
        }
    }
}

/// A step from `heat` to `around`, never past it nor out of the scale.
fn towards(heat: f32, around: f32, by: f32) -> f32 {
    let mut heat = heat;
    if heat > around {
        heat = (heat - 0.001 * by).max(around.max(0.2));
    }
    if heat < around {
        heat = (heat + around / 1000.0 * by).min(around.min(3.0));
    }
    heat
}

/// A step towards how warm things are lying about.
fn settle(heat: f32, by: f32) -> f32 {
    if heat > 1.0 { (heat - 0.001 * by).max(1.0) } else { (heat + 0.001 * by).min(1.0) }
}

/// `Clothing.update()`: what shines or sounds stops when it is taken off.
fn clothing(t: &mut Thread, item: &ItemRef) -> LuaResult<Then> {
    let switch = {
        let i = item.borrow();
        i.is_activated() || i.can_be_activated()
    };
    if !switch {
        return Ok(Then::Done);
    }
    let v = item_value(item);
    let who = container_of(item).map_or(Value::Nil, |c| bags::parent(&c));
    let worn = is_character(&who) && call_or(t, &who, "isEquippedClothing", &[v.clone()], Value::Nil)?.truthy();
    if !worn && item.borrow().is_activated() {
        call_or(t, &v, "setActivated", &[Value::Bool(false)], Value::Nil)?;
    }
    Ok(if worn { Then::Stays } else { Then::Done })
}

fn has_fluid(item: &ItemRef) -> bool {
    item.borrow().get_fluid_ref().is_ok_and(|f| f.is_some())
}

/// A towel or a dishcloth, wet or dry.
fn is_towel(item: &ItemRef, wet: bool) -> bool {
    let i = item.borrow();
    if wet {
        matches!(i.type_.as_str(), "BathTowelWet" | "DishClothWet")
    } else {
        matches!(i.type_.as_str(), "BathTowel" | "DishCloth")
    }
}

pub(super) fn on_floor(item: &ItemRef) -> Option<(i32, i32, i32)> {
    crate::bind_world_object::world_item_square(item)
}

fn out_in_the_open(t: &mut Thread, item: &ItemRef) -> LuaResult<bool> {
    let Some((x, y, z)) = on_floor(item) else { return Ok(false) };
    let square = crate::bind_world::square_value(x, y, z);
    Ok(call_or(t, &square, "isOutside", &[], Value::Nil)?.truthy())
}

/// The wet cloth is a dry one again.
fn dries(t: &mut Thread, item: &ItemRef) -> LuaResult<bool> {
    let Some(kind) = script(item, |s| s.item_when_dry.clone()).flatten() else { return Ok(false) };
    let Some(dry) = try_create_item(&kind, 1.0)? else { return Ok(false) };
    crate::bind_items::initialise_item(t, &dry);
    dry.borrow_mut().favorite = item.borrow().favorite;
    if on_floor(item).is_some() {
        swap_on_floor(t, item, &dry)?;
    } else if let Some(bag) = container_of(item) {
        bags::add_item(t, &bag, Some(dry))?;
        bags::remove(t, &bag, item)?;
    }
    fire_event(t, "OnContainerUpdate", &[]);
    Ok(true)
}

/// `IsoWorldInventoryObject.swapItem(item)`: `new` lies where `old` did.
pub(super) fn swap_on_floor(t: &mut Thread, old: &ItemRef, new: &ItemRef) -> LuaResult<()> {
    let Some(square) = on_floor(old) else { return Ok(()) };
    let object = crate::bind_world_object::get_world_item(old)?;
    let (x, y, z) = crate::bind_world_object::floor_offsets(old).unwrap_or((0.5, 0.5, 0.0));
    {
        let (old, mut new) = (old.borrow(), new.borrow_mut());
        new.world_scale = old.world_scale;
        new.world_x_rotation = old.world_x_rotation;
        new.world_y_rotation = old.world_y_rotation;
        new.world_z_rotation = old.world_z_rotation;
    }
    leaves_floor(t, old, &object)?;
    crate::world_actions::place(square, new, x, y, z)?;
    fire_event(t, "OnContainerUpdate", &[]);
    Ok(())
}

pub(super) fn leaves_floor(t: &mut Thread, item: &ItemRef, object: &Value) -> LuaResult<()> {
    call_or(t, object, "removeFromWorld", &[], Value::Nil)?;
    call_or(t, object, "removeFromSquare", &[], Value::Nil)?;
    pz_inventory::world_item::set_world_item_ref(item, None).map_err(crate::bind_world_object::host_error)
}

/// Whether a player carries `item`.
pub(super) fn is_on_somebody(item: &ItemRef) -> bool {
    outermost_container_of(item).is_some_and(|c| is_player(&bags::parent(&c)))
}

/// A campfire or a fireplace: what falls in it does no harm.
pub(super) fn is_open_fire(t: &mut Thread, bag: &ContainerRef) -> LuaResult<bool> {
    let p = bags::parent(bag);
    if instance_of(&p, FIREPLACE) {
        return Ok(true);
    }
    Ok(call_or(t, &p, "getName", &[], Value::Nil)?.as_str().is_some_and(|n| n == "Campfire"))
}

/// Whether it had a square to burn.
pub(super) fn catch_fire(t: &mut Thread, bag: &ContainerRef) -> LuaResult<bool> {
    let Some(at) = crate::bind_world::square_coords(&bags::source_grid(bag)) else { return Ok(false) };
    crate::bind_fire::light(t, at, 500_000)?;
    Ok(true)
}

/// What a player has on them that burns by itself (`recursiveItemUpdater`),
/// the lamps on their guns, and what all of it sounds like.
pub(super) fn has_on_them(turn: &mut Turn, t: &mut Thread, n: i32, me: &Value) -> LuaResult<()> {
    let bag = call_or(t, me, "getInventory", &[], Value::Nil)?;
    let mut lit = Vec::new();
    if let Some(bag) = crate::bind_item_container::container_of_value(&bag) {
        carried(turn, t, &bag, &mut lit)?;
    }
    super::sizzle::lamps(t, n, me, &lit)
}

fn carried(turn: &mut Turn, t: &mut Thread, bag: &ContainerRef, lit: &mut Vec<(i32, String)>) -> LuaResult<()> {
    let mut busy = Vec::new();
    for item in &bag.borrow().items {
        let Ok(i) = item.try_borrow() else { continue };
        let inside = pz_inventory::shared::inventory_of(&i);
        if i.template.class == ItemClass::Drainable || i.activated || inside.is_some() {
            busy.push((item.clone(), inside));
        }
    }
    for (item, inside) in busy {
        if let Some(inside) = inside {
            carried(turn, t, &inside, lit)?;
        }
        let (class, on) = {
            let i = item.borrow();
            (i.template.class, i.activated)
        };
        match class {
            ItemClass::Weapon => turn.weapon_lamp(&item),
            ItemClass::Drainable => {
                let bag = container_of(&item);
                turn.burn(t, &item, bag.as_ref())?;
            }
            _ => (),
        }
        if !on {
            continue;
        }
        let Some(sound) = script(&item, |s| s.sound_by_id("EquippedAndActivated").map(str::to_string)).flatten() else {
            continue;
        };
        let v = item_value(&item);
        if class == ItemClass::Drainable && item.borrow().uses <= 0 {
            call_or(t, &v, "setActivated", &[Value::Bool(false)], Value::Nil)?;
        } else if call_or(t, &v, "isEquipped", &[], Value::Nil)?.truthy() {
            lit.push((item.borrow().id, sound));
        }
    }
    Ok(())
}

pub(super) fn is_character(v: &Value) -> bool {
    instance_of(v, CHARACTER)
}
