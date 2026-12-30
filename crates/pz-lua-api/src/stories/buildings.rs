//! The buildings with a story of their own, and those that anything could
//! have happened to.

use pz_inventory::shared::ItemRef;
use pz_kahlua::{LuaResult, Value};

use super::dead::{looted, Boards};
use super::stage::*;
use super::rooms;
use crate::bind_character_sim::{character_value, LuaGameCharacterRef};
use crate::bind_items::{as_loot, item_value};
use crate::keys::zone_name_at;

mod arms;
mod trashed;

type Fits = fn(&mut Stage<'_>, &House) -> bool;
type Tell = fn(&mut Stage<'_>, &House) -> LuaResult<()>;

pub(super) struct Building {
    pub name: &'static str,
    pub weight: fn(&House) -> i32,
    pub fits: Fits,
    pub tell: Tell,
}

const fn story(name: &'static str, weight: fn(&House) -> i32, fits: Fits, tell: Tell) -> Building {
    Building { name, weight, fits, tell }
}

/// What can happen to a building. Most of the time the one that is picked
/// does not fit, and then nothing happened.
pub(super) const STORIES: [Building; 11] = [
    story("Safehouse", |_| 10, |s, h| a_home(s, h, 20) && !h.has("derelict") && !h.has("empty"), refuge),
    story("Burnt", |_| 3, |s, h| a_home(s, h, 20), |s, h| burnt(s, h, 90)),
    story("Other", |_| 1, |s, h| a_home(s, h, 10), paper),
    story("Looted", |_| 10, |s, h| a_home(s, h, MANY_ROOMS) && may_be_looted(h), |s, h| looted(s, h, 14, 80, Boards::None)),
    story("Burnt Fireman", |_| 2, |s, h| a_home(s, h, 20), burnt_firemen),
    story("Burnt with corpses", |_| 3, |s, h| a_home(s, h, 20), burnt_with_people),
    story("Looted Shop", |_| 2, shop_fits, shop_fight),
    story("Barricaded Gunstore", |_| 10, |s, h| !s.is_a_start(h) && h.rooms.len() <= 20 && h.has("gunstore"), gun_shop),
    story("Barricaded Police Station", |_| 5, |s, h| !s.is_a_start(h) && h.rooms.len() <= 30 && h.has("policestorage"), police),
    story("Bank Robbery", |_| 10, |s, h| !s.is_a_start(h) && h.has("bank"), bank),
    story("Trashed Building", |_| looted_chance(None), trashed::fits, trashed::tell),
];

/// Those that are what they are whatever happens.
const OF_THEIR_OWN: [(&str, Fits, Tell); 20] = [
    // Somebody with a name lives or works there.
    ("Nolans", |_, h| h.has("nolansoffice"), nolans),
    ("JackieJaye", |_, h| h.has("jackiejayestudio"), jackie_jaye),
    ("JoanHartford", |_, h| h.has("joanstudio"), joan_hartford),
    ("MayorWestPoint", |_, h| h.has("mayorwestpointoffice"), mayor),
    ("Twiggy", |_, h| h.has("barcountertwiggy"), twiggy),
    ("Woodcraft", |_, h| h.has("woodcraftset"), woodcraft),
    // Everyday places.
    ("Looted Shop", shop_fits, shop_fight),
    ("Stripclub", |_, h| h.has("stripclub"), night_club),
    ("School", |_, h| h.has("classroom"), school),
    ("Spiffo Restaurant", |_, h| h.has("spiffo_dining") || h.has("burgerkitchen"), burgers),
    ("Pizza Whirled Restaurant", |_, h| h.has("pizzawhirled") || h.has("italianrestaurant"), pizza),
    ("PileOCrepe Restaurant", |_, h| h.has("pileocrepe") || h.has("kitchen_crepe"), pancakes),
    ("Cafe (Seahorse..)", |_, h| h.has("cafe"), |s, h| each(s, h, &["cafe"], |s, at, _| rooms::cafe(s, at))),
    ("Bar", |_, h| h.has("bar") && !h.has("stripclub"), bar),
    ("Offices", |_, h| OFFICES.iter().any(|o| h.has(o)), |s, h| each(s, h, &OFFICES, |s, at, _| rooms::office(s, at))),
    ("Hair Salon", |_, h| h.has("aesthetic"), hair_salon),
    ("Clinic (Vet, Doctor..)", |_, h| h.has("medical") || h.has("clinic"), clinic),
    ("SWAT Station", |_, h| h.has("policeswat"), arms::station),
    ("Barn", |_, h| BARNS.iter().any(|b| h.has(b)), barn),
    ("Dorm", |_, h| h.has("livingroom") && is_zone(h, "University"), dorm),
];

const OFFICES: [&str; 2] = ["office", "cardealershipoffice"];
const BARNS: [&str; 3] = ["barn", "stables", "farmstorage"];

/// Tells of a building what it always has, and whether it has been trashed.
pub(super) fn of_their_own(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    let trashed = ("Trashed Building", trashed::fits as Fits, trashed::tell as Tell);
    let mut told = Vec::new();
    for (name, fits, tell) in OF_THEIR_OWN.into_iter().chain([trashed]) {
        if super::asked().is_none_or(|a| a == name) && fits(s, h) {
            told.push((name, tell));
        }
    }
    for (name, tell) in told {
        super::note(name, h.middle());
        tell(s, h)?;
    }
    Ok(())
}

// ---- which ----

/// `getCurrentLootedChance`: how many of a hundred have been through by now.
fn looted_chance(at: Option<(i32, i32)>) -> i32 {
    let all = crate::bind_sandbox::with_current(|s| s.current_looted_chance(f64::from(days()))).unwrap_or(0);
    let rich = at.is_some_and(|(x, y)| zone_name_at(x, y, "ZombiesType").as_deref() == Some("Rich"));
    if rich { all * 3 / 2 } else { all }
}

fn is_zone(h: &House, kind: &str) -> bool {
    zone_name_at(h.x, h.y, "ZombiesType").as_deref() == Some(kind)
}

/// Any home that is nobody's, of so many rooms at most.
fn a_home(s: &mut Stage<'_>, h: &House, rooms: usize) -> bool {
    h.rooms.len() <= rooms && !s.is_somebodys(h) && rooms::fits(s, h)
}

fn may_be_looted(h: &House) -> bool {
    let most = crate::bind_sandbox::current_int("MaximumLootedBuildingRooms").unwrap_or(50);
    looted_chance(None) >= 1 && h.rooms.len() as i32 <= most
}

/// Where there is something to take.
const SHOPS: &str = "conveniencestore warehouse medclinic grocery zippeestore gigamart fossoil spiffo_dining \
    pizzawhirled bookstore grocers library toolstore bar pharmacy gunstore mechanic bakery aesthetic clothesstore \
    restaurant poststorage generalstore furniturestore fishingstorage cornerstore housewarestore shoestore \
    sportstore giftstore candystore toystore electronicsstore sewingstore medical medicaloffice jewelrystore \
    musicstore departmentstore gasstore gardenstore farmstorage hunting camping butcher optometrist knoxbutcher";

fn sells(room: &str) -> bool {
    SHOPS.split_whitespace().any(|s| s == room) || is_shop(room)
}

pub(crate) fn is_shop(room: &str) -> bool {
    crate::item_picker::shared().rooms.get(room).is_some_and(|r| r.is_shop)
}

fn shop_fits(s: &mut Stage<'_>, h: &House) -> bool {
    if h.rooms.len() < 2 || s.is_somebodys(h) || h.all_explored() || roll(100) > 2 || s.is_taken(h) {
        return false;
    }
    h.rooms.iter().any(|r| sells(&r.name))
}

// ---- the parts of all of them ----

/// Goes through the squares of these rooms with what there is on them.
fn each(
    s: &mut Stage<'_>,
    h: &House,
    names: &[&str],
    mut f: impl FnMut(&mut Stage<'_>, At, &[Thing]) -> LuaResult<()>,
) -> LuaResult<()> {
    for room in h.rooms.iter().filter(|r| names.contains(&r.name.as_str())) {
        for at in room.squares().filter(|&at| there(at)) {
            f(s, at, &things(at)?)?;
        }
    }
    Ok(())
}

impl Stage<'_> {
    /// Whether people eat, write or play on it.
    fn is_a_table(&mut self, o: &Thing) -> LuaResult<bool> {
        Ok(o.top > 0.0
            && o.holds.is_none()
            && !o.bed
            && !o.loose
            && self.reachable(o.at)?
            && !self.of(o, "hasFluid", &[])?.truthy()
            && !self.square(o.at, "hasWater", &[])?.truthy())
    }

    /// Leaves something anywhere on it, once in `n` times
    /// (`addWorldItem(item, square, object)`).
    fn leave(&mut self, n: i32, kind: &str, o: &Thing, turned: bool) -> LuaResult<()> {
        if one_in(n) {
            self.leave_at(kind, o.at, o.top, turned)?;
        }
        Ok(())
    }

    fn leave_at(&mut self, kind: &str, at: At, top: f32, turned: bool) -> LuaResult<()> {
        if !self.reachable(at)? {
            return Ok(());
        }
        let Some(item) = self.put(kind, at, (float(0.3, 0.9), float(0.3, 0.9), top))? else { return Ok(()) };
        if turned {
            as_loot::turned(&item);
        }
        Ok(())
    }

    /// Somebody everybody knows.
    pub fn known(&mut self, who: &LuaGameCharacterRef, skin: i32, (first, last): (&str, &str)) -> LuaResult<Value> {
        let value = character_value(who);
        let look = self.call(&value, "getHumanVisual", &[])?;
        self.call(&look, "setSkinTextureIndex", &[Value::from(skin)])?;
        let person = self.call(&value, "getDescriptor", &[])?;
        self.call(&person, "setForename", &[Value::str(first)])?;
        self.call(&person, "setSurname", &[Value::str(last)])?;
        Ok(person)
    }

    /// Bags with what such bags have, each on some free square; after the
    /// first, one out of two.
    fn bags(&mut self, h: &House, kinds: &[&str]) -> LuaResult<()> {
        for (i, kind) in kinds.iter().enumerate() {
            if i > 0 && one_in(2) {
                continue;
            }
            if let (Some(at), Some(bag)) = (self.free_in_house(h)?, self.make(kind)?) {
                self.drop_item(at, &bag, true)?;
            }
        }
        Ok(())
    }

    /// Doors and windows of the outer walls shut with boards or a sheet of
    /// metal.
    fn shut(&mut self, h: &House, o: &Thing, inside: bool) -> LuaResult<bool> {
        self.board_up(h, o, inside, if one_in(2) { Boards::Planks(between(1, 4)) } else { Boards::Metal })
    }

    /// A sheet hung over a window, drawn.
    fn drape(&mut self, window: &Thing) -> LuaResult<()> {
        self.of(window, "addSheet", &[Value::Nil])?;
        let curtain = self.of(window, "HasCurtains", &[])?;
        self.call(&curtain, "ToggleDoor", &[Value::Nil]).map(|_| ())
    }
}

// ---- those with a name ----

fn at_home<'h>(s: &mut Stage<'_>, h: &'h House, outfit: &str, female: i32, room: Option<&'h Room>) -> LuaResult<Option<LuaGameCharacterRef>> {
    Ok(s.zombies_in(h, 1, Some(outfit), Some(female), room)?.pop())
}

fn furnished(s: &mut Stage<'_>, h: &House, room: &str) -> LuaResult<()> {
    each(s, h, &[room], |s, at, _| rooms::clutter_in(s, at, room))
}

fn nolans(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    furnished(s, h, "nolansoffice")?;
    if let Some(who) = at_home(s, h, "Nolan", 0, None)? {
        s.known(&who, 1, ("Nolan", "Nolan"))?;
    }
    Ok(())
}

fn mayor(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    furnished(s, h, "mayorwestpointoffice")?;
    if let Some(who) = at_home(s, h, "Mayor_West_point", 0, None)? {
        s.known(&who, 1, ("Richard", "Rosenwald"))?;
    }
    Ok(())
}

fn twiggy(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    furnished(s, h, "barcountertwiggy")?;
    if let Some(who) = at_home(s, h, "Sir_Twiggy", 0, h.room("barcountertwiggy"))? {
        s.known(&who, 1, ("Ted", "Wigginton"))?;
        if let Some(licence) = s.make("Base.OfficialDocument")? {
            let name = crate::bind_text::translate("IGUI_Document_Twiggys");
            s.call(&item_value(&licence), "setName", &[Value::str(&name)])?;
            carries(&who, &licence);
        }
    }
    Ok(())
}

fn woodcraft(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    furnished(s, h, "woodcraftset")?;
    if let Some(who) = at_home(s, h, "Woodcut", 0, h.room("woodcraftset"))? {
        s.known(&who, 1, ("Jeremiah", "H. Wutkrafft"))?;
        if let Some(hammer) = s.make("Base.Hammer")? {
            carries(&who, &hammer);
        }
    }
    Ok(())
}

fn reporter(s: &mut Stage<'_>, who: &LuaGameCharacterRef, name: (&str, &str)) -> LuaResult<()> {
    let person = s.known(who, 1, name)?;
    if let Some(card) = s.make("Base.PressID")? {
        s.call(&item_value(&card), "nameAfterDescriptor", &[person])?;
        carries(who, &card);
    }
    Ok(())
}

fn joan_hartford(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    each(s, h, &["joanstudio"], |s, at, _| rooms::office(s, at))?;
    match at_home(s, h, "Joan", 100, h.room("joanstudio"))? {
        Some(who) => reporter(s, &who, ("Joan", "Hartford")),
        None => Ok(()),
    }
}

fn jackie_jaye(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    furnished(s, h, "jackiejayestudio")?;
    for at in h.squares() {
        for o in things(at)?.iter().filter(|o| o.what == What::Window) {
            if s.is_outer(h, o)? {
                s.drape(o)?;
            }
        }
    }
    let Some(room) = h.room("jackiejayestudio") else { return Ok(()) };
    if let Some(who) = at_home(s, h, "Jackie_Jaye", 100, Some(room))? {
        reporter(s, &who, ("Jackie", "Jaye"))?;
        if let Some(at) = s.free_in(room)? {
            for kind in ["Microphone", "Notepad", "Pen"] {
                s.drop(at, &format!("Base.{kind}"))?;
            }
        }
    }
    // Where she slept.
    let at = (12482, 3910, 0);
    if there(at) {
        s.sleeping_bag(at, false)?;
    }
    Ok(())
}

// ---- eating out ----

fn burgers(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    each(s, h, &["spiffo_dining", "burgerkitchen"], |s, _, here| {
        for o in here {
            if one_in(2) && s.is_a_table(o)? {
                for (kind, n) in [("Burger", 2), ("Fries", 2), ("Ketchup", 2), ("PlasticFork", 3), ("PlasticKnife", 3)] {
                    s.leave(n, &format!("Base.{kind}"), o, false)?;
                }
                break;
            }
        }
        Ok(())
    })
}

fn pizza(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    each(s, h, &["pizzawhirled", "italianrestaurant"], |s, at, here| {
        for o in here {
            if one_in(2) && s.is_a_table(o)? {
                s.on("Base.Pizza", &Thing { at, ..o.clone() })?;
                for kind in ["Base.PlasticFork", "Base.PlasticKnife"] {
                    if one_in(3) {
                        s.on(kind, o)?;
                    }
                }
            }
        }
        Ok(())
    })
}

fn pancakes(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    each(s, h, &["pileocrepe", "kitchen_crepe"], |s, _, here| {
        for o in here {
            if one_in(3) && s.is_a_table(o)? {
                let dish = if float(0.0, 100.0) <= 58.54 { "Base.PancakesRecipe" } else { "Base.WafflesRecipe" };
                s.leave(1, dish, o, false)?;
                s.leave(3, "Base.Fork", o, false)?;
                s.leave(3, "Base.ButterKnife", o, false)?;
            }
        }
        Ok(())
    })
}

fn bar(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    each(s, h, &["bar"], |s, at, here| {
        if here.len() == 1 {
            if one_in(160) {
                s.leave_at("Base.Dart", at, 0.0, false)?;
            }
            return Ok(());
        }
        for o in here {
            if o.sprite == "recreational_01_6" || o.sprite == "recreational_01_7" {
                s.leave(3, "Base.PoolBall", o, false)?;
                s.leave(3, "Base.Poolcue", o, false)?;
            } else if o.table && one_in(2) {
                night_out(s, o)?;
            }
        }
        Ok(())
    })
}

fn night_out(s: &mut Stage<'_>, table: &Thing) -> LuaResult<()> {
    const DRINKS: [&str; 5] = ["Whiskey", "Wine", "Wine2", "BeerCan", "BeerBottle"];
    const NIBBLES: [&str; 6] = ["Crisps", "Crisps2", "Crisps3", "Crisps4", "Peanuts", "ScratchTicket_Loser"];
    if one_in(3) {
        s.leave(1, "Base.CigaretteSingle", table, true)?;
        if one_in(2) {
            s.leave(1, "Base.Matches", table, true)?;
        } else {
            s.leave(2, "Base.LighterDisposable", table, true)?;
        }
    }
    if let Some(drink) = DRINKS.get(roll(7) as usize) {
        s.leave(1, &format!("Base.{drink}"), table, true)?;
    }
    if one_in(3) {
        if let Some(food) = NIBBLES.get(roll(7) as usize) {
            s.leave(1, &format!("Base.{food}"), table, true)?;
        }
    }
    s.leave(4, "Base.CardDeck", table, true)
}

// ---- everyday places ----

/// Anywhere in the middle of the top of it.
fn in_the_middle(s: &mut Stage<'_>, kind: &str, at: At, top: f32) -> LuaResult<()> {
    s.put(&format!("Base.{kind}"), at, (float(0.4, 0.8), float(0.4, 0.8), top)).map(|_| ())
}

fn school(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    const PENS: [&str; 7] = ["Pen", "Pencil", "Crayons", "RedPen", "BluePen", "Eraser", "CorrectionFluid"];
    const BOOKS: [&str; 4] = ["DoodleKids", "Book_SchoolTextbook", "Notebook", "SheetPaper2"];
    each(s, h, &["classroom"], |s, at, here| {
        for o in here {
            if one_in(3) && s.is_a_table(o)? {
                for some in [PENS.get(roll(8) as usize), BOOKS.get(roll(6) as usize)].into_iter().flatten() {
                    in_the_middle(s, some, at, o.top)?;
                }
            }
        }
        if s.reachable(at)? {
            if one_in(50) {
                let some = roll(10) as usize;
                in_the_middle(s, BOOKS.get(some).or(PENS.get(some.wrapping_sub(4))).unwrap_or(&"Pen"), at, 0.0)?;
            }
            if one_in(120) {
                in_the_middle(s, "Bag_Schoolbag_Kids", at, 0.0)?;
            }
        }
        Ok(())
    })
}

fn hair_salon(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    each(s, h, &["aesthetic"], |s, at, here| {
        let wet = s.square(at, "hasWater", &[])?.truthy();
        for o in here.iter().filter(|o| o.top > 0.0 && !o.bed && !o.loose) {
            if one_in(3) && !wet && s.reachable(at)? && !s.of(o, "hasFluid", &[])?.truthy() {
                if let Some(kind) = some("hairSalonClutter") {
                    s.put(&kind, at, (0.5, 0.5, o.top))?;
                }
            }
        }
        Ok(())
    })
}

fn clinic(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    each(s, h, &["hospitalroom", "clinic", "medical"], |s, at, here| {
        let wet = s.square(at, "hasWater", &[])?.truthy();
        for o in here.iter().filter(|o| o.top > 0.0 && o.holds.is_none() && !o.loose) {
            if one_in(2) && !wet && s.reachable(at)? && !s.of(o, "hasFluid", &[])?.truthy() {
                for _ in 0..between(1, 3) {
                    if let Some(kind) = some("medicalClutter") {
                        s.put(&kind, at, (float(0.4, 0.6), float(0.4, 0.6), o.top))?;
                    }
                }
            }
        }
        Ok(())
    })
}

fn barn(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    for room in &BARNS {
        let list = if *room == "farmstorage" { "farmStorageClutter" } else { "barnClutter" };
        each(s, h, &[room], |s, _, here| {
            for o in here.iter().filter(|o| o.table && here.len() <= 3) {
                if one_in(3) {
                    s.some_on(list, o)?;
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn dorm(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    each(s, h, &["livingroom"], |s, at, here| {
        for o in here.iter().filter(|o| o.table && here.len() <= 3) {
            if !one_in(3) {
                continue;
            }
            for _ in 0..if one_in(3) { 2 } else { 1 } {
                let Some(kind) = some("dormClutter") else { continue };
                let (x, y) = match o.facing {
                    Some(E) => (0.42, float(0.34, 0.74)),
                    Some(W) => (0.64, float(0.34, 0.74)),
                    Some(N) => (float(0.44, 0.64), 0.67),
                    Some(S) => (float(0.44, 0.64), 0.42),
                    _ => (float(0.4, 0.8), float(0.4, 0.8)),
                };
                s.put(&kind, at, (x, y, o.top))?;
            }
        }
        Ok(())
    })
}

/// The club where they took their clothes off, and those who watched.
fn night_club(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    const TABLES: [&str; 3] = ["furniture_tables_high_01_16", "furniture_tables_high_01_17", "furniture_tables_high_01_18"];
    h.no_alarm();
    h.all_seen();
    let men = one_in(20);
    let mut clothes = if men {
        vec!["Trousers", "Vest_DefaultTEXTURE_TINT", "Jacket_Fireman", "Hat_Cowboy", ""]
    } else {
        vec!["TightsFishnet_Ground", "Vest_DefaultTEXTURE_TINT", "BunnySuitBlack", "Garter", "StockingsBlack"]
    };
    for at in h.squares() {
        let corner = |from: f32| (float(from, from + 0.5), float(from, from + 0.5));
        for o in &things(at)? {
            // The stage.
            if o.sprite == "location_restaurant_pizzawhirled_01_16" && one_in(2) {
                for _ in 0..between(1, 4) {
                    let (x, y) = corner(0.0);
                    s.put(if one_in(8) { "Base.MoneyBundle" } else { "Base.Money" }, at, (x, y, 0.0))?;
                }
                for _ in 0..between(1, 4) {
                    // Of the six there are, one is nothing.
                    let n = roll(clothes.len() as i32 + 1) as usize;
                    if n < clothes.len() && !clothes[n].is_empty() {
                        let (x, y) = corner(0.0);
                        s.put(&format!("Base.{}", clothes.remove(n)), at, (x, y, 0.0))?;
                    }
                }
            }
            if TABLES.contains(&o.sprite.as_str()) && s.reachable(at)? {
                for _ in 0..between(1, 4) {
                    let (x, y) = corner(0.5);
                    s.put("Base.Money", at, (x, y, o.top))?;
                }
                if one_in(3) {
                    s.leave(1, "Base.CigaretteSingle", o, false)?;
                    s.leave(2, "Base.Lighter", o, false)?;
                }
                if let Some(drink) = ["Whiskey", "Champagne", "Champagne", "BeerImported", "BeerBottle"].get(roll(7) as usize) {
                    let (x, y) = corner(0.5);
                    s.put(&format!("Base.{drink}"), at, (x, y, o.top))?;
                }
            }
        }
    }
    let room = h.room("stripclub");
    let staff: &[(&str, i32, i32)] = if men {
        &[("WaiterStripper", 2, 4), ("PoliceStripper", 1, 2), ("FiremanStripper", 1, 2), ("CowboyStripper", 1, 2)]
    } else {
        &[("WaiterStripper", 2, 4), ("StripperNaked", 2, 5), ("StripperBlack", 2, 5), ("StripperWhite", 2, 5)]
    };
    let (dance, watch) = if men { (0, 100) } else { (100, 0) };
    for &(outfit, few, many) in staff {
        s.zombies_in(h, between(few, many), Some(outfit), Some(dance), room)?;
    }
    s.zombies_in(h, between(9, 15), None, Some(watch), room)?;
    Ok(())
}

// ---- what happened to it ----

fn burnt(s: &mut Stage<'_>, h: &House, share: i32) -> LuaResult<()> {
    h.no_alarm();
    h.def(|d| d.has_been_visited = true);
    for at in h.squares() {
        if percent(share) {
            s.burns(at);
        }
    }
    h.all_seen();
    Ok(())
}

fn burnt_with_people(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    burnt(s, h, 60)?;
    for _ in 0..between(3, 7) {
        if let Some(room) = s.any_room(h, 6, false) {
            if let Some(at) = s.standing_in(room)? {
                s.remains(at, true)?;
            }
        }
    }
    Ok(())
}

fn burnt_firemen(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    burnt(s, h, 70)?;
    let kind = if one_in(2) { "Base.PickUpVanLightsFire" } else { "Base.PickUpTruckLightsFire" };
    let truck = s.car_near(h, kind, None)?;
    let outfit = truck.as_ref().map_or("FiremanFullSuit".into(), |v| s.driver_of(v, "FiremanFullSuit"));
    let crew = s.zombies_in(h, between(1, 4), Some(&outfit), Some(35), h.living_room_or_kitchen())?;
    if let Some(truck) = truck {
        s.key_on_one(&truck, &crew)?;
    }
    Ok(())
}

/// Somebody had not got enough toilet paper.
fn paper(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    h.no_alarm();
    h.def(|d| d.has_been_visited = true);
    h.all_seen();
    for at in h.squares() {
        for o in things(at)? {
            let Some(inside) = o.inside()? else { continue };
            inside.borrow_mut().items.clear();
            for _ in 0..between(10, 30) {
                if let Some(roll) = s.make("Base.ToiletPaper")? {
                    s.into(&inside, &roll)?;
                }
            }
            s.shows_contents(&o)?;
        }
    }
    Ok(())
}

/// Boarded up and full of what they had gathered; they may be there still.
fn refuge(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    h.no_alarm();
    h.def(|d| d.has_been_visited = true);
    // `ZombiesStageDefinitions.daysEarly` and `daysLate`.
    let kept = match days() as i32 {
        90.. => "SafehouseLoot_Late",
        10.. => "SafehouseLoot_Mid",
        _ => "SafehouseLoot",
    };
    let mess = (40 + looted_chance(None)).min(90);
    let outlaws = one_in(8);
    let rubbish = outlaws || one_in(2);
    for at in h.squares() {
        let room = h.room_at(at);
        let kids = room.is_some_and(|r| s.for_kids(h, r));
        let here = things(at)?;
        for o in &here {
            match o.what {
                What::Door => {
                    s.board_up(h, o, false, Boards::Planks(between(1, 4)))?;
                }
                What::Window if !s.board_up(h, o, false, Boards::Planks(between(1, 4)))? => s.drape(o)?,
                _ => {}
            }
            if kids || room.is_none() || o.holds.is_none() || roll(100) > 70 {
                continue;
            }
            let Some(inside) = o.inside()? else { continue };
            if crate::bind_item_picker::refill(s.t, &inside, kept)? {
                s.shows_contents(o)?;
                inside.borrow_mut().explored = true;
            }
        }
        if outlaws && !kids {
            s.scrawls(h, at, mess)?;
        }
        if rubbish && !kids && here.len() < 2 && roll(1000) <= mess && open_indoors(s, at)? {
            s.trash(at)?;
        }
    }
    h.all_seen();
    let who = match (outlaws && !one_in(2), one_in(2)) {
        (true, _) => Some("Bandit"),
        (_, true) => Some("Evacuee"),
        _ => None,
    };
    s.zombies_in(h, 0, who, None, None)?;
    if one_in(5) {
        s.zombies_in(h, 1, Some(if who == Some("Bandit") { "Bandit" } else { survivalist() }), None, None)?;
    }
    for _ in 0..2 {
        if roll(100) <= 60 {
            if let Some(room) = h.living_room_or_kitchen() {
                s.body_in(room, between(3, 7))?;
            }
        }
    }
    Ok(())
}

fn survivalist() -> &'static str {
    pick(&["Survivalist", "Survivalist02", "Survivalist03", "Survivalist04", "Survivalist05"])
}

/// With a floor and under a roof.
fn open_indoors(s: &mut Stage<'_>, at: At) -> LuaResult<bool> {
    Ok(s.square_is(at, "hasFloor")? && !s.square_is(at, "isOutside")?)
}

impl Stage<'_> {
    /// Fire has been there.
    fn burns(&mut self, at: At) {
        crate::bind_fire::burnt_before(at);
    }

    /// Something painted on the walls of a square, some of the time.
    fn scrawls(&mut self, h: &House, at: At, mess: i32) -> LuaResult<()> {
        for north in [true, false] {
            if roll(500) <= mess && self.takes_paint(h, at, north)? {
                self.paint(at, north)?;
            }
        }
        Ok(())
    }

    /// A blank stretch of wall (`isValidGraffSquare`).
    fn takes_paint(&mut self, h: &House, at: At, north: bool) -> LuaResult<bool> {
        let Some(room) = h.room_at(at).filter(|_| there(at)) else { return Ok(false) };
        if self.for_kids(h, room) || objects_on(at) > 2 || self.square_is(at, "isOutside")? {
            return Ok(false);
        }
        let (yes, no) = if north {
            (["WallN", "WallNTrans"], ["HoppableN", "DoorWallN", "WindowN"])
        } else {
            (["WallW", "WallWTrans"], ["HoppableW", "DoorWallW", "WindowW"])
        };
        crate::bind_climb::with_query_world(|w| {
            let Some(square) = w.cell.get_grid_square(at.0, at.1, at.2) else { return Ok(false) };
            let square = square.borrow();
            let env = w.env();
            Ok(yes.iter().all(|f| env.sq_has(&square, f)) && !no.iter().any(|f| env.sq_has(&square, f)))
        })
    }

    fn paint(&mut self, at: At, north: bool) -> LuaResult<()> {
        let n = if north { 103 } else { pick(&[10, 85, 86]) };
        // That one hangs from the wall of the next square.
        let at = if n == 85 { beside(at, S) } else { at };
        let wall = self.square(at, "getWall", &[Value::Bool(north)])?;
        if !wall.is_nil() {
            self.call(&wall, "addAttachedAnimSpriteByName", &[Value::str(&format!("overlay_graffiti_wall_01_{n}"))])?;
            self.settled(at)?;
        }
        Ok(())
    }
}

fn shop_fight(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    h.no_alarm();
    h.all_seen();
    let Some(room) = h.rooms.iter().find(|r| sells(&r.name)) else { return Ok(()) };
    let who = if one_in(3) { "PrivateMilitia" } else { "Bandit_Early" };
    for _ in 0..between(3, 8) {
        if let Some(at) = s.free_in(room)? {
            s.zombies_at(at, 1, Some(who), None)?;
        }
    }
    if let Some(at) = s.free_in(room)? {
        s.zombies_at(at, 2, Some("Police"), None)?;
    }
    for _ in 0..between(3, 8) {
        if let Some(at) = s.lying_in(room)? {
            s.body(at, &Body { blood: between(5, 10), crawler: 5, ..Default::default() })?;
        }
    }
    Ok(())
}

const PROVISIONS: [&str; 5] = [
    "Base.Bag_WeaponBag",
    "Base.Bag_SurvivorBag",
    "Base.Bag_FoodCanned",
    "Base.Bag_MedicalBag",
    "Base.Bag_ProtectiveCaseBulkyAmmo",
];

/// Whoever kept the gun shop had time to get ready.
fn gun_shop(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    h.no_alarm();
    for at in h.squares() {
        for o in &things(at)? {
            match o.what {
                What::Door => {
                    s.shut(h, o, true)?;
                }
                What::Window if !s.shut(h, o, false)? => s.drape(o)?,
                _ => {}
            }
        }
    }
    let who = pick(&["Hunter", "Survivalist03", "Veteran"]);
    let owner = s.zombies_in(h, 1, Some(who), Some(0), None)?;
    s.bags(h, &PROVISIONS)?;
    if one_in(2) {
        let kind = pick(&[
            "Base.OffRoad",
            "Base.PickUpVan",
            "Base.PickUpVanLightsFire",
            "Base.PickUpTruck",
            "Base.PickUpTruckLightsRanger",
            "Base.StepVan",
            "Base.SUV",
            "Base.Van",
            "Base.VanSeats",
        ]);
        if let Some(car) = s.car_near(h, kind, Some("Survivalist"))? {
            s.key_on_one(&car, &owner)?;
        }
    }
    Ok(())
}

fn police(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    h.no_alarm();
    for at in h.squares() {
        for o in &things(at)? {
            if o.what == What::Door {
                s.shut(h, o, true)?;
            } else if o.what == What::Window && roll(100) <= 85 {
                s.of(o, "smashWindow", &[Value::Bool(true), Value::Bool(false)])?;
                s.shut(h, o, true)?;
            }
        }
    }
    let force = s.zombies_in(h, between(1, 5), Some("Police"), Some(50), None)?;
    s.bags(h, &PROVISIONS)?;
    let kind = pick(&["Base.CarLightsPolice", "Base.PickUpVanLightsPolice"]);
    if let Some(car) = s.car_near(h, kind, None)? {
        s.key_on_one(&car, &force)?;
    }
    Ok(())
}

fn bank(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    h.no_alarm();
    let Some(room) = h.room("bank") else { return Ok(()) };
    let who = if one_in(2) { "BankRobberSuit" } else { "BankRobber" };
    s.zombies_in(h, between(3, 5), Some(who), Some(0), Some(room))?;
    for _ in 0..4 {
        if let (Some(at), Some(bag)) = (s.free_in(room)?, s.make("Base.Bag_MoneyBag")?) {
            s.drop_item(at, &bag, true)?;
        }
        if one_in(2) {
            break;
        }
    }
    s.zombies_in(h, between(2, 4), Some("Police"), None, Some(room))?;
    if let Some(van) = s.car_near(h, "Base.StepVan_LouisvilleSWAT", None)? {
        let at = (van.x().floor() as i32 - 2, van.y().floor() as i32 - 2, 0);
        let squad = s.zombies_at(at, between(3, 6), Some("Police_SWAT"), None)?;
        s.key_on_one(&van, &squad)?;
    }
    Ok(())
}

// ---- Kate and Baldspot ----

impl Stage<'_> {
    /// Their hair and what they wear, each its colour.
    fn looks(
        &mut self,
        who: &LuaGameCharacterRef,
        hair: (&str, Option<&str>),
        colour: [f32; 3],
        clothes: &[(&str, [f32; 3])],
    ) -> LuaResult<()> {
        let value = character_value(who);
        let looks = self.call(&value, "getHumanVisual", &[])?;
        let paint = |s: &mut Self, [r, g, b]: [f32; 3]| {
            s.new_of("ImmutableColor", &[Value::from(f64::from(r)), Value::from(f64::from(g)), Value::from(f64::from(b))])
        };
        self.call(&looks, "setSkinTextureIndex", &[Value::from(1)])?;
        self.call(&looks, "setHairModel", &[Value::str(hair.0)])?;
        if let Some(beard) = hair.1 {
            self.call(&looks, "setBeardModel", &[Value::str(beard)])?;
        }
        let colour = paint(self, colour)?;
        self.call(&looks, "setHairColor", &[colour])?;
        let worn = self.call(&value, "getItemVisuals", &[])?;
        for i in 0.. {
            let one = self.call(&worn, "get", &[Value::from(i)])?;
            if one.is_nil() {
                break;
            }
            let name = self.call(&one, "getClothingItemName", &[])?;
            for (kind, tint) in clothes {
                if name.raw_equals(&Value::str(kind)) {
                    let tint = paint(self, *tint)?;
                    self.call(&one, "setTint", &[tint])?;
                }
            }
        }
        self.call(&value, "resetModelNextFrame", &[]).map(|_| ())
    }

    fn worn_out(&mut self, kind: &str, condition: i32) -> LuaResult<Option<ItemRef>> {
        let Some(item) = self.make(kind)? else { return Ok(None) };
        crate::bind_items::outcomes::quietly(self.t, &item, condition)?;
        Ok(Some(item))
    }
}

/// Those of the first days, in their house and with their soup.
pub(super) fn kate_and_baldspot(s: &mut Stage<'_>, h: &House) -> LuaResult<()> {
    const GREY: [f32; 3] = [0.54, 0.54, 0.54];
    super::note("K&B story", h.middle());
    h.no_alarm();
    h.def(|d| d.has_been_visited = true);
    h.all_seen();
    if let Some(kate) = s.zombies_at((10746, 9412, 1), 1, Some("Kate"), Some(100))?.pop() {
        s.looks(&kate, ("Rachel", None), [0.83, 0.67, 0.27], &[("Skirt_Knees", GREY)])?;
        let value = character_value(&kate);
        for part in ["LowerLeg_L", "UpperLeg_L"] {
            let part = crate::expose::enum_value(crate::bind_blood_enums::BLOOD_BODY_PART_TYPE_CLASS, part);
            for _ in 0..2 {
                bleeds(s, &value, part.clone())?;
            }
        }
        s.call(&value, "setCrawler", &[Value::Bool(true)])?;
        s.call(&value, "setCanWalk", &[Value::Bool(false)])?;
        s.call(&value, "setCrawlerType", &[Value::from(1)])?;
    }
    if let Some(bob) = s.zombies_at((10747, 9412, 1), 1, Some("Bob"), Some(0))?.pop() {
        let clothes = [("Trousers_DefaultTEXTURE_TINT", GREY), ("Shirt_FormalTINT", [0.63, 0.71, 0.82])];
        s.looks(&bob, ("Baldspot", Some("")), [0.337, 0.173, 0.082], &clothes)?;
        for kind in ["KatePic", "RippedSheets", "Pills", "Nails", "Plank"] {
            if let Some(item) = s.make(&format!("Base.{kind}"))? {
                carries(&bob, &item);
            }
        }
        if let Some(hammer) = s.worn_out("Base.Hammer", 1)? {
            carries(&bob, &hammer);
        }
    }
    if let Some(raider) = s.zombies_at((10745, 9411, 0), 1, Some("Raider"), Some(0))?.pop() {
        let clothes = [("Trousers_DefaultTEXTURE_TINT", GREY), ("Vest_DefaultTEXTURE_TINT", [0.22, 0.25, 0.27])];
        s.looks(&raider, ("Crewcut", Some("Goatee")), [0.37, 0.27, 0.23], &clothes)?;
        if let Some(gun) = s.worn_out("Base.Shotgun", 0)? {
            s.call(&character_value(&raider), "setAttachedItem", &[Value::str("Rifle On Back"), item_value(&gun)])?;
        }
        if let Some(bat) = s.worn_out("Base.BaseballBat", 1)? {
            carries(&raider, &bat);
        }
        if let Some(shells) = s.make("Base.ShotgunShells")? {
            carries(&raider, &shells);
        }
    }
    s.drop((10747, 9412, 1), "Base.Pillow")?;
    for (x, y) in [(5, 10), (5, 11), (6, 11), (5, 12), (7, 10), (6, 9), (5, 9), (4, 10), (7, 11), (6, 12)] {
        s.burns((10740 + x, 9400 + y, 0));
    }
    for o in things((10746, 9410, 0))? {
        let (Some(oven), Some(soup)) = (o.inside()?, s.make("Base.PotOfSoup")?) else { continue };
        as_loot::burn(&soup);
        s.into(&oven, &soup)?;
        break;
    }
    for at in [(10747, 9417, 0), (10745, 9417, 0), (10744, 9413, 0), (10744, 9412, 0), (10752, 9413, 0)] {
        for o in things(at)?.iter().filter(|o| matches!(o.what, What::Door | What::Window)) {
            s.board_up(h, o, false, Boards::Planks(3))?;
        }
    }
    Ok(())
}

fn bleeds(s: &mut Stage<'_>, who: &Value, part: Value) -> LuaResult<()> {
    let yes = || Value::Bool(true);
    s.call(who, "addBlood", &[part, yes(), yes(), yes()]).map(|_| ())
}
