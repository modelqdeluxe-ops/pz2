//! Who was in the house when it happened: somebody who drank until the end,
//! those who were playing cards, a fugitive and the police after them.

use pz_inventory::shared::ItemRef;
use pz_kahlua::{LuaResult, Value};
use pz_world::save::visual::DeadBodyRef;

use super::rats;
use super::stage::*;
use crate::bind_character_sim::character_value;
use crate::bind_items::as_loot;
use crate::bind_items::item_value;
use crate::bind_randomized_world as told;

type Tell = fn(&mut Stage<'_>, &House) -> LuaResult<()>;
type Fits = fn(&Stage<'_>, &House) -> bool;

struct Story {
    /// As the saved game knows it.
    name: &'static str,
    /// How often, next to the others.
    weight: i32,
    /// The days of the game when it can be found; 0 for no limit.
    from: f32,
    until: f32,
    once: bool,
    rats: bool,
    fits: Fits,
    tell: Tell,
}

const fn story(name: &'static str, weight: i32, fits: Fits, tell: Tell) -> Story {
    Story { name, weight, from: 0.0, until: 0.0, once: false, rats: false, fits, tell }
}

impl Story {
    const fn from(self, day: f32) -> Self {
        Story { from: day, ..self }
    }

    const fn until(self, day: f32) -> Self {
        Story { until: day, ..self }
    }

    const fn once(self) -> Self {
        Story { once: true, ..self }
    }

    const fn rats(self) -> Self {
        Story { rats: true, ..self }
    }

    fn in_time(&self, day: f32) -> bool {
        day >= self.from && (self.until <= 0.0 || day <= self.until)
    }
}

const STORIES: [Story; 30] = [
    story("Band Practice", 10, |_, h| garage(h).is_some(), band_practice).until(60.0),
    story("Bandit Raid", 1, |_, h| h.rooms.len() <= 100 && has(h, &["kitchen", "bedroom"]), bandit_raid).from(30.0),
    story("Bathroom Zed", 12, |_, h| has(h, &["bathroom"]), in_the_bathroom),
    story("Bedroom Zed", 7, |s, h| s.room_no_kids(h, "bedroom").is_some(), in_bed),
    story("Suicide by Bleach", 10, |_, h| h.living_room_or_kitchen().is_some(), poisoned).from(60.0),
    story("Corpse Psycho", 1, |s, h| quiet(s, h).is_some(), collector).from(120.0).once(),
    story("Dead Drunk", 10, |_, h| h.living_room_or_kitchen().is_some(), drunk),
    story("Devoured By Rats", 1, |s, h| quiet(s, h).is_some(), rats::devoured).from(30.0).once().rats(),
    story("Football Night", 5, |_, h| has(h, &["livingroom"]), football_night).until(60.0),
    story("Grouchos", 1, |_, h| has(h, &["livingroom"]), grouchos).until(30.0).once(),
    story("Bathroom Gunman", 5, |_, h| has(h, &["bathroom"]), shot_in_the_bathroom),
    story("Gunslinger", 5, |_, _| true, gunslinger),
    story("Hen Do", 2, |_, h| has(h, &["livingroom"]), hen_night).until(60.0),
    story("Hockey Psycho (friday 13th!)", 1, |_, h| h.living_room_or_kitchen().is_some(), hockey_mask).once(),
    story("House Party", 4, |_, h| has(h, &["livingroom"]), house_party),
    story("Poker Night", 4, |_, h| has(h, &["kitchen"]), poker_night).until(60.0),
    story("Police at House", 4, |_, h| h.living_room_or_kitchen().is_some(), police),
    story("Prison Escape", 3, |_, h| h.living_room_or_kitchen().is_some(), |s, h| escaped(s, h, false)).until(90.0).once(),
    story("Prison Escape with Police", 2, |_, h| h.living_room_or_kitchen().is_some(), |s, h| escaped(s, h, true))
        .until(90.0)
        .once(),
    story("RPG Night", 1, |_, h| has(h, &["livingroom"]), role_playing).until(30.0).once(),
    story("Rat Infested", 1, |_, _| true, rats::infested).rats(),
    story("Rat King", 1, |_, h| h.rooms.len() <= 100 && has(h, &["kitchen", "bedroom"]) && one_in(100), rats::king)
        .once()
        .rats(),
    story("Resource Garage", 10, |_, h| garage(h).is_some_and(|r| rural(r)), workshop),
    story("Skeleton Psycho", 1, |s, h| quiet(s, h).is_some(), bones).from(120.0).once(),
    story("Stag Do", 2, |_, h| has(h, &["livingroom"]), stag_night).until(60.0),
    story("Student Night", 4, |_, h| h.living_room_or_kitchen().is_some(), students).until(60.0),
    story("Suicide Pact", 7, |_, h| h.living_room_or_kitchen().is_some(), pact).from(60.0),
    story("Tin foil hat family", 2, |_, h| h.living_room_or_kitchen().is_some(), tin_foil).once(),
    story("Locked in Bathroom", 5, |_, h| has(h, &["bathroom"]), locked_in),
    story("Eating zombies", 7, |_, h| h.living_room_or_kitchen().is_some(), eaten).until(60.0),
];

/// One of the stories that can be told in this house now
/// (`doRandomDeadSurvivorStory`).
pub(super) fn any(s: &mut Stage<'_>, house: &House) -> LuaResult<()> {
    if s.is_somebodys(house) {
        return Ok(());
    }
    let (day, with_rats) = (days(), rats::allowed());
    if let Some(name) = super::asked() {
        return match STORIES.iter().find(|t| t.name == name && (t.fits)(s, house)) {
            Some(story) => {
                super::note(name, house.middle());
                (story.tell)(s, house)
            }
            None => Ok(()),
        };
    }
    let good: Vec<&Story> = STORIES
        .iter()
        .filter(|t| t.in_time(day) && (with_rats || !t.rats))
        .filter(|t| !(t.once && told::already_told(t.name)))
        .filter(|t| (t.fits)(s, house))
        .collect();
    let mut n = roll(good.iter().map(|t| t.weight).sum::<i32>().max(1));
    for story in good {
        n -= story.weight;
        if n < 0 {
            if story.once {
                told::note_told(story.name);
            }
            return (story.tell)(s, house);
        }
    }
    Ok(())
}

// ---- where ----

fn has(h: &House, rooms: &[&str]) -> bool {
    rooms.iter().any(|r| h.room(r).is_some())
}

/// A garage or a shed with room for something.
fn garage(h: &House) -> Option<&Room> {
    ["garagestorage", "shed", "garage", "farmstorage"].iter().find_map(|name| h.room(name)).filter(|r| r.area >= 9)
}

fn rural(r: &Room) -> bool {
    r.squares().next().is_some_and(crate::rooms_seen::is_rural)
}

/// A kitchen, a bedroom without children or a living room.
fn quiet<'h>(s: &Stage<'_>, h: &'h House) -> Option<&'h Room> {
    ["kitchen", "bedroom", "livingroom"].iter().find_map(|name| s.room_no_kids(h, name))
}

/// What goes on when there is such a room.
macro_rules! room {
    ($room:expr) => {
        match $room {
            Some(room) => room,
            None => return Ok(()),
        }
    };
}

/// The square of a body.
fn place((x, y, z): (f32, f32, f32)) -> At {
    (x.floor() as i32, y.floor() as i32, z.floor() as i32)
}

fn holds(s: &mut Stage<'_>, body: &DeadBodyRef, item: &ItemRef) -> LuaResult<()> {
    if let Some(pockets) = pockets(body) {
        s.into(&pockets, item)?;
    }
    s.call(&dead_value(body), "setPrimaryHandItem", &[item_value(item)]).map(|_| ())
}

/// The same thing left on the floor or in a pocket.
fn note(s: &mut Stage<'_>, at: At, body: Option<&DeadBodyRef>) -> LuaResult<()> {
    if !one_in(2) {
        return Ok(());
    }
    if one_in(2) {
        s.drop(at, "Base.Note")?;
    } else if let (Some(pockets), Some(note)) = (body.and_then(pockets), s.make("Base.Note")?) {
        s.into(&pockets, &note)?;
    }
    Ok(())
}

fn at_of(body: &DeadBodyRef) -> At {
    let b = body.borrow();
    place((b.base.x, b.base.y, b.base.z))
}

// ---- parties ----

fn band_practice(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    s.refill(h, "BandPractice", 90)?;
    let room = room!(garage(h));
    s.zombies_in(h, between(2, 4), Some("Rocker"), Some(20), Some(room))?;
    let Some(at) = s.free_in(room)? else { return Ok(()) };
    const INSTRUMENTS: [&str; 11] = [
        "Base.GuitarAcoustic",
        "Base.GuitarElectric",
        "Base.GuitarElectric",
        "Base.GuitarElectric",
        "Base.GuitarElectricBass",
        "Base.GuitarElectricBass",
        "Base.GuitarElectricBass",
        "Base.Harmonica",
        "Base.Microphone",
        "Base.Bag_ProtectiveCaseBulky_Audio",
        "Base.Speaker",
    ];
    let left = |s: &mut Stage<'_>| s.put(pick(&INSTRUMENTS), at, (float(0.0, 0.5), float(0.0, 0.5), 0.0)).map(|_| ());
    left(s)?;
    for _ in 0..2 {
        if one_in(4) {
            left(s)?;
        }
    }
    Ok(())
}

fn football_night(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.room("livingroom"));
    s.zombies_in(h, between(3, 6), Some("SportsFan"), Some(10), Some(room))?;
    s.strew(room, "footballNightSnacks", between(3, 7))?;
    s.strew(room, "footballNightDrinks", between(2, 6))
}

fn grouchos(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.room("livingroom"));
    s.zombies_in(h, between(4, 6), Some(pick(&["Groucho", "Groucho_Tshirt"])), None, Some(room)).map(|_| ())
}

fn hen_night(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.room("livingroom"));
    s.zombies_in(h, between(5, 7), None, Some(100), Some(room))?;
    s.zombies_in(h, 1, Some("Naked"), Some(0), Some(room))?;
    s.strew(room, "henDoSnacks", between(3, 7))?;
    s.strew(room, "henDoDrinks", between(2, 6))
}

fn house_party(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.room("livingroom"));
    s.zombies_in(h, between(5, 8), Some("Party"), None, Some(room))?;
    s.strew(room, "housePartyClutter", between(4, 7))
}

fn poker_night(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.room("kitchen"));
    s.zombies_in(h, between(3, 5), None, Some(10), Some(room))?;
    s.zombies_in(h, 1, Some("PokerDealer"), Some(0), Some(room))?;
    s.strew(room, "pokerNightClutter", between(3, 7))?;
    s.scatter(room, &["Base.Money"], between(8, 13))?;
    s.scatter(room, &["Base.CardDeck"], 1)
}

fn role_playing(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.room("livingroom"));
    s.zombies_in(h, between(4, 6), Some("Hobbyist"), Some(10), Some(room))?;
    const ON_THE_TABLE: [&str; 13] = [
        "Base.Calculator",
        "Base.Eraser",
        "Base.Crisps",
        "Base.Crisps2",
        "Base.Crisps3",
        "Base.Pop",
        "Base.Pop2",
        "Base.Pop3",
        "Base.Magazine_Gaming",
        "Base.RPGmanual",
        "Base.ComicBook",
        "Base.Hat_Wizard",
        "Base.Paperback_Fantasy",
    ];
    const DICE: [&str; 8] =
        ["Base.Dice_00", "Base.Dice_10", "Base.Dice_12", "Base.Dice_20", "Base.Dice_4", "Base.Dice_6", "Base.Dice_8", "Base.DiceBag"];
    const PAPER: [&str; 5] = ["Base.Notebook", "Base.SheetPaper2", "Base.GraphPaper", "Base.Journal", "Base.Note"];
    s.scatter(room, &ON_THE_TABLE, between(8, 13))?;
    s.scatter(room, &DICE, between(8, 13))?;
    s.scatter(room, &PAPER, between(4, 6))?;
    s.scatter(room, &["Base.RPGmanual"], 1)?;
    s.scatter(room, &["Base.DiceBag"], 1)?;
    s.scatter(room, &["Base.Pencil"], between(4, 6))
}

const SNACKS: [&str; 6] = ["Base.Crisps", "Base.Crisps2", "Base.Crisps3", "Base.Pop", "Base.Pop2", "Base.Pop3"];

fn stag_night(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.room("livingroom"));
    s.zombies_in(h, between(5, 7), None, Some(0), Some(room))?;
    let dancer = pick(&["NakedVeil", "StripperBlack", "StripperNaked", "StripperPink"]);
    s.zombies_in(h, 1, Some(dancer), Some(100), Some(room))?;
    s.scatter(room, &SNACKS, between(3, 7))?;
    let smoke =
        ["Base.CigaretteSingle", "Base.Whiskey", "Base.Wine", "Base.Wine2", "Base.WineBox", "Base.Cigar", "Base.Cigar"];
    s.scatter(room, &smoke, between(2, 6))
}

fn students(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.living_room_or_kitchen());
    s.zombies_in(h, between(2, 5), None, None, Some(room))?;
    s.scatter(room, &SNACKS, between(3, 7))?;
    let smoke =
        ["Base.CigaretteSingle", "Base.Whiskey", "Base.Wine", "Base.Wine2", "Base.WineBox", "Base.CigaretteRollingPapers"];
    s.scatter(room, &smoke, between(2, 6))?;
    if let Some(bedroom) = s.room_no_kids(h, "bedroom") {
        undressed(s, h, bedroom, false)?;
        undressed(s, h, bedroom, true)?;
    }
    Ok(())
}

// ---- in private ----

fn in_the_bathroom(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.room("bathroom"));
    let n = if room.area > 6 { between(1, 3) } else { 1 };
    s.zombies_in(h, n, Some(pick(&["Bathrobe", "Naked"])), None, Some(room))?;
    const THEIRS: [&str; 10] = [
        "Base.BathTowel",
        "Base.Razor",
        "Base.Lipstick",
        "Base.Comb",
        "Base.Hairspray2",
        "Base.Toothbrush",
        "Base.Cologne",
        "Base.Perfume",
        "Base.HairDryer",
        "Base.StraightRazor",
    ];
    s.scatter(room, &THEIRS, between(2, 5))
}

fn in_bed(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(s.room_no_kids(h, "bedroom"));
    let pair = match (one_in(7), one_in(7)) {
        (true, _) => [false, false],
        (_, true) => [true, true],
        _ => [false, true],
    };
    for female in pair {
        undressed(s, h, room, female)?;
    }
    Ok(())
}

/// Somebody without the clothes that are on the floor.
fn undressed(s: &mut Stage<'_>, h: &House, room: &Room, female: bool) -> LuaResult<()> {
    s.zombies_in(h, 1, Some("Naked"), Some(if female { 100 } else { 0 }), Some(room))?;
    let Some(at) = s.standing_in(room)? else { return Ok(()) };
    const TOPS: [&str; 6] = [
        "Base.Shirt_FormalWhite",
        "Base.Shirt_FormalWhite_ShortSleeve",
        "Base.Tshirt_DefaultTEXTURE_TINT",
        "Base.Tshirt_PoloTINT",
        "Base.Tshirt_WhiteLongSleeveTINT",
        "Base.Tshirt_WhiteTINT",
    ];
    s.drop(at, pick(&["Base.Shoes_Random", "Base.Shoes_TrainerTINT"]))?;
    s.drop(at, pick(&TOPS))?;
    let below = if female {
        pick(&["Base.Skirt_Knees", "Base.Skirt_Long", "Base.Skirt_Short", "Base.Skirt_Normal"])
    } else {
        pick(&["Base.TrousersMesh_DenimLight", "Base.Trousers_DefaultTEXTURE_TINT", "Base.Trousers_Denim"])
    };
    s.drop(at, below)?;
    Ok(())
}

fn drunk(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.living_room_or_kitchen());
    let Some(body) = s.body_in(room, 0)? else { return Ok(()) };
    const BOTTLES: [&str; 7] =
        ["Base.Whiskey", "Base.WhiskeyEmpty", "Base.Wine", "Base.WineEmpty", "Base.Wine2", "Base.Wine2Empty", "Base.WineBox"];
    let (x, y, z) = at_of(&body);
    for _ in 0..between(2, 4) {
        s.drop((x + between(-1, 2), y + between(-1, 2), z), pick(&BOTTLES))?;
    }
    match s.make("Base.WhiskeyEmpty")? {
        Some(bottle) => holds(s, &body, &bottle),
        None => Ok(()),
    }
}

// ---- those who did not want to go on ----

fn poisoned(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.living_room_or_kitchen());
    let Some(body) = s.body_in(room, 0)? else { return Ok(()) };
    let at = at_of(&body);
    let held = if one_in(2) {
        for _ in 0..between(1, 3) {
            if let Some(empty) = s.make("Base.Bleach")? {
                emptied(s, &empty)?;
                s.lay(&empty, at, (float(0.5, 1.0), float(0.5, 1.0), 0.0), false)?;
            }
        }
        let empty = s.make("Base.Bleach")?;
        if let Some(empty) = &empty {
            emptied(s, empty)?;
        }
        empty
    } else {
        let poison = s.make("Base.RatPoison")?;
        if let Some(poison) = &poison {
            s.call(&item_value(poison), "setCurrentUsesFloat", &[Value::from(0.5)])?;
        }
        poison
    };
    if let Some(held) = held {
        holds(s, &body, &held)?;
    }
    note(s, at, Some(&body))
}

fn emptied(s: &mut Stage<'_>, bottle: &ItemRef) -> LuaResult<()> {
    let fluid = s.call(&item_value(bottle), "getFluidContainer", &[])?;
    s.call(&fluid, "Empty", &[]).map(|_| ())
}

/// A gun with its ammunition, and perhaps more of it in the pockets.
fn shot_in_the_bathroom(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.room("bathroom"));
    let Some(body) = s.body_in(room, between(5, 10))? else { return Ok(()) };
    let best = |n: i32, of: &[(i32, &'static str)]| of.iter().find(|(from, _)| n >= *from).map_or(of[of.len() - 1].1, |g| g.1);
    let n = roll(100);
    let kind = if one_in(5) {
        let long = [(85, "Base.AssaultRifle2"), (50, "Base.HuntingRifle"), (20, "Base.Shotgun"), (0, "Base.VarmintRifle")];
        best(n, &long)
    } else {
        let short = [
            (95, "Base.Pistol3"),
            (85, "Base.Revolver_Long"),
            (65, "Base.Revolver"),
            (40, "Base.Pistol2"),
            (20, "Base.Pistol"),
            (0, "Base.Revolver_Short"),
        ];
        best(n, &short)
    };
    let Some(gun) = s.make(kind)? else { return Ok(()) };
    let value = item_value(&gun);
    let clip = s.call(&value, "getMagazineType", &[])?.as_str().filter(|m| !m.is_empty()).map(str::to_string);
    let most = s.call(&value, "getMaxAmmo", &[])?.as_num().unwrap_or(1.0);
    if clip.is_some() {
        s.call(&value, "setContainsClip", &[Value::Bool(true)])?;
        s.call(&value, "setRoundChambered", &[Value::Bool(true)])?;
        s.call(&value, "setCurrentAmmoCount", &[Value::from((most - 2.0).max(0.0))])?;
    } else {
        s.call(&value, "setCurrentAmmoCount", &[Value::from((most - 1.0).max(0.0))])?;
        s.call(&value, "setSpentRoundCount", &[Value::from(1)])?;
    }
    s.call(&value, "setBloodLevel", &[Value::from(f64::from(float(0.5, 1.0)))])?;
    if let Some(pockets) = pockets(&body).filter(|_| percent(40)) {
        let clips = clip.filter(|_| percent(40));
        for _ in 0..if clips.is_some() { between(1, 4) } else { 1 } {
            let more = match &clips {
                Some(clip) => s.make(clip)?,
                None => match as_loot::ammo_box(&gun) {
                    Some(of) => s.make(&of)?,
                    None => None,
                },
            };
            let Some(more) = more else { break };
            if clips.is_some() {
                let full = s.call(&item_value(&more), "getMaxAmmo", &[])?;
                s.call(&item_value(&more), "setCurrentAmmoCount", &[full])?;
            }
            s.into(&pockets, &more)?;
        }
    }
    holds(s, &body, &gun)?;
    s.blood(at_of(&body), 4)
}

fn pact(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.living_room_or_kitchen());
    for first in [true, false] {
        let Some(who) = s.somebody(room, None)? else { return Ok(()) };
        s.call(&character_value(&who), "addVisualDamage", &[Value::str("ZedDmg_HEAD_Bullet")])?;
        let Some(body) = s.falls(&who)? else { return Ok(()) };
        let at = at_of(&body);
        s.blood(at, 4)?;
        if first {
            if let Some(gun) = s.loaded("Base.Pistol")? {
                holds(s, &body, &gun)?;
            }
            note(s, at, Some(&body))?;
        }
    }
    Ok(())
}

// ---- murderers ----

fn collector(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(quiet(s, h));
    for _ in 0..between(3, 7) {
        if let Some(body) = s.body_in(room, between(5, 10))? {
            s.blood(at_of(&body), between(7, 12))?;
        }
    }
    mad_doctor(s, h, room).map(|_| ())
}

fn bones(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(["bedroom", "kitchen", "livingroom"].iter().find_map(|name| s.room_no_kids(h, name)));
    for _ in 0..between(3, 7) {
        if let Some(body) = s.remains_in(room, true)? {
            s.blood(at_of(&body), between(7, 12))?;
        }
    }
    if mad_doctor(s, h, room)? {
        if let Some(at) = s.free_in(room)? {
            s.drop(at, "Base.Fleshing_Tool")?;
        }
    }
    Ok(())
}

/// Whoever did it, and the bag with their tools.
fn mad_doctor(s: &mut Stage<'_>, h: &House, room: &Room) -> LuaResult<bool> {
    let made = s.zombies_in(h, 1, Some("MadScientist"), None, Some(room))?;
    let Some(who) = made.first() else { return Ok(false) };
    stained(s, &character_value(who), 8, false)?;
    let Some(at) = s.free_in(room)? else { return Ok(true) };
    let Some(bag) = s.make("Base.Bag_DoctorBag")? else { return Ok(true) };
    let shared = crate::item_picker::shared();
    if let Some(loot) = shared.containers.get("Bag_BurglarBag") {
        crate::bind_item_picker::after::fill_bag(s.t, &shared, &bag, loot)?;
    }
    s.drop_item(at, &bag, false)?;
    Ok(true)
}

fn stained(s: &mut Stage<'_>, who: &Value, times: i32, dirt: bool) -> LuaResult<()> {
    for _ in 0..times {
        s.call(who, "addBlood", &[Value::Nil, Value::Bool(false), Value::Bool(true), Value::Bool(false)])?;
        if dirt {
            s.call(who, "addDirt", &[Value::Nil, Value::Nil, Value::Bool(false)])?;
        }
    }
    Ok(())
}

fn hockey_mask(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.living_room_or_kitchen());
    let made = s.zombies_in(h, 1, Some("HockeyPsycho"), Some(0), Some(room))?;
    if let Some(who) = made.first() {
        stained(s, &character_value(who), 10, true)?;
    }
    for _ in 0..10 {
        let Some(room) = s.any_room(h, 2, false) else { continue };
        if let Some(body) = s.body_in(room, between(5, 20))? {
            let (x, y, z) = {
                let b = body.borrow();
                (b.base.x, b.base.y, b.base.z)
            };
            for _ in 0..3 {
                s.trail((x, y, z), float(0.0, std::f32::consts::TAU), 15);
            }
        }
    }
    Ok(())
}

// ---- outlaws ----

fn bandit_raid(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let van = if one_in(2) { s.car_near(h, "Base.VanSeats", None)? } else { None };
    looted(s, h, 85, 80, Boards::Planks(1))?;
    let who = if one_in(3) { "PrivateMilitia" } else { "Bandit" };
    let room = h.living_room_or_kitchen();
    let band = s.zombies_in(h, between(2, 4), Some(who), None, room)?;
    if let Some(van) = &van {
        s.key_on_one(van, &band[..band.len().min(1)])?;
    }
    let fight = |s: &mut Stage<'_>, room: Option<&Room>| -> LuaResult<()> {
        let Some(room) = room else { return Ok(()) };
        for _ in 0..between(2, 4) {
            if let Some(at) = s.lying_in(room)? {
                s.body(at, &Body { blood: between(5, 10), crawler: 5, ..Default::default() })?;
            }
        }
        Ok(())
    };
    fight(s, room)?;
    if h.rooms.len() > 5 {
        for _ in 0..1 + (h.rooms.len() / 10).min(10) {
            let room = s.any_room(h, 6, true);
            s.zombies_in(h, between(2, 4), Some(who), None, room)?;
            let room = s.any_room(h, 6, true);
            fight(s, room)?;
        }
    }
    h.all_seen();
    h.no_alarm();
    Ok(())
}

/// What a door or a window can be shut with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Boards {
    None,
    Planks(i32),
    Metal,
}

/// Doors down, windows broken, the drawers emptied: `broken` and `taken` of
/// a hundred. Without `boards` only the doors to the street are broken.
pub(super) fn looted(s: &mut Stage<'_>, h: &House, broken: i32, taken: i32, boards: Boards) -> LuaResult<()> {
    let raid = boards != Boards::None;
    for at in h.squares() {
        for thing in things(at)? {
            match thing.what {
                What::Door => {
                    if (raid || s.of(&thing, "isExterior", &[])?.truthy())
                        && roll(100) <= broken
                        && !s.of(&thing, "isBarricaded", &[])?.truthy()
                    {
                        s.of(&thing, "destroy", &[])?;
                        continue;
                    }
                    s.of(&thing, "setIsLocked", &[Value::Bool(false)])?;
                    s.of(&thing, "setLockedByKey", &[Value::Bool(false)])?;
                }
                What::Window if roll(100) <= broken => {
                    s.of(&thing, "smashWindow", &[Value::Bool(true), Value::Bool(false)])?;
                    if raid {
                        s.board_up(h, &thing, true, Boards::Planks(between(0, 4)))?;
                    }
                }
                _ => {}
            }
            for inside in thing.all_inside()? {
                inside.borrow_mut().items.retain(|_| !percent(taken));
                inside.borrow_mut().explored = true;
                s.shows_contents(&thing)?;
            }
        }
    }
    h.all_seen();
    h.no_alarm();
    Ok(())
}

impl Stage<'_> {
    /// Whether it is in a wall of the building that gives to the street.
    pub fn is_outer(&mut self, h: &House, o: &Thing) -> LuaResult<bool> {
        if h.room_at(o.at).is_none() {
            return Ok(true);
        }
        let other = self.of(o, "getOppositeSquare", &[])?;
        Ok(crate::bind_world::square_coords(&other).is_some_and(|at| h.room_at(at).is_none()))
    }

    /// Boards a door, or a window of the ground floor, that gives to the
    /// street. `false` when it cannot be.
    pub fn board_up(&mut self, h: &House, o: &Thing, inside: bool, boards: Boards) -> LuaResult<bool> {
        let low = o.what != What::Window || o.at.2 == 0;
        if !low || !self.of(o, "isBarricadeAllowed", &[])?.truthy() || !self.is_outer(h, o)? {
            return Ok(false);
        }
        let own_side_is_inside = h.room_at(o.at).is_some();
        self.planks(o, inside != own_side_is_inside, boards)?;
        Ok(true)
    }

    /// `across`: on the other side from the square of the thing itself.
    pub fn planks(&mut self, thing: &Thing, across: bool, boards: Boards) -> LuaResult<()> {
        let (n, how) = match boards {
            Boards::None | Boards::Planks(..=0) => return Ok(()),
            Boards::Planks(n) => (n, "addPlank"),
            Boards::Metal => (1, "addMetal"),
        };
        let value = thing.value()?;
        let barricade = self.statics("IsoBarricade", "AddBarricadeToObject", &[value, Value::Bool(across)])?;
        for _ in 0..n {
            self.call(&barricade, how, &[Value::Nil, Value::Nil])?;
        }
        Ok(())
    }
}

/// Any of the guns of the stories, and its box of ammunition.
pub(super) const GUNS: [(&str, &str); 6] = [
    ("Base.Shotgun", "Base.ShotgunShellsBox"),
    ("Base.Pistol", "Base.Bullets9mmBox"),
    ("Base.Pistol2", "Base.Bullets45Box"),
    ("Base.Pistol3", "Base.Bullets44Box"),
    ("Base.VarmintRifle", "Base.556Box"),
    ("Base.HuntingRifle", "Base.308Box"),
];

fn gunslinger(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let Some(at) = s.free_in_house(h)? else { return Ok(()) };
    // Only in a room for children: as it is in the game.
    if h.room_at(at).is_some_and(|room| !s.for_kids(h, room)) {
        return Ok(());
    }
    let Some(body) = s.body(at, &Body::default())? else { return Ok(()) };
    if let Some(gun) = s.loaded(pick(&GUNS).0)? {
        holds(s, &body, &gun)?;
    }
    let Some(pockets) = pockets(&body) else { return Ok(()) };
    for _ in 0..between(1, 4) {
        let (kind, rounds) = pick(&GUNS);
        if let Some(rounds) = s.make(rounds)? {
            s.into(&pockets, &rounds)?;
        }
        if let Some(gun) = s.loaded(kind)? {
            s.improve(&gun)?;
            s.into(&pockets, &gun)?;
        }
    }
    Ok(())
}

impl Stage<'_> {
    /// Sights, slings and the like on a gun (`WeaponUpgrades`).
    pub fn improve(&mut self, gun: &ItemRef) -> LuaResult<()> {
        let kind = gun.borrow().get_type().to_string();
        let parts = crate::item_picker::shared().upgrades.get(&kind).cloned().unwrap_or_default();
        if parts.is_empty() {
            return Ok(());
        }
        for _ in 0..between(1, parts.len() as i32 + 1) {
            if let Some(part) = self.make(&parts[roll(parts.len() as i32) as usize])? {
                self.call(&item_value(gun), "attachWeaponPart", &[item_value(&part)])?;
            }
        }
        Ok(())
    }
}

fn police(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.living_room_or_kitchen());
    s.zombies_in(h, between(2, 4), None, Some(0), Some(room))?;
    let agents = s.zombies_in(h, between(1, 3), Some("Police"), None, Some(room))?;
    if let Some(car) = s.car_near(h, "Base.CarLightsPolice", None)? {
        let mut all = agents.clone();
        let outfit = s.driver_of(&car, "Police");
        let at = (car.x().floor() as i32 - 2, car.y().floor() as i32 - 2, 0);
        all.extend(s.zombies_at(at, 2, Some(&outfit), None)?);
        for _ in 0..2 {
            s.body_in(room, between(7, 10))?;
        }
        if !agents.is_empty() {
            s.key_on_one(&car, &all)?;
        }
    }
    h.no_alarm();
    Ok(())
}

fn escaped(s: &mut Stage<'_>, h: &House, followed: bool) -> LuaResult<()> {
    let room = room!(h.living_room_or_kitchen());
    s.zombies_in(h, between(2, 4), Some("InmateEscaped"), Some(0), Some(room))?;
    if !followed {
        return Ok(());
    }
    let agents = s.zombies_in(h, between(2, 4), Some("Police"), None, Some(room))?;
    if let Some(car) = s.car_near(h, "Base.CarLightsPolice", None)? {
        let mut all = agents.clone();
        let outfit = s.driver_of(&car, "Police");
        let at = (car.x().floor() as i32 - 2, car.y().floor() as i32 - 2, 0);
        all.extend(s.zombies_at(at, 3, Some(&outfit), None)?);
        if !agents.is_empty() {
            s.key_on_one(&car, &all)?;
        }
    }
    h.no_alarm();
    Ok(())
}

fn tin_foil(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.living_room_or_kitchen());
    s.zombies_in(h, between(2, 5), Some("TinFoilHat"), None, Some(room)).map(|_| ())
}

// ---- others ----

fn workshop(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(garage(h));
    crate::rooms_seen::workstation(s.t, room.id)
}

/// Bitten, they shut themselves in; and whoever had to nail the door did not
/// go far.
fn locked_in(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    for room in h.rooms.iter().filter(|r| r.name == "bathroom") {
        if nobody() {
            return Ok(());
        }
        let Some(at) = s.free_in(room)? else { continue };
        let Some(door) = door_of(s, h, room)? else {
            s.zombies_at(at, 1, None, None)?;
            continue;
        };
        s.zombies_at(at, 1, None, None)?;
        if s.of(&door, "IsOpen", &[])?.truthy() {
            s.of(&door, "ToggleDoorSilent", &[])?;
        }
        let own_side = h.room_at(door.at).is_some_and(|r| r.id == room.id);
        s.planks(&door, own_side, Boards::Planks(1))?;
        let to = if own_side { other_side(s, &door)? } else { Some(door.at) };
        let Some(to) = to else { return Ok(()) };
        if let Some(body) = s.body(to, &Body { blood: between(5, 10), ..Default::default() })? {
            if let Some(gun) = s.loaded("Base.Pistol")? {
                holds(s, &body, &gun)?;
            }
        }
        return Ok(());
    }
    Ok(())
}

fn other_side(s: &mut Stage<'_>, door: &Thing) -> LuaResult<Option<At>> {
    let other = s.of(door, "getOppositeSquare", &[])?;
    Ok(crate::bind_world::square_coords(&other))
}

/// A door between a room and what is not that room.
fn door_of(s: &mut Stage<'_>, h: &House, room: &Room) -> LuaResult<Option<Thing>> {
    let mut near: Vec<At> = room
        .squares()
        .flat_map(|(x, y, z)| [(x, y, z), (x + 1, y, z), (x, y + 1, z)])
        .filter(|&at| there(at))
        .collect();
    near.sort_unstable();
    near.dedup();
    let within = |at: At| h.room_at(at).is_some_and(|r| r.id == room.id);
    for at in near {
        for door in things(at)?.into_iter().filter(|o| o.what == What::Door) {
            if other_side(s, &door)?.is_some_and(|other| within(other) != within(at)) {
                return Ok(Some(door));
            }
        }
    }
    Ok(None)
}

fn eaten(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let room = room!(h.living_room_or_kitchen());
    let feast = |s: &mut Stage<'_>, room: &Room| -> LuaResult<()> {
        if let Some(body) = s.body_in(room, between(5, 10))? {
            crate::new_chunk::fed_on(s.t, at_of(&body), &body, between(1, 3))?;
        }
        Ok(())
    };
    feast(s, room)?;
    let other = if room.is("kitchen") { "livingroom" } else { "kitchen" };
    match h.room(other).filter(|_| one_in(3)) {
        Some(room) => feast(s, room),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_story_has_its_days() {
        let of = |name: &str| STORIES.iter().find(|s| s.name == name).unwrap();
        assert!(of("Football Night").in_time(0.0) && of("Football Night").in_time(60.0));
        assert!(!of("Football Night").in_time(61.0));
        assert!(!of("Bandit Raid").in_time(29.0) && of("Bandit Raid").in_time(400.0));
        // Names are what the saved game remembers of the unique ones.
        let mut names: Vec<_> = STORIES.iter().map(|s| s.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), STORIES.len());
    }
}
