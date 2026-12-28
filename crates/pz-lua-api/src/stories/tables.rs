//! Tables somebody was sitting at: breakfast, dinner, sewing, a radio in
//! pieces.

use pz_kahlua::LuaResult;
use pz_world::IsoDirections;

use super::stage::*;
use crate::bind_items::as_loot;
use crate::bind_world::square_value;
use crate::new_chunk::{beside, there};

/// What it was about, with the weight of each.
#[derive(Clone, Copy, PartialEq)]
enum Meal {
    Breakfast,
    Dinner,
    Soup,
    Sewing,
    Electronics,
    Cooking,
    Butcher,
    Sandwich,
    Drinks,
}

const ALL: [(Meal, i32); 9] = [
    (Meal::Breakfast, 10),
    (Meal::Dinner, 10),
    (Meal::Soup, 10),
    (Meal::Sewing, 5),
    (Meal::Electronics, 5),
    (Meal::Cooking, 8),
    (Meal::Butcher, 3),
    (Meal::Sandwich, 10),
    (Meal::Drinks, 7),
];

impl Meal {
    /// For four people, two at each table.
    fn takes_two(self) -> bool {
        matches!(self, Meal::Breakfast | Meal::Dinner | Meal::Soup)
    }

    fn against_a_wall(self) -> bool {
        matches!(self, Meal::Sewing | Meal::Electronics | Meal::Drinks)
    }

    fn fits(self, room: &str) -> bool {
        matches!(room, "livingroom" | "kitchen" | "hall")
            || room == "bedroom" && matches!(self, Meal::Sewing | Meal::Electronics)
    }
}

/// Lays the table with one of them if it is the place for it.
pub(super) fn lay(s: &mut Stage<'_>, table: &Thing, room: Option<&str>) -> LuaResult<bool> {
    let Some(room) = room else { return Ok(false) };
    let mut left = roll(ALL.iter().map(|m| m.1).sum());
    let meal = ALL.iter().find(|m| {
        left -= m.1;
        left < 0
    });
    let Some(&(meal, _)) = meal else { return Ok(false) };
    let walled = !meal.against_a_wall() && s.square_is(table.at, "getWallFull")?;
    if !meal.fits(room) || walled {
        return Ok(false);
    }
    let other = if meal.takes_two() { second_table(s, table)? } else { None };
    if meal.takes_two() && other.is_none() {
        return Ok(false);
    }
    let mut t = Laid { s, one: table.clone(), other };
    match meal {
        Meal::Breakfast => t.breakfast()?,
        Meal::Dinner => t.dinner()?,
        Meal::Soup => t.soup()?,
        Meal::Sewing => t.sewing()?,
        Meal::Electronics => t.electronics()?,
        Meal::Cooking => t.cooking()?,
        Meal::Butcher => t.butcher()?,
        Meal::Sandwich => t.sandwich()?,
        Meal::Drinks => t.drinks()?,
    }
    Ok(true)
}

/// The other half of the table, and whether it is to the west or the east.
fn second_table(s: &mut Stage<'_>, table: &Thing) -> LuaResult<Option<(Thing, bool)>> {
    let grid = table.piece.is_some();
    for way in [W, E, N, S] {
        let to = beside(table.at, way);
        if !there(to) || s.square(to, "isSomethingTo", &[square_value(table.at.0, table.at.1, table.at.2)])?.truthy() {
            continue;
        }
        let half = things(to)?.into_iter().find(|o| o.table && o.holds.is_none() && o.piece.is_some() == grid);
        if let Some(half) = half {
            let walled = s.square_is(to, "getWallFull")?;
            return Ok((!walled).then_some((half, matches!(way, W | E))));
        }
    }
    Ok(None)
}

/// A place at the table: where the plate goes and which way they looked.
#[derive(Clone, Copy)]
struct Seat {
    second: bool,
    x: f32,
    y: f32,
    looks: IsoDirections,
}

struct Laid<'a, 't> {
    s: &'a mut Stage<'t>,
    one: Thing,
    other: Option<(Thing, bool)>,
}

impl Laid<'_, '_> {
    /// Something on the first table, or on the second.
    fn at(&mut self, second: bool, kind: &str, x: f32, y: f32, turn: i32) -> LuaResult<Option<pz_inventory::shared::ItemRef>> {
        let on = match &self.other {
            Some((other, _)) if second => other.at,
            _ => self.one.at,
        };
        self.s.set(kind, on, (x, y, self.one.top), turn)
    }

    fn put(&mut self, kind: &str, x: f32, y: f32, turn: i32) -> LuaResult<()> {
        self.at(false, kind, x, y, turn).map(|_| ())
    }

    /// Two people at each half, facing each other; who sat there: the first
    /// two always, seldom the others.
    fn seats(&self) -> Vec<Seat> {
        let along_x = self.other.as_ref().is_some_and(|o| o.1);
        let mut all = Vec::new();
        for (second, often) in [(false, [100, 100]), (true, [70, 50])] {
            for (i, often) in often.into_iter().enumerate() {
                if !percent(often) {
                    continue;
                }
                let near = i == 0;
                let (x, y, looks) = match (along_x, near) {
                    (true, true) => (0.65, 0.82, N),
                    (true, false) => (0.6, 0.42, S),
                    (false, true) => (0.88, 0.68, W),
                    (false, false) => (0.36, 0.58, E),
                };
                all.push(Seat { second, x, y, looks });
            }
        }
        all
    }

    /// Something to one side of somebody's plate (`right`, the hand) and
    /// `ahead` of it.
    fn beside(&mut self, seat: Seat, kind: &str, right: f32, ahead: f32) -> LuaResult<()> {
        let (dx, dy) = seat.looks.delta();
        let (dx, dy) = (dx as f32, dy as f32);
        let (x, y) = (seat.x + dx * ahead - dy * right, seat.y + dy * ahead + dx * right);
        self.at(seat.second, kind, x.clamp(0.03, 0.97), y.clamp(0.03, 0.97), turned(seat)).map(|_| ())
    }

    fn breakfast(&mut self) -> LuaResult<()> {
        for seat in self.seats() {
            let bowl = if one_in(2) && !one_in(4) { "Base.CerealBowl" } else { "Base.Bowl" };
            self.at(seat.second, bowl, seat.x, seat.y, roll(360))?;
            if one_in(3) {
                self.beside(seat, "Base.Spoon", 0.25, 0.02)?;
            }
        }
        self.at(true, "Base.Cereal", 0.33, 0.62, roll(360))?;
        self.at(false, "Base.Milk", 0.94, 0.6, roll(360))?;
        let more = ["Base.Orange", "Base.Banana", "Base.Apple", "Base.Coffee2"];
        self.at(true, pick(&more), 0.63, 0.62, roll(360)).map(|_| ())
    }

    fn dinner(&mut self) -> LuaResult<()> {
        let foods =
            ["Base.Chicken", "Base.PorkChop", "Base.Steak", "Base.Salmon", "Base.Pizza", "Base.MuttonChop", "Base.FishFillet"];
        for seat in self.seats() {
            let mut food = "Base.TVDinner";
            if !one_in(4) {
                food = pick(&foods);
                self.at(seat.second, "Base.Plate", seat.x, seat.y, turned(seat))?;
            }
            let top = self.one.top;
            self.one.top += 0.01;
            let served = self.at(seat.second, food, seat.x, seat.y, turned(seat));
            self.one.top = top;
            if let Some(food) = served? {
                as_loot::cook(&food);
            }
            self.beside(seat, pick(&["Base.GlassWine", "Base.GlassTumbler"]), 0.2, 0.2)?;
            self.beside(seat, if one_in(3) { "Base.KitchenKnife" } else { "Base.ButterKnife" }, 0.28, 0.0)?;
            self.beside(seat, "Base.Fork", -0.28, 0.0)?;
        }
        if one_in(2) {
            self.at(false, pick(&["Base.Salt", "Base.Pepper"]), 0.94, 0.62, roll(360))?;
        }
        if let 0..=2 = roll(5) {
            self.at(true, pick(&["Base.Mustard", "Base.Ketchup", "Base.Marinara"]), 0.48, 0.62, roll(360))?;
        }
        self.at(true, pick(&["Base.Wine", "Base.Wine2", "Base.WaterBottle", "Base.BeerBottle"]), 0.22, 0.6, roll(360))?;
        if one_in(3) {
            let empty = ["Base.WineEmpty", "Base.Wine2Empty", "Base.WaterBottleEmpty", "Base.BeerEmpty", "Base.BeerCan"];
            self.at(self.other.as_ref().is_some_and(|o| !o.1), pick(&empty), 0.9, 0.2, roll(360))?;
        }
        Ok(())
    }

    fn soup(&mut self) -> LuaResult<()> {
        for seat in self.seats() {
            self.at(seat.second, pick(&["Base.SoupBowl", "Base.Bowl"]), seat.x, seat.y, roll(360))?;
            if one_in(3) {
                self.beside(seat, "Base.Spoon", 0.28, 0.0)?;
            }
        }
        self.at(true, pick(&["Base.PotOfSoup", "Base.PotOfStew"]), 0.3, 0.6, roll(360))?;
        self.at(true, "Base.Spoon", 0.13, 0.82, roll(35))?;
        if one_in(3) {
            self.at(false, "Base.Salad", 0.94, 0.68, roll(360))?;
        }
        Ok(())
    }

    fn sewing(&mut self) -> LuaResult<()> {
        let any = |s: &mut Self, kind: &str, x: f32, y: f32| s.put(kind, x, y, roll(360));
        match roll(2) {
            0 => {
                let sock = || pick(&["Base.Socks_Ankle", "Base.Socks_Long"]);
                any(self, sock(), 0.48, 0.77)?;
                any(self, sock(), 0.66, 0.77)?;
                if one_in(3) {
                    any(self, sock(), 0.44, 0.47)?;
                }
                self.put("Base.SewingKit", 0.83, 0.48, between(75, 95))?;
                for (tool, y) in [("Base.Scissors", 0.6), ("Base.Thread", 0.91), ("Base.Needle", 0.56)] {
                    if one_in(2) {
                        self.put(tool, 0.93, y, between(75, 95))?;
                    }
                }
            }
            _ => {
                let jumpers = [
                    "Base.Jumper_TankTopDiamondTINT",
                    "Base.Jumper_PoloNeck",
                    "Base.Jumper_VNeck",
                    "Base.Jumper_RoundNeck",
                ];
                any(self, "Base.KnittingNeedles", 0.53, 0.62)?;
                any(self, pick(&jumpers), 0.69, 0.69)?;
                any(self, "Base.Yarn", 0.63, 0.95)?;
            }
        }
        self.put("Base.RippedSheets", 0.87, 0.91, 1)
    }

    fn electronics(&mut self) -> LuaResult<()> {
        let magazines = ["Base.ElectronicsMag1", "Base.ElectronicsMag2", "Base.ElectronicsMag3", "Base.ElectronicsMag5"];
        let repairs = [
            "Base.Torch",
            "Base.Remote",
            "Base.VideoGame",
            "Base.CordlessPhone",
            "Base.Headphones",
            "Base.HairDryer",
            "Base.HomeAlarm",
            "Base.CDplayer",
        ];
        self.put(pick(&magazines), 0.36, 0.79, roll(360))?;
        self.put("Base.ElectronicsScrap", 0.71, 0.82, roll(360))?;
        self.put("Base.Screwdriver", 0.36, 0.42, roll(360))?;
        self.put(pick(&repairs), 0.7, 0.43, roll(360))
    }

    fn cooking(&mut self) -> LuaResult<()> {
        let meat = pick(&["Base.Steak", "Base.MuttonChop", "Base.Smallbirdmeat", "Base.Chicken"]);
        self.put("Base.BakingTray", 0.7, 0.65, 1)?;
        self.put(meat, 0.53, 0.63, roll(360))?;
        self.put(meat, 0.84, 0.63, roll(360))?;
        self.put(pick(&["Base.Pepper", "Base.Salt"]), 0.49, 0.94, roll(360))?;
        self.put("Base.KitchenKnife", 0.49, 0.29, 1)?;
        self.put(pick(&["Base.BellPepper", "Base.Broccoli", "Base.Carrots", "Base.Tomato"]), 0.77, 0.97, 70)
    }

    fn butcher(&mut self) -> LuaResult<()> {
        let (animal, meat) = pick(&[
            ("Base.DeadBird", "Base.Smallbirdmeat"),
            ("Base.DeadSquirrel", "Base.Smallanimalmeat"),
            ("Base.BaitFish", "Base.FishFillet"),
            ("Base.DeadRabbit", "Base.Rabbitmeat"),
        ]);
        self.put(animal, 0.45, 0.64, 1)?;
        self.put(meat, 0.83, 0.85, roll(360))?;
        self.put("Base.KitchenKnife", 0.74, 0.45, roll(360))
    }

    fn sandwich(&mut self) -> LuaResult<()> {
        self.put("Base.Bread", 0.8, 0.73, roll(360))?;
        self.put("Base.BreadSlices", 0.55, 0.7, roll(360))?;
        self.put("Base.BreadKnife", 0.65, 0.41, roll(30))?;
        self.put("Base.PeanutButter", 0.45, 0.48, roll(360))?;
        self.put(pick(&["Base.JamFruit", "Base.JamMarmalade"]), 0.35, 0.84, roll(360))
    }

    fn drinks(&mut self) -> LuaResult<()> {
        for (x, y) in [(0.54, 0.74), (0.73, 0.8), (0.55, 0.57), (0.7, 0.34), (0.87, 0.69), (0.48, 0.27), (0.84, 0.53)] {
            self.put("Base.PlasticCup", x, y, roll(360))?;
        }
        if one_in(3) {
            self.put(pick(&["Base.Crisps", "Base.Crisps2", "Base.Crisps3", "Base.Crisps4"]), 0.87, 0.86, roll(360))?;
        }
        self.put("Base.CigaretteSingle", 0.41, 0.84, roll(360))?;
        self.put("Base.CigaretteSingle", 0.58, 0.95, roll(360))
    }
}

/// How their cutlery lies.
fn turned(seat: Seat) -> i32 {
    let straight = match seat.looks {
        N => 270,
        S => 90,
        W => 180,
        _ => 0,
    };
    straight + between(-10, 10)
}
