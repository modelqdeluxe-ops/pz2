//! Washing machines, dryers, and those that are both.

use super::*;
use crate::expose::{bool_arg, expose_class};
use pz_inventory::item::ItemKind;
use pz_world::objects::WasherDryer;

/// A wash or a drying takes an hour and a half.
const MINUTES: i32 = 90;

#[derive(Clone, Copy)]
pub(super) struct Cycle {
    /// Since when it runs.
    start: Option<f32>,
    /// `lastUpdate` of a dryer: it is not saved.
    last: f32,
    /// It came to its end, and was not turned off.
    done: bool,
}

impl Default for Cycle {
    fn default() -> Self {
        Self { start: None, last: -1.0, done: false }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Washer,
    Dryer,
}

impl Part {
    fn container(self) -> &'static str {
        match self { Self::Washer => "clothingwasher", Self::Dryer => "clothingdryer" }
    }
    fn running(self) -> &'static str {
        match self { Self::Washer => "ClothingWasherRunning", Self::Dryer => "ClothingDryerRunning" }
    }
    fn finished(self) -> &'static str {
        match self { Self::Washer => "ClothingWasherFinished", Self::Dryer => "ClothingDryerFinished" }
    }
}

/// The parts of a machine that work now: a combined one does one at a time.
fn parts(object: &IsoObjectRef) -> LuaResult<Vec<Part>> {
    let body = object.try_borrow().map_err(|_| borrowed("washing machine"))?;
    Ok(match &body.kind {
        ObjectKind::ClothingWasher(_) => vec![Part::Washer],
        ObjectKind::ClothingDryer(_) => vec![Part::Dryer],
        ObjectKind::CombinationWasherDryer(b) => vec![if b.dryer_mode { Part::Dryer } else { Part::Washer }],
        ObjectKind::StackedWasherDryer(_) => vec![Part::Washer, Part::Dryer],
        _ => Vec::new(),
    })
}

fn is_on(object: &IsoObjectRef, part: Part) -> LuaResult<bool> {
    let body = object.try_borrow().map_err(|_| borrowed("washing machine"))?;
    Ok(match (&body.kind, part) {
        (ObjectKind::ClothingWasher(w), Part::Washer) => w.activated,
        (ObjectKind::ClothingDryer(d), Part::Dryer) => d.activated,
        (ObjectKind::CombinationWasherDryer(b) | ObjectKind::StackedWasherDryer(b), Part::Washer) => b.washer.activated,
        (ObjectKind::CombinationWasherDryer(b) | ObjectKind::StackedWasherDryer(b), Part::Dryer) => b.dryer.activated,
        _ => false,
    })
}

fn cycle<R>(object: &IsoObjectRef, part: Part, f: impl FnOnce(&mut Cycle) -> R) -> R {
    live(object, |l| f(match part { Part::Washer => &mut l.washer, Part::Dryer => &mut l.dryer }))
}

/// `setActivated(on)`.
fn activate(object: &IsoObjectRef, part: Part, on: bool) -> LuaResult<()> {
    let was = is_on(object, part)?;
    {
        let mut body = object.try_borrow_mut().map_err(|_| borrowed("washing machine"))?;
        match (&mut body.kind, part) {
            (ObjectKind::ClothingWasher(w), Part::Washer) => w.activated = on,
            (ObjectKind::ClothingDryer(d), Part::Dryer) => d.activated = on,
            (ObjectKind::CombinationWasherDryer(b) | ObjectKind::StackedWasherDryer(b), Part::Washer) => b.washer.activated = on,
            (ObjectKind::CombinationWasherDryer(b) | ObjectKind::StackedWasherDryer(b), Part::Dryer) => b.dryer.activated = on,
            _ => {}
        }
    }
    if on || known(object) {
        cycle(object, part, |c| c.start = None);
    }
    if was != on {
        if let Some(at) = place(object) {
            generator::changed_near(at);
        }
    }
    Ok(())
}

/// `lastUpdate` of the washing part is saved with the machine.
fn last(object: &IsoObjectRef, part: Part, set: Option<f32>) -> LuaResult<f32> {
    if part == Part::Dryer {
        return Ok(cycle(object, part, |c| {
            if let Some(v) = set { c.last = v; }
            c.last
        }));
    }
    let mut body = object.try_borrow_mut().map_err(|_| borrowed("washing machine"))?;
    let w = match &mut body.kind {
        ObjectKind::ClothingWasher(w) => w,
        ObjectKind::CombinationWasherDryer(b) | ObjectKind::StackedWasherDryer(b) => &mut b.washer,
        _ => return Ok(-1.0),
    };
    if let Some(v) = set { w.last_update = v; }
    Ok(w.last_update)
}

pub(super) fn update(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let mut busy = false;
    for part in parts(object)? {
        if let Some(c) = container(t, this, part.container())? {
            one(t, this, object, part, &c)?;
        }
        busy |= is_on(object, part)?;
    }
    if !busy && live(object, |l| l.voice.as_ref().map_or(true, |v| v.borrow().is_empty())) {
        LIVE.with(|all| all.borrow_mut().remove(&key(object)));
    }
    Ok(())
}

fn one(t: &mut Thread, this: &Value, object: &IsoObjectRef, part: Part, c: &ContainerRef) -> LuaResult<()> {
    let Some(at) = place(object) else { return Ok(()) };
    if is_on(object, part)? && !crate::bind_item_container::is_powered(t, c)? {
        activate(object, part, false)?;
    }
    if is_on(object, part)? {
        sound_ends(object, part.finished());
        sound_on(object, part.running());
        let radius = if part == Part::Washer && is_noisy(c) { 20 } else { 10 };
        noise(t, this, at, radius, 10, false, true)?;
    } else if is_sounding(object, part.running()) {
        sound_ends(object, part.running());
        if cycle(object, part, |c| std::mem::take(&mut c.done)) {
            sound(object, part.finished());
        }
    }
    let now = hours();
    if is_on(object, part)? {
        let start = cycle(object, part, |c| *c.start.get_or_insert(now));
        if ((now - start) * 60.0) as i32 >= MINUTES {
            cycle(object, part, |c| c.done = true);
            activate(object, part, false)?;
        }
    }
    if part == Part::Washer && is_on(object, part)? && number(t, this, "getFluidAmount")? <= 0.0 {
        activate(object, part, false)?;
    }
    if !is_on(object, part)? {
        last(object, part, Some(-1.0))?;
        return Ok(());
    }
    let before = check_hours(last(object, part, None)?, now);
    let minutes = ((now - before) * 60.0) as i32;
    if minutes < 1 {
        last(object, part, Some(before))?;
        return Ok(());
    }
    last(object, part, Some(now))?;
    match part {
        Part::Washer => {
            call_or(t, this, "useFluid", &[Value::from(minutes)], Value::Nil)?;
            wash(t, c, minutes)
        }
        Part::Dryer => dry(t, c, minutes),
    }
}

/// Shoes, or five kilos of what is not clothes, knock about in it.
fn is_noisy(c: &ContainerRef) -> bool {
    let mut other = 0.0;
    for item in &c.borrow().items {
        let Ok(item) = item.try_borrow() else { continue };
        if matches!(item.kind, ItemKind::Clothing(_) | ItemKind::AlarmClockClothing(..)) {
            let shoes = item.template.body_location.as_ref()
                .is_some_and(|l| l.rsplit(':').next().is_some_and(|l| l.eq_ignore_ascii_case("shoes")));
            if shoes {
                return true;
            }
        } else {
            other += item.actual_weight;
        }
    }
    other >= 5.0
}

fn wash(t: &mut Thread, c: &ContainerRef, minutes: i32) -> LuaResult<()> {
    let items: Vec<_> = c.borrow().items.clone();
    for item in items {
        let value = crate::bind_items::item_value(&item);
        let clothes = matches!(item.borrow().kind, ItemKind::Clothing(_) | ItemKind::AlarmClockClothing(..));
        if clothes {
            crate::bind_items::deeds::washed(&item, minutes as f32 * 2.0 / 100.0);
            call_or(t, &value, "setWetness", &[Value::Num(100.0)], Value::Nil)?;
            continue;
        }
        let clean = call_or(t, &value, "getItemAfterCleaning", &[], Value::Nil)?;
        if let Value::Str(clean) = &clean {
            let data = call_or(t, &value, "getModData", &[], Value::Nil)?;
            if let Value::Table(data) = &data {
                match data.get_str("CleaningProgress").as_num() {
                    None => data.set_str("CleaningProgress", Value::from(minutes * 3)),
                    Some(p) if p >= 100.0 => {
                        crate::bind_item_container::remove(t, c, &item)?;
                        crate::bind_item_container::add_item_type(t, c, clean)?;
                        continue;
                    }
                    Some(p) => data.set_str("CleaningProgress", Value::Num(p + f64::from(minutes * 2))),
                }
            }
        }
        if matches!(item.borrow().kind, ItemKind::Container(_)) {
            let blood = number(t, &value, "getBloodLevel")?;
            if blood > 0.0 {
                let left = (blood - minutes as f32 * 2.0 / 100.0).max(0.0);
                call_or(t, &value, "setBloodLevel", &[Value::Num(f64::from(left))], Value::Nil)?;
            }
        }
    }
    Ok(())
}

fn dry(t: &mut Thread, c: &ContainerRef, minutes: i32) -> LuaResult<()> {
    let items: Vec<_> = c.borrow().items.clone();
    for item in items {
        let value = crate::bind_items::item_value(&item);
        let wetness = number(t, &value, "getWetness")?;
        if wetness > 0.0 {
            let left = (wetness - minutes as f32).max(0.0);
            call_or(t, &value, "setWetness", &[Value::Num(f64::from(left))], Value::Nil)?;
        }
        if !truthy(t, &value, "isWet")? {
            continue;
        }
        let Value::Str(dried) = call_or(t, &value, "getItemWhenDry", &[], Value::Nil)? else { continue };
        let left = number(t, &value, "getWetCooldown")? - minutes as f32 * 250.0;
        call_or(t, &value, "setWetCooldown", &[Value::Num(f64::from(left))], Value::Nil)?;
        if left <= 0.0 {
            crate::bind_item_container::add_item_type(t, c, &dried)?;
            crate::bind_item_container::remove(t, c, &item)?;
            call_or(t, &value, "setWet", &[Value::Bool(false)], Value::Nil)?;
        }
    }
    Ok(())
}

fn receiver(c: &pz_kahlua::NativeCall<'_>) -> LuaResult<(Value, IsoObjectRef)> {
    let this = c.arg(0);
    let object = crate::bind_world_object::object_from_value(&this)
        .ok_or_else(|| pz_kahlua::LuaError::runtime("expected a washing machine"))?
        .object.clone();
    Ok((this, object))
}

/// Whether `held` is the part's own and it is stopped (or, to take out, empty).
fn open(t: &mut Thread, this: &Value, object: &IsoObjectRef, held: &Value, out: bool) -> LuaResult<bool> {
    let Some(held) = container_of_value(held) else { return Ok(false) };
    for part in parts(object)? {
        let Some(own) = container(t, this, part.container())? else { continue };
        if Rc::ptr_eq(&own, &held) {
            return Ok(!is_on(object, part)? || out && held.borrow().items.is_empty());
        }
    }
    Ok(false)
}

/// `setModeWasher()` and `setModeDryer()`.
fn mode(t: &mut Thread, this: &Value, object: &IsoObjectRef, dryer: bool) -> LuaResult<()> {
    let both = |f: &mut dyn FnMut(&mut WasherDryer)| -> LuaResult<()> {
        let mut body = object.try_borrow_mut().map_err(|_| borrowed("IsoCombinationWasherDryer"))?;
        if let ObjectKind::CombinationWasherDryer(b) = &mut body.kind {
            f(b);
        }
        Ok(())
    };
    let mut now = dryer;
    both(&mut |b| now = b.dryer_mode)?;
    if now == dryer {
        return Ok(());
    }
    let (from, to) = if dryer { (Part::Washer, Part::Dryer) } else { (Part::Dryer, Part::Washer) };
    activate(object, from, false)?;
    sound_ends(object, from.running());
    if known(object) {
        cycle(object, from, |c| c.done = false);
    }
    both(&mut |b| b.dryer_mode = dryer)?;
    if let Some(c) = main_container(t, this)? {
        c.borrow_mut().kind = to.container().into();
    }
    crate::bind_character_sim::fire_event(t, "OnContainerUpdate", &[]);
    Ok(())
}

pub(super) fn register(t: &mut Thread) {
    for (name, part) in [("zombie.iso.objects.IsoClothingWasher", Some(Part::Washer)), ("zombie.iso.objects.IsoClothingDryer", Some(Part::Dryer)),
        ("zombie.iso.objects.IsoCombinationWasherDryer", None)] {
        let b = expose_class(t, name, None);
        let of = move |object: &IsoObjectRef| match part {
            Some(p) => Ok(p),
            None => parts(object).map(|p| p.first().copied().unwrap_or(Part::Washer)),
        };
        b.method("setActivated", move |c| {
            let (_, object) = receiver(c)?;
            let on = bool_arg(c, 1);
            activate(&object, of(&object)?, on)?;
            Ok(0)
        });
        b.method("getGeneratorPowerConsumption", move |c| {
            let (_, object) = receiver(c)?;
            let on = is_on(&object, of(&object)?)?;
            Ok(c.push(if on { 0.09 } else { 0.0 }))
        });
    }
    let b = expose_class(t, "zombie.iso.objects.IsoCombinationWasherDryer", None);
    for (name, dryer) in [("setModeWasher", false), ("setModeDryer", true)] {
        b.method(name, move |c| {
            let (this, object) = receiver(c)?;
            mode(c.thread, &this, &object, dryer)?;
            Ok(0)
        });
    }
    let b = expose_class(t, "zombie.iso.objects.IsoStackedWasherDryer", None);
    for (name, part) in [("setWasherActivated", Part::Washer), ("setDryerActivated", Part::Dryer)] {
        b.method(name, move |c| {
            let (_, object) = receiver(c)?;
            let on = bool_arg(c, 1);
            activate(&object, part, on)?;
            Ok(0)
        });
    }
    b.method("getGeneratorPowerConsumption", |c| {
        let (_, object) = receiver(c)?;
        let on = i32::from(is_on(&object, Part::Washer)?) + i32::from(is_on(&object, Part::Dryer)?);
        Ok(c.push(f64::from(on) * 0.9))
    });
    for name in [
        "zombie.iso.objects.IsoClothingWasher",
        "zombie.iso.objects.IsoClothingDryer",
        "zombie.iso.objects.IsoCombinationWasherDryer",
        "zombie.iso.objects.IsoStackedWasherDryer",
    ] {
        let b = expose_class(t, name, None);
        for (method, out) in [("isItemAllowedInContainer", false), ("isRemoveItemAllowedFromContainer", true)] {
            b.method(method, move |c| {
                let (this, object) = receiver(c)?;
                let held = c.arg(1);
                let v = open(c.thread, &this, &object, &held, out)?;
                Ok(c.push(v))
            });
        }
    }
}
