//! The traces wild animals leave (`AnimalTracks`): who looks for them finds
//! some, which are then on the map as an item or a mark on the ground
//! (`IsoAnimalTrack`).
//!
//! The herds leave them where nobody looks
//! ([`pz_characters::pz_animals::population`]); the engine puts the ones
//! around the players in [`crate::live_animals::LiveAnimals::tracks`].

use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use pz_characters::pz_animals::population::TrackRef;
use pz_characters::pz_animals::AnimalTracksType;
use pz_inventory::shared::ItemRef;
use pz_inventory::InventoryItem;
use pz_kahlua::value::LuaObject;
use pz_kahlua::{LuaError, LuaResult, NativeCall, Thread, Value};
use pz_world::objects::{IsoObject, ObjectKind};
use pz_world::save::movers::AnimalTracks;
use pz_world::IsoDirections;

use crate::bind_character_sim::chr_from_value;
use crate::bind_java_util::list_value;
use crate::bind_world_object::{borrowed, construction, object_from_value, object_value, ISO_OBJECT};
use crate::expose::{bool_arg, enum_value, expose_class, global, int_arg, str_arg};
use crate::item_tooltip::chr::{call_or, perk_level};
use crate::item_tooltip::tr;
use crate::live_animals;

const ISO_ANIMAL_TRACK: &str = "zombie.iso.objects.IsoAnimalTrack";
const ANIMAL_TRACKS_CLASS: &str = "zombie.characters.animals.AnimalTracks";

#[derive(Clone)]
struct LuaAnimalTracks(TrackRef);

impl LuaObject for LuaAnimalTracks {
    fn class_name(&self) -> &str {
        ANIMAL_TRACKS_CLASS
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) fn value(track: &TrackRef) -> Value {
    Value::Object(Rc::new(LuaAnimalTracks(track.clone())))
}

/// A track on its own: an item's or an object's.
pub(crate) fn value_of(track: AnimalTracks) -> Value {
    value(&Rc::new(RefCell::new(track)))
}

fn this(c: &NativeCall<'_>) -> LuaResult<TrackRef> {
    let Value::Object(o) = c.arg(0) else { return Err(LuaError::runtime("Expected an AnimalTracks")) };
    let track = o.as_any().downcast_ref::<LuaAnimalTracks>().map(|t| t.0.clone());
    track.ok_or_else(|| LuaError::runtime("Expected an AnimalTracks"))
}

thread_local! {
    /// The item each track is on the floor as.
    static ITEMS: RefCell<Vec<(Weak<RefCell<AnimalTracks>>, Weak<RefCell<InventoryItem>>)>> = const { RefCell::new(Vec::new()) };
}

pub fn reset() {
    ITEMS.with(|i| i.borrow_mut().clear());
}

fn item_of(track: &TrackRef) -> Option<ItemRef> {
    ITEMS.with(|i| i.borrow().iter().find(|(t, _)| t.as_ptr() == Rc::as_ptr(track)).and_then(|(_, i)| i.upgrade()))
}

fn set_item(track: &TrackRef, item: Option<&ItemRef>) {
    ITEMS.with(|i| {
        let mut i = i.borrow_mut();
        i.retain(|(t, i)| i.strong_count() > 0 && t.strong_count() > 0 && t.as_ptr() != Rc::as_ptr(track));
        if let Some(item) = item {
            i.push((Rc::downgrade(track), Rc::downgrade(item)));
        }
    });
}

/// What the definitions say of this kind of track.
fn kind(track: &AnimalTracks) -> Option<AnimalTracksType> {
    let live = live_animals::current()?;
    live.defs.tracks.get(&track.animal_type)?.track_type(&track.track_type).cloned()
}

fn filled(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

/// `getTrackSprite()`.
fn sprite(track: &AnimalTracks) -> Option<String> {
    let kind = kind(track)?;
    match (&kind.sprites, track.dir) {
        (Some(_), Some(dir)) => kind.sprite_for(IsoDirections::ALL[(dir & 7) as usize]).map(str::to_string),
        _ => filled(&kind.sprite).map(str::to_string),
    }
}

/// `getTrackHours()`.
fn hours(track: &AnimalTracks) -> i64 {
    let now = crate::bind_climate::shared_game_time().borrow().calendar_time_in_millis();
    (now - track.added_time) / 60_000 / 60
}

/// `getFreshnessString(level)`: who knows more tells more.
fn freshness(hours: i64, level: i32) -> &'static str {
    match level {
        7.. => match hours {
            ..=11 => "IGUI_AnimalTracks_Time_12Hours",
            12..=23 => "IGUI_AnimalTracks_Time_24Hours",
            24..=47 => "IGUI_AnimalTracks_Time_2Days",
            48..=71 => "IGUI_AnimalTracks_Time_3Days",
            72..=95 => "IGUI_AnimalTracks_Time_4Days",
            _ => "IGUI_AnimalTracks_Time_5Days",
        },
        4..=6 => match hours {
            ..=23 => "IGUI_AnimalTracks_Time_VeryRecent",
            24..=47 => "IGUI_AnimalTracks_Time_Recent",
            48..=71 => "IGUI_AnimalTracks_Time_SomeDays",
            _ => "IGUI_AnimalTracks_Time_Old",
        },
        _ => match hours {
            ..=23 => "IGUI_AnimalTracks_Time_Recent",
            24..=71 => "IGUI_AnimalTracks_Time_SomeDays",
            _ => "IGUI_AnimalTracks_Time_Old",
        },
    }
}

/// `DistToProper`: between the character's square and the track.
fn distance(chr: &Value, (x, y): (i32, i32)) -> Option<f32> {
    let chr = chr_from_value(chr)?;
    let (cx, cy, _) = chr.try_borrow().ok()?.path.current_square?;
    let (dx, dy) = ((cx - x) as f32, (cy - y) as f32);
    Some((dx * dx + dy * dy).sqrt())
}

/// One in how many times a track at `dist` is found.
fn odds(chance: i32, level: i32, dist: f32) -> i32 {
    let mut total = chance as f32 / ((level + 1) as f32 / 0.7);
    let mut dist = dist;
    if dist < 20.0 {
        dist = (20.0 - dist) / 20.0;
        total /= dist + 2.0;
    }
    if dist < 4.0 {
        total /= 20.0;
    }
    total as i32
}

/// `Rand.NextBool(n)`.
fn one_in(n: i32) -> bool {
    pz_core::random::next(n) == 0
}

fn learn(t: &mut Thread, chr: &Value, found: bool) -> LuaResult<()> {
    let xp = match found {
        true => pz_core::random::next_float(7.0, 15.0),
        false if one_in(10) => pz_core::random::next_float(2.0, 4.0),
        false => return Ok(()),
    };
    let perk = crate::item_tooltip::chr::static_field(t, "Perks", "Tracking");
    let book = call_or(t, chr, "getXp", &[], Value::Nil)?;
    call_or(t, &book, "AddXP", &[perk, Value::Num(xp.into())], Value::Nil)?;
    Ok(())
}

/// `canFindTrack(chr)`.
fn finds(t: &mut Thread, track: &TrackRef, chr: &Value) -> LuaResult<bool> {
    let track = track.borrow().clone();
    if track.added_to_world {
        return Ok(true);
    }
    let Some(dist) = distance(chr, (track.x, track.y)) else { return Ok(false) };
    let Some(live) = live_animals::current() else { return Ok(false) };
    let Some(def) = live.defs.tracks.get(&track.animal_type) else { return Ok(false) };
    let Some(kind) = def.track_type(&track.track_type) else { return Ok(false) };
    let level = perk_level(t, chr, "Tracking")?;
    if level < kind.min_skill {
        return Ok(false);
    }
    let found = one_in(odds(def.chance_to_find_track + kind.chance_to_find_track, level, dist));
    learn(t, chr, found)?;
    Ok(found)
}

/// `getNearestTracks(x, y, radius)`.
fn near((x, y): (i32, i32), radius: i32) -> Vec<TrackRef> {
    let Some(live) = live_animals::current() else { return Vec::new() };
    let tracks = live.tracks.borrow();
    let close = |t: &&TrackRef| {
        let t = t.borrow();
        let (dx, dy) = ((x - t.x) as f32, (y - t.y) as f32);
        (dx * dx + dy * dy).sqrt() <= radius as f32
    };
    tracks.iter().filter(close).cloned().collect()
}

fn list(tracks: &[TrackRef]) -> Value {
    list_value(tracks.iter().map(value).collect())
}

/// `getAndFindNearestTracks(chr)`: looks around; what it finds is on the
/// map from then on.
fn look_around(c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let chr = c.arg(0);
    let at = chr_from_value(&chr).map(|p| {
        let p = p.borrow();
        (p.vars.x as i32, p.vars.y as i32)
    });
    let Some(at) = at else { return Ok(c.push(list(&[]))) };
    let reach = 20 + perk_level(c.thread, &chr, "Tracking")? * 2;
    let tracks = near(at, reach);
    for track in &tracks {
        if finds(c.thread, track, &chr)? {
            let is_item = kind(&track.borrow()).is_some_and(|k| filled(&k.item).is_some());
            if is_item {
                drop_item(c.thread, track)?;
            } else {
                mark_ground(c.thread, track)?;
            }
        }
    }
    Ok(c.push(list(&tracks)))
}

/// `addItemToWorld()`.
fn drop_item(t: &mut Thread, track: &TrackRef) -> LuaResult<()> {
    if std::mem::replace(&mut track.borrow_mut().added_to_world, true) {
        return Ok(());
    }
    let (x, y, item) = {
        let track = track.borrow();
        (track.x, track.y, kind(&track).and_then(|k| k.item))
    };
    let square = crate::bind_world::square_value(x, y, 0);
    let Some(item) = item.filter(|_| !square.is_nil()) else { return Ok(()) };
    let at = || Value::Num(pz_core::random::next_float(0.0, 0.5).into());
    let args = [Value::from(item), at(), at(), Value::Num(0.0)];
    let item = call_or(t, &square, "AddWorldInventoryItem", &args, Value::Nil)?;
    let Some(item) = crate::bind_items::item_arg_value(&item) else { return Ok(()) };
    {
        let track = track.borrow();
        item.borrow_mut().animal_tracks = Some(pz_inventory::item::AnimalTracks {
            animal_type: track.animal_type.clone(),
            track_type: track.track_type.clone(),
            x: track.x,
            y: track.y,
            dir: track.dir,
            added_time: track.added_time,
            added_to_world: true,
        });
    }
    set_item(track, Some(&item));
    Ok(())
}

/// The squares a trail that goes `dir` may be on.
fn trail(dir: IsoDirections, (x, y): (i32, i32)) -> Vec<(i32, i32)> {
    use IsoDirections::*;
    let (rx, ry) = match dir {
        N | S | W | E => (1, 5),
        NE | SE => (2, 4),
        NW | SW => (4, 2),
    };
    (x - rx..=x + rx).flat_map(|x| (y - ry..=y + ry).map(move |y| (x, y))).collect()
}

/// `addToWorld()`: marks on the ground.
fn mark_ground(t: &mut Thread, track: &TrackRef) -> LuaResult<Vec<Value>> {
    if std::mem::replace(&mut track.borrow_mut().added_to_world, true) {
        return marks(t, track);
    }
    let (at, dir, sprite) = {
        let track = track.borrow();
        ((track.x, track.y), track.dir, sprite(&track))
    };
    let Some(sprite) = sprite else { return Ok(Vec::new()) };
    let squares = dir.map_or(vec![at], |dir| trail(IsoDirections::ALL[(dir & 7) as usize], at));
    let mut out = Vec::new();
    for (x, y) in squares {
        let square = crate::bind_world::square_value(x, y, 0);
        if !square.is_nil() && (out.is_empty() || one_in(6)) {
            out.push(mark(t, &square, &sprite, track)?);
        }
    }
    Ok(out)
}

/// `new IsoAnimalTrack(square, sprite, track)`.
fn mark(t: &mut Thread, square: &Value, sprite: &str, track: &TrackRef) -> LuaResult<Value> {
    let mut body = IsoObject::new(0, ObjectKind::AnimalTrack(Box::new(track.borrow().clone())), None);
    if let Ok(sprite) = construction::named_sprite(sprite) {
        body.sprite = sprite;
    }
    if let Ok((_, square)) = construction::get_square(square) {
        body.replace_square(Some(&square), &mut pz_entity::RetiredComponents::new());
    }
    let mark = object_value(pz_world::ObjectSlot::new(body).owner_slot())?;
    call_or(t, square, "AddSpecialObject", &[mark.clone()], Value::Nil)?;
    Ok(mark)
}

/// `getAllIsoTracks()`: the marks within five squares.
fn marks(t: &mut Thread, track: &TrackRef) -> LuaResult<Vec<Value>> {
    let (x, y) = {
        let track = track.borrow();
        (track.x, track.y)
    };
    let mut out = Vec::new();
    for x in x - 5..x + 6 {
        for y in y - 5..y + 6 {
            let square = crate::bind_world::square_value(x, y, 0);
            let mark = call_or(t, &square, "getAnimalTrack", &[], Value::Nil)?;
            if !mark.is_nil() {
                out.push(mark);
            }
        }
    }
    Ok(out)
}

fn tracks(t: &mut Thread) {
    let b = expose_class(t, ANIMAL_TRACKS_CLASS, None);
    b.ctor(|c| Ok(c.push(value_of(AnimalTracks::default()))));
    b.static_fn("getTrackStr", |c| {
        let s = str_arg(c, 0).unwrap_or_else(|| Rc::from(""));
        Ok(c.push(Value::from(tr(&format!("IGUI_AnimalTracks_{s}")))))
    });
    b.static_fn("getAndFindNearestTracks", look_around);
    b.static_fn("getNearestTracks", |c| {
        let found = near((int_arg(c, 0), int_arg(c, 1)), int_arg(c, 2));
        Ok(c.push(list(&found)))
    });
    let get = |name: &'static str, f: fn(&AnimalTracks) -> Value| {
        b.method(name, move |c| {
            let track = this(c)?;
            let v = f(&track.borrow());
            Ok(c.push(v))
        });
    };
    get("getAnimalType", |t| Value::str(&t.animal_type));
    get("getTrackType", |t| Value::str(&t.track_type));
    get("getDir", |t| {
        let dir = t.dir.map(|d| format!("{:?}", IsoDirections::ALL[(d & 7) as usize]));
        dir.map_or(Value::Nil, |d| enum_value("zombie.iso.IsoDirections", &d))
    });
    get("isAddedToWorld", |t| t.added_to_world.into());
    get("getTrackHours", |t| Value::Num(hours(t) as f64));
    get("getTrackAgeDays", |t| Value::Num((hours(t) / 24) as f64));
    get("getTrackSprite", |t| sprite(t).map_or(Value::Nil, Value::from));
    get("getTrackItem", |t| kind(t).and_then(|k| k.item).map_or(Value::Nil, Value::from));
    get("isItem", |t| kind(t).is_some_and(|k| filled(&k.item).is_some()).into());
    get("getSquare", |t| crate::bind_world::square_value(t.x, t.y, 0));
    get("getTimestamp", |_| Value::str("Fresh"));
    get("getTrackAge", |t| {
        let now = crate::bind_climate::shared_game_time().borrow().calendar_time_in_millis();
        Value::from(format!("{} mins ago", (now - t.added_time) / 60_000))
    });
    // The original never fills it.
    get("getMinSkill", |_| Value::Num(0.0));
    b.method("getFreshnessString", |c| {
        let track = this(c)?;
        let key = freshness(hours(&track.borrow()), int_arg(c, 1));
        Ok(c.push(Value::from(tr(key))))
    });
    b.method("setAddedToWorld", |c| {
        let on = bool_arg(c, 1);
        this(c)?.borrow_mut().added_to_world = on;
        Ok(0)
    });
    b.method("getItem", |c| {
        let item = item_of(&this(c)?);
        Ok(c.push(item.map_or(Value::Nil, |i| crate::bind_items::item_value(&i))))
    });
    b.method("setItem", |c| {
        set_item(&this(c)?, crate::bind_items::item_arg_value(&c.arg(1)).as_ref());
        Ok(0)
    });
    b.method("addItemToWorld", |c| {
        let track = this(c)?;
        drop_item(c.thread, &track)?;
        Ok(c.push(item_of(&track).map_or(Value::Nil, |i| crate::bind_items::item_value(&i))))
    });
    b.method("canFindTrack", |c| {
        let (track, chr) = (this(c)?, c.arg(1));
        let v = finds(c.thread, &track, &chr)?;
        Ok(c.push(v))
    });
    b.method("addTrackingExp", |c| {
        let (chr, found) = (c.arg(1), bool_arg(c, 2));
        learn(c.thread, &chr, found)?;
        Ok(0)
    });
    b.method("getAllIsoTracks", |c| {
        let track = this(c)?;
        let v = marks(c.thread, &track)?;
        Ok(c.push(list_value(v)))
    });
    b.method("addToWorld", |c| {
        let track = this(c)?;
        let v = mark_ground(c.thread, &track)?;
        Ok(c.push(list_value(v)))
    });
    global(t, "getAndFindNearestTracks", look_around);
}

fn marks_on_the_ground(t: &mut Thread) {
    let b = expose_class(t, ISO_ANIMAL_TRACK, Some(ISO_OBJECT));
    b.static_fn("new", |c| {
        let (square, sprite) = (c.arg(0), str_arg(c, 1).unwrap_or_default());
        let track = match c.arg(2) {
            Value::Object(o) => o.as_any().downcast_ref::<LuaAnimalTracks>().map(|t| t.0.clone()),
            _ => None,
        };
        let mark = mark(c.thread, &square, &sprite, &track.unwrap_or_default())?;
        Ok(c.push(mark))
    });
    b.method("getObjectName", |c| Ok(c.push(Value::str("IsoAnimalTrack"))));
    b.method("getAnimalTracks", |c| {
        let object = object_from_value(&c.arg(0)).map(|o| o.object.clone());
        let object = object.ok_or_else(|| LuaError::runtime("Expected an IsoAnimalTrack"))?;
        let track = match &object.try_borrow().map_err(|_| borrowed("IsoAnimalTrack"))?.kind {
            ObjectKind::AnimalTrack(track) => value_of((**track).clone()),
            _ => Value::Nil,
        };
        Ok(c.push(track))
    });
    // `glow(player)` and `stopGlow(player)`: who looks for them sees them
    // shine.
    b.method("glow", |c| {
        let (mark, chr) = (c.arg(0), c.arg(1));
        let index = call_or(c.thread, &chr, "getPlayerNum", &[], Value::Num(0.0))?;
        let (one, zero) = (Value::Num(1.0), Value::Num(0.0));
        let yes = Value::Bool(true);
        call_or(c.thread, &mark, "setOutlineHighlight", &[index.clone(), yes.clone()], Value::Nil)?;
        call_or(c.thread, &mark, "setHighlighted", &[yes, Value::Bool(false)], Value::Nil)?;
        let white = [one.clone(), one.clone(), one.clone(), one.clone()];
        call_or(c.thread, &mark, "setHighlightColor", &white, Value::Nil)?;
        let yellow = [index, one.clone(), one.clone(), zero, one];
        call_or(c.thread, &mark, "setOutlineHighlightCol", &yellow, Value::Nil)?;
        Ok(0)
    });
    b.method("stopGlow", |c| {
        let (mark, chr) = (c.arg(0), c.arg(1));
        let index = call_or(c.thread, &chr, "getPlayerNum", &[], Value::Num(0.0))?;
        call_or(c.thread, &mark, "setOutlineHighlight", &[index, Value::Bool(false)], Value::Nil)?;
        Ok(0)
    });
}

pub(crate) fn register(t: &mut Thread) {
    tracks(t);
    marks_on_the_ground(t);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_tracks_better_finds_and_tells_more() {
        assert_eq!(freshness(5, 0), "IGUI_AnimalTracks_Time_Recent");
        assert_eq!(freshness(5, 5), "IGUI_AnimalTracks_Time_VeryRecent");
        assert_eq!(freshness(5, 9), "IGUI_AnimalTracks_Time_12Hours");
        assert_eq!(freshness(200, 9), "IGUI_AnimalTracks_Time_5Days");
        assert!(odds(200, 0, 25.0) > odds(200, 5, 25.0));
        assert!(odds(200, 0, 25.0) > odds(200, 0, 19.0));
    }

    #[test]
    fn a_trail_goes_the_way_the_animal_went() {
        let straight = trail(IsoDirections::N, (10, 20));
        assert_eq!((straight.len(), straight[0]), (3 * 11, (9, 15)));
        assert_eq!(trail(IsoDirections::NW, (10, 20)).len(), 9 * 5);
    }
}
