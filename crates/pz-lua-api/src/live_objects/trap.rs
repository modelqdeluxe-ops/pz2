//! Bombs, smoke and noise makers: what is placed or thrown, its countdown,
//! the sensor, the remote control and what happens when it goes off
//! (`IsoTrap`).

use super::*;
use crate::bind_character_sim::{character_value, chr_from_value, LuaGameCharacter, LuaGameCharacterRef};
use crate::bind_items::{item_arg_value, item_value};
use crate::bind_world_object::object_from_value;
use crate::expose::{bool_arg, expose_class, int_arg};
use crate::shared_world::{is_guest, Blast};
use pz_characters::character::{CharacterKind, GameCharacter};
use pz_inventory::shared::ItemRef;
use pz_inventory::InventoryItem;
use pz_kahlua::NativeCall;
use pz_scripts::objects::items::Item;
use pz_world::los::{line_clear, TestResults};
use pz_world::objects::{IsoObject, IsoTrap};
use pz_world::save::items::ItemBlob;
use pz_world::square::VisionEnv;

const TRAP: &str = "zombie.iso.objects.IsoTrap";
/// Squares a blast, a fire or a smoke reaches at most.
const FARTHEST: i32 = 15;
const BODY_PARTS: usize = 17;

#[derive(Default)]
pub(super) struct State {
    /// Whose it is.
    by: Option<Weak<RefCell<LuaGameCharacter>>>,
    /// The item, for drawing it.
    item: Option<ItemRef>,
    /// Seconds of the countdown not counted yet.
    second: f32,
    /// Seconds since the sensor looked.
    looked: f32,
    last_noise: f32,
}

pub(super) fn trap<R>(object: &IsoObjectRef, f: impl FnOnce(&mut IsoTrap) -> R) -> LuaResult<R> {
    let mut body = object.try_borrow_mut().map_err(|_| borrowed("IsoTrap"))?;
    match &mut body.kind {
        ObjectKind::Trap(tr) => Ok(f(tr)),
        _ => Err(pz_kahlua::LuaError::runtime("expected IsoTrap")),
    }
}

/// What the weapon's script says; `None` for an item without one.
pub(super) fn script<R>(item: &InventoryItem, f: impl FnOnce(&Item) -> R) -> Option<R> {
    let script = item.template.script.as_ref()?;
    let script = script.0.try_borrow().ok()?;
    Some(f(&script))
}

fn weapon(tr: &IsoTrap) -> Option<&InventoryItem> {
    match &tr.weapon {
        Some(ItemBlob::Item(i)) => Some(i),
        _ => None,
    }
}

/// `HandWeapon.isInstantExplosion()`: nothing to wait for.
fn instant(item: &InventoryItem) -> bool {
    let sensor = match &item.kind {
        pz_inventory::item::ItemKind::Weapon(w) => w.explosion_timer <= 0 && w.sensor_range <= 0,
        _ => script(item, |s| s.explosion_timer <= 0 && s.sensor_range <= 0).unwrap_or(true),
    };
    sensor && item.remote_control_id == -1 && !item.can_be_remote
}

fn reused(item: &InventoryItem) -> bool {
    script(item, |s| s.can_be_reused).unwrap_or(false)
}

/// `new IsoTrap(attacker, weapon, cell, square)`.
fn make(item: Option<&InventoryItem>, by: Option<&LuaGameCharacterRef>, at: Option<(i32, i32, i32)>) -> LuaResult<IsoObjectRef> {
    let mut tr = IsoTrap {
        sensor_range: 0,
        fire_starting_chance: 0,
        fire_starting_energy: 0,
        fire_range: 0,
        explosion_power: 0,
        explosion_range: 0,
        explosion_duration: 0,
        explosion_start_time: 0.0,
        smoke_range: 0,
        noise_range: 0,
        noise_duration: 0,
        noise_start_time: 0.0,
        extra_damage: 0.0,
        remote_control_id: -1,
        timer_before_explosion: 0,
        count_down_sound: String::new(),
        explosion_sound: String::new(),
        weapon: None,
    };
    let mut sprite = None;
    if let Some(item) = item {
        script(item, |s| {
            tr.sensor_range = s.sensor_range;
            tr.fire_starting_chance = s.fire_starting_chance;
            tr.fire_starting_energy = s.fire_starting_energy;
            tr.fire_range = s.fire_range;
            tr.explosion_power = s.explosion_power;
            tr.explosion_range = s.explosion_range;
            tr.explosion_duration = s.explosion_duration;
            tr.smoke_range = s.smoke_range;
            tr.noise_range = s.noise_range;
            tr.noise_duration = s.noise_duration;
            tr.extra_damage = s.extra_damage;
            tr.timer_before_explosion = s.explosion_timer;
            tr.count_down_sound = s.count_down_sound.clone().unwrap_or_default();
            tr.explosion_sound = s.explosion_sound.clone().unwrap_or_default();
            sprite = s.placed_sprite.clone().filter(|p| !p.is_empty());
        });
        if let pz_inventory::item::ItemKind::Weapon(w) = &item.kind {
            tr.sensor_range = w.sensor_range;
            tr.timer_before_explosion = w.explosion_timer;
        }
        tr.remote_control_id = item.remote_control_id;
        tr.weapon = Some(ItemBlob::Item(Box::new(item.clone())));
    }
    let mut body = IsoObject::new(0, ObjectKind::Trap(Box::new(tr)), None);
    if let Some(name) = sprite {
        if let Ok(s) = crate::bind_world_object::construction::named_sprite(&name) {
            body.sprite = s;
        }
    }
    if let Some((x, y, z)) = at {
        let square = crate::bind_world::look_at_world(|w| w.cell.as_ref()?.get_grid_square(x, y, z));
        if let Some(square) = square {
            body.replace_square(Some(&square), &mut pz_entity::RetiredComponents::new());
        }
    }
    let object = pz_world::ObjectSlot::new(body).owner_slot().clone();
    // A handle of its own keeps it alive until it is on the map.
    object_value(&object)?;
    live(&object, |l| l.trap.by = by.map(Rc::downgrade));
    Ok(object)
}

/// The item of a trap, to draw it.
pub fn item(object: &IsoObjectRef) -> Option<ItemRef> {
    if let Some(item) = live(object, |l| l.trap.item.clone()) {
        return Some(item);
    }
    let copy = match &object.try_borrow().ok()?.kind {
        ObjectKind::Trap(tr) => weapon(tr)?.clone(),
        _ => return None,
    };
    let item: ItemRef = Rc::new(RefCell::new(copy));
    live(object, |l| l.trap.item = Some(item.clone()));
    Some(item)
}

fn on_map(object: &IsoObjectRef) -> bool {
    let Some((x, y, z)) = place(object) else { return false };
    crate::bind_world::look_at_world(|w| {
        let square = w.cell.as_ref()?.get_grid_square(x, y, z)?;
        let square = square.try_borrow().ok()?;
        Some(square.objects.iter().any(|o| Rc::ptr_eq(&o.ref_handle(), object)))
    }) == Some(true)
}

/// How long a minute of a bomb is in hours: it is told for days of an hour.
fn minute() -> f32 {
    let day = crate::bind_sandbox::with_current(|sb| sb.day_length_minutes()).unwrap_or(60).max(1);
    1.0 / 60.0 * (60.0 / day as f32)
}

/// Seconds of this frame, at the speed the game runs.
fn seconds() -> f32 {
    multiplier() / 48.0
}

pub(super) fn update(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    count_down(t, this, object)?;
    if smoulder(t, this, object)? {
        return Ok(());
    }
    watch(t, this, object)?;
    ring(t, this, object)
}

fn count_down(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    if trap(object, |tr| tr.timer_before_explosion)? <= 0 {
        return Ok(());
    }
    let ticks = live(object, |l| {
        l.trap.second += seconds();
        let whole = l.trap.second.floor();
        l.trap.second -= whole;
        whole as i32
    });
    for _ in 0..ticks {
        let left = trap(object, |tr| {
            tr.timer_before_explosion -= 1;
            tr.timer_before_explosion
        })?;
        if left <= 0 {
            // One with a sensor starts to watch.
            if !is_guest() && trap(object, |tr| tr.sensor_range)? <= 0 {
                explode(t, this, object)?;
            }
            return Ok(());
        }
        let sound_name = trap(object, |tr| {
            let ticking = weapon(tr).is_some_and(|w| w.get_type().ends_with("Triggered"));
            ticking.then(|| match tr.count_down_sound.trim() {
                "" if left == 1 => "TrapTimerExpired".to_string(),
                "" => "TrapTimerLoop".to_string(),
                own => own.to_string(),
            })
        })?;
        if let Some(name) = sound_name {
            sound(object, &name);
        }
    }
    Ok(())
}

/// One that lasts. True when it has just ended.
fn smoulder(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<bool> {
    let now = hours();
    let (since, lasts, smoke) = trap(object, |tr| {
        if tr.explosion_duration > 0 && tr.explosion_start_time > 0.0 {
            tr.explosion_start_time = tr.explosion_start_time.min(now);
        }
        (tr.explosion_start_time, tr.explosion_duration, tr.smoke_range)
    })?;
    if lasts <= 0 || since <= 0.0 {
        return Ok(false);
    }
    if now - since > lasts as f32 * minute() {
        trap(object, |tr| tr.explosion_start_time = 0.0)?;
        silence(object);
        if !is_guest() {
            remove(t, this, object)?;
        }
        return Ok(true);
    }
    if smoke > 0 {
        let Some(at) = place(object) else { return Ok(false) };
        for square in reach(at, smoke) {
            crate::bind_fire::keep_smoke(square);
        }
        hide(t, at, smoke, true)?;
    }
    Ok(false)
}

/// The sensor, once a second.
fn watch(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let (range, counting, going) = trap(object, |tr| {
        (tr.sensor_range, tr.timer_before_explosion > 0, tr.explosion_duration > 0 && tr.explosion_start_time > 0.0)
    })?;
    if range <= 0 || counting || going || is_guest() {
        return Ok(());
    }
    let due = live(object, |l| {
        l.trap.looked += seconds();
        let due = l.trap.looked >= 1.0;
        if due {
            l.trap.looked = 0.0;
        }
        due
    });
    let Some(at) = place(object).filter(|_| due) else { return Ok(()) };
    for chr in around(at, range as f32) {
        if !truthy(t, &chr, "isInvisible")? {
            return explode(t, this, object);
        }
    }
    let (cx, cy) = (at.0 as f32 + 0.5, at.1 as f32 + 0.5);
    for car in crate::bind_process_items::argument_values(&crate::bind_vehicle_manager::vehicle_list()) {
        let (x, y, z) = (number(t, &car, "getX")?, number(t, &car, "getY")?, number(t, &car, "getZ")?);
        let near = (x - cx).powi(2) + (y - cy).powi(2) <= (range * range) as f32;
        if near && z.floor() as i32 == at.2 && sees(at, (x.floor() as i32, y.floor() as i32, at.2)) {
            return explode(t, this, object);
        }
    }
    Ok(())
}

/// The sound of a noise maker, and who hears it.
fn ring(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let now = hours();
    let (since, lasts, name, radius) = trap(object, |tr| {
        if tr.noise_start_time > 0.0 {
            tr.noise_start_time = tr.noise_start_time.min(now);
        }
        (tr.noise_start_time, tr.noise_duration, tr.explosion_sound.clone(), tr.noise_range)
    })?;
    if since <= 0.0 {
        return Ok(());
    }
    if now - since > lasts as f32 * minute() {
        trap(object, |tr| tr.noise_start_time = 0.0)?;
        silence(object);
        return Ok(());
    }
    if !name.trim().is_empty() {
        sound_on(object, &name);
    }
    let due = live(object, |l| {
        l.trap.last_noise = l.trap.last_noise.min(now);
        let due = now - l.trap.last_noise > minute();
        if due {
            l.trap.last_noise = now;
        }
        due
    });
    if let Some(at) = place(object).filter(|_| due && !is_guest()) {
        noise(t, this, at, radius, 1, true, true)?;
    }
    Ok(())
}

// ---- what it reaches ----

fn sees(from: (i32, i32, i32), to: (i32, i32, i32)) -> bool {
    clear(from, to).unwrap_or(false)
}

fn clear(from: (i32, i32, i32), to: (i32, i32, i32)) -> Option<bool> {
    if from == to {
        return Some(true);
    }
    let sprites = crate::bind_sprites::manager().ok()?;
    let sprites = sprites.try_borrow().ok()?;
    crate::bind_world::look_at_world(|w| {
        let env = VisionEnv::new(w.cell.as_ref()?, &sprites, &pz_world::square::NoSquareHooks);
        let r = line_clear(&env, from.0, from.1, from.2, to.0, to.1, to.2, false);
        Some(!matches!(r, TestResults::Blocked | TestResults::ClearThroughClosedDoor))
    })
}

/// The squares of the circle that are in sight of its middle.
fn reach(at: (i32, i32, i32), radius: i32) -> Vec<(i32, i32, i32)> {
    let radius = radius.min(FARTHEST);
    let mut out = Vec::new();
    for dx in -radius..=radius {
        for dy in -radius..=radius {
            let to = (at.0 + dx, at.1 + dy, at.2);
            if dx * dx + dy * dy <= radius * radius && sees(at, to) {
                out.push(to);
            }
        }
    }
    out
}

/// Everybody on foot within `radius` of the middle of the square, on its
/// level and in sight of it.
fn around(at: (i32, i32, i32), radius: f32) -> Vec<Value> {
    let (cx, cy) = (at.0 as f32 + 0.5, at.1 as f32 + 0.5);
    let near = |c: &LuaGameCharacter| {
        c.vars.z.floor() as i32 == at.2
            && (c.vars.x - cx).powi(2) + (c.vars.y - cy).powi(2) <= radius * radius
            && !c.is_dead()
    };
    let mut found = crate::zombies_at_hand::which(near);
    let tame = (0..4)
        .flat_map(|i| [crate::bind_players::player(i), crate::bind_players::other(i)])
        .flatten()
        .chain(crate::live_animals::current().map(|l| l.list()).unwrap_or_default());
    for chr in tame {
        if chr.try_borrow().is_ok_and(|c| near(&c)) {
            found.push(character_value(&chr));
        }
    }
    found.retain(|v| {
        let at_v = chr_from_value(v).and_then(|c| c.try_borrow().ok().map(|c| (c.vars.x.floor() as i32, c.vars.y.floor() as i32, at.2)));
        at_v.is_some_and(|to| sees(at, to))
    });
    found
}

/// It lives in this copy, and what happens to it is decided here.
fn is_ours(chr: &LuaGameCharacterRef) -> bool {
    chr.try_borrow().is_ok_and(|c| !c.is_puppet() && !c.player.elsewhere)
}

/// In the smoke the zombies lose who they were after. `lasting`: only those
/// that are where there is smoke.
fn hide(t: &mut Thread, at: (i32, i32, i32), radius: i32, lasting: bool) -> LuaResult<()> {
    for chr in around(at, radius.min(FARTHEST) as f32) {
        let Some(c) = chr_from_value(&chr).filter(is_ours) else { continue };
        let after = {
            let c = c.borrow();
            let at = (c.vars.x.floor() as i32, c.vars.y.floor() as i32, c.vars.z.floor() as i32);
            c.is_zombie() && c.vars.target.is_some() && (!lasting || crate::bind_fire::smokes(at))
        };
        if after {
            crate::bind_states::with_state_of(t, &chr, |chr, cx| {
                chr.vars.target = None;
                chr.change_state(Some(pz_characters::character::states::zombie::idle()), cx);
            })?;
        }
    }
    Ok(())
}

// ---- it goes off ----

fn remove(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    if on_map(object) {
        let square = square_of(object);
        call_or(t, &square, "transmitRemoveItemFromSquare", &[this.clone()], Value::Nil)?;
    }
    Ok(())
}

/// `triggerExplosion()`.
pub(super) fn explode(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let Some(at) = place(object) else { return Ok(()) };
    let lies = on_map(object);
    tell(object, at, lies)?;
    if lies && is_guest() {
        return Ok(());
    }
    let square = square_of(object);
    crate::bind_character_sim::fire_event(t, "OnThrowableExplode", &[this.clone(), square]);
    let tr = trap(object, |tr| {
        tr.timer_before_explosion = 0;
        tr.clone()
    })?;
    play(object, &tr);
    if tr.noise_range > 0 {
        noise(t, this, at, tr.noise_range, 1, false, false)?;
    } else if !tr.explosion_sound.is_empty() {
        noise(t, this, at, 50, 1, false, false)?;
    }
    let lights = || pz_core::random::next(100) < tr.fire_starting_chance;
    if tr.explosion_range > 0 {
        blast_there(t, object, &tr, at)?;
        for square in reach(at, tr.explosion_range) {
            if tr.explosion_power > 0 && lights() {
                crate::bind_fire::burn_later(square);
            }
            if lights() {
                crate::bind_fire::light(t, square, tr.fire_starting_energy)?;
            }
        }
    }
    if tr.fire_range > 0 {
        for square in reach(at, tr.fire_range) {
            if lights() {
                crate::bind_fire::light(t, square, tr.fire_starting_energy)?;
            }
        }
    }
    if tr.smoke_range > 0 {
        for square in reach(at, tr.smoke_range) {
            if lights() {
                crate::bind_fire::smoke(t, square, tr.fire_starting_energy, 0)?;
            }
        }
        hide(t, at, tr.smoke_range, false)?;
    }
    if tr.explosion_duration > 0 {
        trap(object, |tr| {
            if tr.explosion_start_time == 0.0 {
                tr.explosion_start_time = hours();
            }
        })?;
    } else if !weapon(&tr).is_some_and(reused) {
        remove(t, this, object)?;
    }
    Ok(())
}

/// The other copies are told. What lies on the map goes off when the one
/// whose world it is says so.
fn tell(object: &IsoObjectRef, at: (i32, i32, i32), lies: bool) -> LuaResult<()> {
    let Some(item) = trap(object, |tr| weapon(tr).map(|w| w.get_full_type()))? else { return Ok(()) };
    let by = live(object, |l| l.trap.by.as_ref().and_then(Weak::upgrade));
    let is_theirs = |i: usize, of: fn(usize) -> Option<LuaGameCharacterRef>| of(i).zip(by.as_ref()).is_some_and(|(p, b)| Rc::ptr_eq(&p, b));
    let by = (0..4usize).find(|i| is_theirs(*i, crate::bind_players::player) || is_theirs(*i, crate::bind_players::other));
    crate::shared_world::blasts(Blast { at, item, lies, by: by.map(|i| i as u8) });
    Ok(())
}

/// What is on the map there and goes by that type.
fn lying(blast: &Blast) -> Option<IsoObjectRef> {
    let (x, y, z) = blast.at;
    crate::bind_world::look_at_world(|w| {
        let square = w.cell.as_ref()?.get_grid_square(x, y, z)?;
        let square = square.try_borrow().ok()?;
        let is_it = |o: &IsoObjectRef| {
            o.try_borrow().is_ok_and(|o| matches!(&o.kind, ObjectKind::Trap(tr) if weapon(tr).is_some_and(|w| w.get_full_type() == blast.item)))
        };
        square.objects.iter().map(|o| o.ref_handle()).find(is_it)
    })
}

/// Another copy asks for what lies there to go off. False when it is not
/// there (yet).
pub fn set_off(t: &mut Thread, blast: &Blast) -> LuaResult<bool> {
    let Some(object) = lying(blast) else { return Ok(false) };
    let this = object_value(&object)?;
    explode(t, &this, &object)?;
    Ok(true)
}

/// It has gone off in another copy: it is heard, and takes those that live
/// in this one. The fires and what is broken come with the squares.
pub fn has_gone_off(t: &mut Thread, blast: &Blast) -> LuaResult<()> {
    let lies = lying(blast).filter(|_| blast.lies);
    let object = match lies {
        Some(object) => object,
        None => {
            let Some(item) = crate::bind_items::create_item(&blast.item, 1.0) else { return Ok(()) };
            let copy = item.borrow().clone();
            let by = blast.by.and_then(|i| {
                crate::bind_players::player(i.into()).or_else(|| crate::bind_players::other(i.into()))
            });
            make(Some(&copy), by.as_ref(), Some(blast.at))?
        }
    };
    let tr = trap(&object, |tr| {
        tr.timer_before_explosion = 0;
        if tr.explosion_duration > 0 && blast.lies {
            tr.explosion_start_time = hours();
        }
        tr.clone()
    })?;
    play(&object, &tr);
    if tr.explosion_range > 0 {
        blast_there(t, &object, &tr, blast.at)?;
    }
    if tr.smoke_range > 0 {
        hide(t, blast.at, tr.smoke_range, false)?;
    }
    Ok(())
}

/// `playExplosionSound()`.
fn play(object: &IsoObjectRef, tr: &IsoTrap) {
    let name = tr.explosion_sound.trim();
    let Some(at) = place(object).filter(|_| !name.is_empty()) else { return };
    if !on_map(object) {
        sound_there(at, name);
        return;
    }
    let lasts = tr.noise_range > 0 && tr.noise_duration > 0 || tr.explosion_duration > 0;
    if tr.noise_range > 0 && tr.noise_duration > 0 {
        let _ = trap(object, |tr| tr.noise_start_time = hours());
    }
    if lasts {
        sound_on(object, name);
    } else {
        // It is gone in this very frame.
        sound_there(at, name);
    }
    if name.eq_ignore_ascii_case("SmokeBombLoop") {
        sound_there(at, "SmokeBombExplode");
    }
}

/// Everyone it catches is hurt and thrown down.
fn blast_there(t: &mut Thread, object: &IsoObjectRef, tr: &IsoTrap, at: (i32, i32, i32)) -> LuaResult<()> {
    let Some(item) = weapon(tr) else { return Ok(()) };
    let by = live(object, |l| l.trap.by.as_ref().and_then(Weak::upgrade));
    let power = tr.explosion_power.clamp(0, 100) as f32 / 20.0;
    for chr in around(at, tr.explosion_range.min(FARTHEST) as f32 + 0.5) {
        if !chr_from_value(&chr).is_some_and(|c| is_ours(&c)) {
            continue;
        }
        let damage = pz_core::random::next_float(power, (power * 2.0).max(power + f32::EPSILON)) + tr.extra_damage;
        let (chance, by) = (tr.fire_starting_chance, by.clone());
        crate::bind_states::with_state_of(t, &chr, |chr, cx| -> LuaResult<()> {
            // Nobody's bomb, or one's own: the blow has no owner.
            let mut owner = by.as_ref().and_then(|b| b.try_borrow_mut().ok());
            let mut nobody;
            let wielder: &mut LuaGameCharacter = match owner.as_deref_mut() {
                Some(o) => o,
                None => {
                    nobody = GameCharacter::new(cx.sm, CharacterKind::Zombie);
                    (nobody.vars.x, nobody.vars.y, nobody.vars.z) = (at.0 as f32 + 0.5, at.1 as f32 + 0.5, at.2 as f32);
                    &mut nobody
                }
            };
            let (shove, floor) = (wielder.vars.do_shove, wielder.vars.aim_at_floor);
            (wielder.vars.do_shove, wielder.vars.aim_at_floor) = (false, false);
            let hurt = chr.hit(item, wielder, damage, false, 1.0, cx);
            (wielder.vars.do_shove, wielder.vars.aim_at_floor) = (shove, floor);
            hurt.map_err(crate::bind_character_sim::script_error)?;
            if chr.is_zombie() {
                chr.vars.hit_reaction = "ShotChest".into();
                chr.vars.knocked_down = true;
            } else if chance > 0 {
                chr.burn_parts(BODY_PARTS, chance, cx.sm, cx.ctx).map_err(crate::bind_character_sim::script_error)?;
            }
            Ok(())
        })??;
    }
    Ok(())
}

/// Something thrown comes down: it goes off or it stays there
/// (`IsoMolotovCocktail.Explode`).
pub(super) fn land(t: &mut Thread, item: &ItemRef, by: Option<&LuaGameCharacterRef>, at: (i32, i32, i32)) -> LuaResult<()> {
    let copy = item.borrow().clone();
    let object = make(Some(&copy), by, Some(at))?;
    let this = object_value(&object)?;
    let now = instant(&copy);
    if !now || reused(&copy) || trap(&object, |tr| tr.explosion_duration)? > 0 {
        put(t, &this, &object)?;
    }
    if now {
        explode(t, &this, &object)?;
    }
    Ok(())
}

fn put(t: &mut Thread, this: &Value, object: &IsoObjectRef) -> LuaResult<()> {
    let square = square_of(object);
    call_or(t, &square, "AddTileObject", &[this.clone()], Value::Nil)?;
    Ok(())
}

// ---- Lua ----

fn receiver(c: &NativeCall<'_>) -> LuaResult<(Value, IsoObjectRef)> {
    let this = c.arg(0);
    let object = object_from_value(&this)
        .ok_or_else(|| pz_kahlua::LuaError::runtime("expected IsoObject receiver"))?
        .object.clone();
    Ok((this, object))
}

pub(super) fn register(t: &mut Thread) {
    let b = expose_class(t, TRAP, None);
    // `(attacker, weapon, cell, square)`, `(weapon, cell, square)`, `(cell)`.
    b.static_fn("new", |c| {
        let all: Vec<Value> = (0..c.nargs()).map(|i| c.arg(i)).collect();
        let item = all.iter().find_map(item_arg_value);
        let by = all.first().and_then(chr_from_value);
        let at = all.last().and_then(crate::bind_world::square_coords);
        let copy = item.map(|i| i.borrow().clone());
        let object = make(copy.as_ref(), by.as_ref(), at)?;
        Ok(c.push(object_value(&object)?))
    });
    b.method("place", |c| {
        let (this, object) = receiver(c)?;
        let Some(now) = trap(&object, |tr| weapon(tr).map(instant))? else { return Ok(0) };
        put(c.thread, &this, &object)?;
        if now {
            explode(c.thread, &this, &object)?;
        }
        Ok(0)
    });
    b.method("triggerExplosion", |c| {
        let (this, object) = receiver(c)?;
        // The old form with a flag: true leaves it to the sensor.
        if !bool_arg(c, 1) {
            explode(c.thread, &this, &object)?;
        }
        Ok(0)
    });
    b.method("playExplosionSound", |c| {
        let (_, object) = receiver(c)?;
        let tr = trap(&object, |tr| tr.clone())?;
        play(&object, &tr);
        Ok(0)
    });
    b.method("isInstantExplosion", |c| {
        let v = trap(&receiver(c)?.1, |tr| weapon(tr).is_some_and(instant))?;
        Ok(c.push(v))
    });
    b.method("shouldPlaceInWorldAfterThrowing", |c| {
        let v = trap(&receiver(c)?.1, |tr| {
            tr.explosion_duration > 0 || !weapon(tr).is_some_and(|w| instant(w) && !reused(w))
        })?;
        Ok(c.push(v))
    });
    b.method("isExploding", |c| {
        let v = trap(&receiver(c)?.1, |tr| tr.explosion_duration > 0 && tr.explosion_start_time > 0.0)?;
        Ok(c.push(v))
    });
    for name in ["getItem", "getHandWeapon"] {
        b.method(name, |c| {
            let v = item(&receiver(c)?.1).map_or(Value::Nil, |i| item_value(&i));
            Ok(c.push(v))
        });
    }
    b.method("getAttacker", |c| {
        let by = live(&receiver(c)?.1, |l| l.trap.by.as_ref().and_then(Weak::upgrade));
        Ok(c.push(by.map_or(Value::Nil, |b| character_value(&b))))
    });
    b.static_fn("triggerRemote", |c| {
        let Some(player) = chr_from_value(&c.arg(0)) else { return Ok(0) };
        let (id, range) = (int_arg(c, 1), int_arg(c, 2).min(FARTHEST));
        if range <= 0 {
            return Ok(0);
        }
        let (px, py, pz) = {
            let p = player.borrow();
            (p.vars.x.floor() as i32, p.vars.y.floor() as i32, p.vars.z.floor() as i32)
        };
        let mut found = Vec::new();
        crate::bind_world::look_at_world(|w| {
            let cell = w.cell.as_ref()?;
            for z in (pz - range / 2).max(-32)..=(pz + range / 2).min(31) {
                for y in py - range..=py + range {
                    for x in px - range..=px + range {
                        let Some(sq) = cell.get_grid_square(x, y, z) else { continue };
                        let Ok(sq) = sq.try_borrow() else { continue };
                        for o in &sq.objects {
                            let Ok(body) = o.try_borrow() else { continue };
                            if matches!(&body.kind, ObjectKind::Trap(tr) if tr.remote_control_id == id) {
                                found.push(o.ref_handle());
                            }
                        }
                    }
                }
            }
            Some(())
        });
        for object in found {
            let this = object_value(&object)?;
            explode(c.thread, &this, &object)?;
        }
        Ok(0)
    });
}
