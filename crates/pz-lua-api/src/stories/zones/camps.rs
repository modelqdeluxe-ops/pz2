//! Those who slept out there.

use super::super::cars::Car;
use super::*;

pub(super) const COOLER: &[&str] = &[
    "Base.Pop",
    "Base.Pop2",
    "Base.BeefJerky",
    "Base.Ham",
    "Base.WaterBottle",
    "Base.BeerCan",
    "Base.BeerCan",
    "Base.BeerCan",
    "Base.BeerCan",
    "Base.Smore",
    "Base.WineBox",
    "Base.Marshmallows",
    "Base.HotdogPack",
    "Base.BunsHotdog",
];
const CAMP: &[&str] = &[
    "Base.Crisps",
    "Base.Crisps2",
    "Base.Crisps3",
    "Base.Crisps4",
    "Base.Pop",
    "Base.Pop2",
    "Base.WaterBottle",
    "Base.CannedSardines",
    "Base.CannedChili",
    "Base.CannedBolognese",
    "Base.CannedCornedBeef",
    "Base.TinnedSoup",
    "Base.TinnedBeans",
    "Base.TunaTin",
    "Base.Whiskey",
    "Base.BeerBottle",
    "Base.BeerCan",
    "Base.BeerCan",
    "Base.Lantern_Propane",
    "Base.Bag_PicnicBasket",
    "Base.GuitarAcoustic",
    "Base.HandAxe",
    "Base.FirewoodBundle",
];
const ON_THE_FIRE: &[&str] =
    &["Base.WaterPotRice", "Base.Pot", "Base.WaterSaucepanRice", "Base.WaterSaucepanPasta", "Base.PotOfStew"];

fn hikers() -> &'static str {
    if one_in(2) { "Backpacker" } else { "Camper" }
}

/// Clears the place, makes a fire and puts something on it.
fn fire(s: &mut Stage<'_>, spot: &Spot, made: fn(&mut Stage<'_>, At) -> LuaResult<()>, on_it: &[&str]) -> LuaResult<()> {
    spot.cleared(s)?;
    s.clean_around(spot.middle())?;
    made(s, spot.middle())?;
    if !on_it.is_empty() {
        s.drop(spot.middle(), pick(on_it))?;
    }
    Ok(())
}

pub(super) fn forest(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    fire(s, spot, |s, at| s.fire_or_pit(at), ON_THE_FIRE)?;
    let (x, y) = spot.tents(s)?;
    if percent(30) {
        s.tent(spot.at(x + 3, y - 2), true)?;
    }
    s.tile(spot.at(2, 0), "furniture_seating_outdoor_01_19", false)?;
    spot.packed(s, "Base.Cooler", between(2, 5), COOLER)?;
    spot.strewn(s, between(3, 7), CAMP)?;
    spot.group(s, between(1, 3), Some(hikers()), None).map(|_| ())
}

/// A camp where all but one are dead, and that one is eating.
pub(super) fn eaten(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    fire(s, spot, |s, at| s.fire_or_pit(at), ON_THE_FIRE)?;
    let mut x = 0;
    for i in 0..if one_in(2) { 5 } else { 4 } {
        s.tent(spot.at(x - 4 + i, -2), true)?;
        x += between(1, 3);
    }
    spot.packed(s, "Base.Cooler", between(2, 5), COOLER)?;
    spot.strewn(s, between(3, 7), CAMP)?;
    let outfit = hikers();
    let last = spot.group(s, 1, Some(outfit), None)?.into_iter().next();
    let dead = |s: &mut Stage<'_>, at: At| -> LuaResult<Option<DeadBodyRef>> {
        let body = s.body(at, &Body { blood: between(5, 10), outfit: Some(outfit), ..Default::default() })?;
        if body.is_some() {
            s.blood(at, 10)?;
        }
        Ok(body)
    };
    for _ in 0..between(3, 7) {
        if let Some(at) = spot.bare(s)? {
            dead(s, at)?;
        }
    }
    if let (Some(body), Some(who)) = (dead(s, spot.at(0, 3))?, last) {
        s.feeds(&who, &body);
    }
    Ok(())
}

/// Benches or logs around a fire that others will use again.
pub(super) fn campsite(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let middle = spot.middle();
    if !there(middle) {
        return Ok(());
    }
    s.clean_around(middle)?;
    let kind = pick(&[Fire::Camp, Fire::Pit, Fire::CookingPit]);
    s.fire(middle, kind)?;
    let fancy = kind == Fire::CookingPit;
    if one_in(2) {
        s.drop(middle, "Base.TinCanEmpty")?;
    }
    let bench = if one_in(3) {
        [["furniture_seating_outdoor_01_20", "furniture_seating_outdoor_01_21"], ["furniture_seating_outdoor_01_23", "furniture_seating_outdoor_01_22"]]
    } else {
        [["crafted_02_58", "crafted_02_59"], ["crafted_02_57", "crafted_02_56"]]
    };
    let mut benches = false;
    for (at, along_x) in [((-1, -2), true), ((-1, 2), true), ((-2, 0), false), ((2, 0), false)] {
        if one_in(3) {
            benches = true;
            two(s, spot, at, along_x, bench[usize::from(!along_x)])?;
        }
    }
    let mut logs = 0;
    for (at, along_x) in [((-1, -4), true), ((-4, 0), false), ((-1, 4), true), ((4, 0), false)] {
        if logs < 2 && one_in(3) {
            logs += 1;
            two(s, spot, at, along_x, if along_x { ["camping_01_28", "camping_01_29"] } else { ["camping_01_35", "camping_01_34"] })?;
        }
    }
    let away = |at: At| (at.0 - middle.0).abs() > 1 || (at.1 - middle.1).abs() > 1;
    if (fancy || benches) && one_in(3) {
        if let Some(at) = spot.bare(s)?.filter(|at| away(*at)) {
            s.tile(at, &format!("camping_01_6{}", 4 + roll(4)), true)?;
        }
    }
    if fancy && benches && one_in(3) {
        if let Some(at) = spot.bare(s)?.filter(|at| away(*at)) {
            s.tile(at, "trashcontainers_01_16", true)?;
        }
    }
    Ok(())
}

/// Something of two pieces, one after the other.
fn two(s: &mut Stage<'_>, spot: &Spot, (x, y): (i32, i32), along_x: bool, [first, second]: [&str; 2]) -> LuaResult<()> {
    s.tile(spot.at(x, y), first, true)?;
    let next = if along_x { (x + 1, y) } else { (x, y + 1) };
    s.tile(spot.at(next.0, next.1), second, true)
}

pub(super) fn charcoal(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let middle = spot.middle();
    if !there(middle) {
        return Ok(());
    }
    s.clean_around(middle)?;
    s.charcoal_burner(middle)?;
    let far = |a: At, b: At| (a.0 - b.0).abs() > 1 || (a.1 - b.1).abs() > 1;
    let Some(logs) = spot.bare(s)? else { return Ok(()) };
    s.earth(logs)?;
    let mut tool_at = None;
    if far(logs, middle) {
        s.clean_around(logs)?;
        // It is drawn again for each one.
        let mut i = 0;
        while i < roll(10) {
            s.drop(logs, "Base.Log")?;
            i += 1;
        }
        let at = beside(logs, any_way());
        if there(at) && one_in(2) {
            s.earth(at)?;
            s.drop(at, pick(&["Base.GardenSaw", "Base.HandAxeForged", "Base.WoodAxeForged"]))?;
            tool_at = Some(at);
        }
    }
    let Some(coal) = spot.bare(s)? else { return Ok(()) };
    s.earth(coal)?;
    if far(coal, middle) && far(coal, logs) && tool_at.is_none_or(|at| far(coal, at)) {
        s.clean_around(coal)?;
        let mut i = 0;
        while i < roll(51) {
            s.drop(coal, "Base.CharcoalCrafted")?;
            i += 1;
        }
    }
    Ok(())
}

pub(super) fn hermit(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    const CLUTTER: &[&str] = &[
        "Base.TinCanEmpty",
        "Base.TreeBranch2",
        "Base.Log",
        "Base.Twigs",
        "Base.DoubleBarrelShotgun",
        "Base.WhiskeyEmpty",
        "Base.Hat_Raccoon",
        "Base.DeadRabbit",
        "Base.DeadSquirrel",
        "Base.KnifePocket",
        "Base.BucketWaterFull",
        "Base.CraftedFishingRodTwineLine",
        "Base.Lantern_Hurricane",
        "Base.MetalCup",
        "Base.Broom_Twig",
        "Base.FirewoodBundle",
    ];
    const BAG: &[&str] = &[
        "Base.Matches",
        "Base.Matchbox",
        "Base.TinnedBeans",
        "Base.Dogfood",
        "Base.Acorn",
        "Base.Dandelions",
        "Base.Nettles",
        "Base.Thistle",
        "Base.Rosehips",
        "Base.TinOpener",
        "Base.Twigs",
        "Base.Whiskey",
        "Base.DeadRabbit",
        "Base.DeadSquirrel",
        "Base.KnifePocket",
        "Base.CigaretteRolled",
        "Base.CigaretteRollingPapers",
        "Base.TobaccoLoose",
        "Base.HerbalistMag",
        "Base.Twine",
    ];
    const POTS: &[&str] = &[
        "Base.WaterPot",
        "Base.PotForged",
        "Base.PotOfStew",
        "Base.OpenBeans",
        "Base.DogfoodOpen",
        "Base.PanForged",
        "Base.PotForged",
        "Base.PanForged",
    ];
    fire(s, spot, |s, at| s.simple_fire(at), POTS)?;
    if one_in(10) {
        s.drop(spot.middle(), "Base.FireplacePoker")?;
    }
    spot.bed(s, |s, at, north| s.shelter(at, north))?;
    let mut clutter = CLUTTER.to_vec();
    clutter.push(if one_in(2) { "Base.Violin" } else { "Base.Banjo" });
    for _ in 0..between(2, 5) {
        if let Some(at) = spot.free(s)? {
            s.drop(at, pick(&clutter))?;
        }
    }
    if let Some(at) = spot.free(s)? {
        s.zombies_at(at, 1, Some("Hobbo"), None)?;
    }
    spot.packed(s, "Base.EmptySandbag", between(2, 5), BAG)
}

pub(super) fn hoedown(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    const BAG: &[&str] =
        &["Base.Whiskey", "Base.BeerCan", "Base.BeerBottle", "Base.CigaretteSingle", "Base.Matches", "Base.ChickenFried"];
    fire(s, spot, |s, at| s.simple_fire(at), &[])?;
    for _ in 0..between(1, 3) {
        if let Some(at) = spot.bare(s)? {
            s.tile(at, "location_restaurant_bar_01_26", false)?;
        }
    }
    spot.littered(s, between(3, 7), "hoedownClutter")?;
    spot.group(s, between(3, 5), Some("Farmer"), None)?;
    if one_in(2) {
        spot.packed(s, "Base.EmptySandbag", between(2, 5), BAG)?;
    }
    if one_in(2) {
        if let Some(v) = s.car_on(spot.corner(), None, Car::of("Base.PickUpTruck"))? {
            crate::keys::in_glove_box(s.t, &v)?;
        }
    }
    Ok(())
}

pub(super) fn hunters(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    const CLUTTER: &[&str] = &[
        "Base.VarmintRifle",
        "Base.556Box",
        "Base.HuntingRifle",
        "Base.308Box",
        "Base.Shotgun",
        "Base.ShotgunShellsBox",
        "Base.DoubleBarrelShotgun",
        "Base.AssaultRifle",
        "Base.556Box",
        "Base.Lantern_Propane",
        "Base.Bag_RifleCaseCloth",
        "Base.Bag_RifleCaseCloth2",
        "Base.Bag_ShotgunCaseCloth",
        "Base.RifleCase4",
        "Base.Bag_AmmoBox_Hunting",
        "Base.HandAxe",
    ];
    fire(s, spot, |s, at| s.simple_fire(at), &[])?;
    let car = pick(&["Base.OffRoad", "Base.PickUpVan", "Base.PickUpTruck", "Base.PickUpVan_Camo", "Base.PickUpTruck_Camo"]);
    if let Some(v) = s.car_on(spot.corner(), None, Car::of(car).with("Hunter"))? {
        s.unlocked(&v)?;
    }
    let (x, y) = spot.tents(s)?;
    if percent(30) {
        s.tent(spot.at(x + 3, y - 2), true)?;
    }
    spot.strewn(s, between(2, 5), CLUTTER)?;
    spot.group(s, between(2, 5), Some("Hunter"), Some(0))?;
    if one_in(2) {
        if let Some(at) = spot.bare(s)? {
            let (breed, kind) = pick(&[("whitetailed", "doe"), ("whitetailed", "buck"), ("meleagris", "turkeyhen"), ("meleagris", "gobblers")]);
            s.dead_animal(at, kind, breed)?;
        }
    }
    Ok(())
}

pub(super) fn mattress(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    let north = !one_in(2);
    let (x, y) = (between(-1, 2), between(-1, 2));
    s.mattress(if north { spot.at(x, y - 3) } else { spot.at(x - 3, y) }, north)?;
    spot.littered(s, between(3, 7), "nastyMattressClutter")
}

pub(super) fn old_fire(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    let middle = spot.middle();
    if !there(middle) {
        return Ok(());
    }
    s.clean_around(middle)?;
    s.any_fire(middle)?;
    if one_in(2) {
        s.drop(beside(middle, any_way()), "Base.TinCanEmpty")?;
    }
    if one_in(2) {
        s.drop(beside(middle, any_way()), pick(&["Base.PanForged", "Base.PotForged"]))?;
    }
    Ok(())
}

pub(super) fn old_shelter(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    let middle = spot.middle();
    let fire = one_in(2);
    if fire {
        s.clean_around(middle)?;
        s.simple_fire(middle)?;
    }
    spot.bed(s, |s, at, north| s.shelter(at, north))?;
    if one_in(4) {
        return Ok(());
    }
    if one_in(2) {
        s.drop(middle, "Base.TinCanEmpty")?;
    }
    if fire && one_in(2) {
        s.drop(middle, pick(&["Base.PanForged", "Base.PotForged"]))?;
    }
    if !one_in(3) {
        if let Some(at) = spot.free(s)? {
            s.litter(at, "oldShelterClutter")?;
        }
    }
    Ok(())
}

pub(super) fn rockers(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    const CLUTTER: &[&str] = &[
        "Base.Whiskey",
        "Base.BeerBottle",
        "Base.BeerCan",
        "Base.HottieZ",
        "Base.WhiskeyEmpty",
        "Base.BeerCanEmpty",
        "Base.BeerEmpty",
        "Base.PlasticCup",
        "Base.SmashedBottle",
        "Base.CigaretteSingle",
        "Base.GuitarAcoustic",
        "Base.Cooler_Beer",
        "Base.CanPipe",
    ];
    const BAG: &[&str] = &[
        "Base.Whiskey",
        "Base.BeerCan",
        "Base.BeerBottle",
        "Base.CigaretteSingle",
        "Base.LighterDisposable",
        "Base.CigaretteRollingPapers",
    ];
    let (who, bag, car) = pick(&[
        ("Rocker", "Base.Bag_Schoolbag", "Base.PickUpTruck"),
        ("Punk", "Base.Bag_Schoolbag_Patches", "Base.VanSeats"),
        ("Redneck", "Base.Cooler", "Base.OffRoad"),
        ("Backpacker", "Base.Bag_Schoolbag_Travel", "Base.VanSeats"),
    ]);
    fire(s, spot, |s, at| s.fire_or_pit(at), &["Base.BeerCanEmpty", "Base.BeerEmpty", "Base.SmashedBottle"])?;
    s.radio(spot.at(2, 0), "appliances_radio_01_8")?;
    if !one_in(4) {
        let (x, y) = (between(-1, 2), between(-1, 2));
        s.tent_or_bag(spot.at(x - 3, y), false)?;
        if percent(70) {
            s.tent_or_bag(spot.at(x, y - 3), true)?;
        }
        if percent(70) {
            s.tent_or_bag(spot.at(x + 3, y - 2), true)?;
        }
    }
    spot.group(s, between(3, 8), Some(who), Some(50))?;
    if !one_in(3) {
        if let Some(v) = s.car_on(spot.corner(), None, Car::of(car))? {
            s.unlocked(&v)?;
        }
    }
    if who != "Backpacker" && one_in(2) {
        for _ in 0..between(1, 3) {
            if let Some(at) = spot.bare(s)?.filter(|at| *at != spot.middle()) {
                s.tile(at, "construction_01_5", false)?;
            }
        }
    }
    for _ in 0..between(3, 7) {
        if let Some(at) = spot.empty(s)? {
            s.drop(at, pick(CLUTTER))?;
        }
    }
    if one_in(2) {
        if let (Some(bag), Some(at)) = (s.holding(bag, between(2, 5), BAG)?, spot.empty(s)?) {
            s.drop_item(at, &bag, false)?;
        }
    }
    Ok(())
}

/// Those who left home and got no further than this.
pub(super) fn sad(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    fire(s, spot, |s, at| s.fire(at, Fire::Camp), &[])?;
    let (x, y) = (between(-1, 2), between(-1, 2));
    let mut beds = 0;
    for (dx, dy, north) in [(-1, -3, true), (2, -2, true), (3, 3, false)] {
        if percent(60) {
            s.tent_or_bag(spot.at(x + dx, y + dy), north)?;
            beds += 1;
        }
    }
    if beds < 1 || percent(60) {
        s.tent_or_bag(spot.at(x - 3, y), false)?;
        beds += 1;
    }
    if one_in(2) {
        let kind = pick(&["Base.CarStationWagon", "Base.SUV", "Base.CarNormal", "Base.CarStationWagon2"]);
        let car = Car { zone: Some("medium"), ..Car::of(kind).with("Evacuee") };
        if let Some(v) = s.car_on(spot.corner(), None, car)? {
            s.unlocked(&v)?;
            if one_in(2) {
                crate::keys::in_glove_box(s.t, &v)?;
            }
        }
        beds += 1;
    }
    spot.littered(s, between(1, 5) + beds, "sadCampsiteClutter")?;
    let outfit = pick(&["Evacuee", "Retiree", "Student", "Generic01", "Generic02", "Generic03", "Generic04", "Generic05"]);
    spot.people(s, between(1 + beds / 2, 2 + beds), outfit, None)
}

pub(super) fn survivalist(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    fire(s, spot, |s, at| s.simple_fire(at), &[])?;
    spot.bed(s, |s, at, north| s.shelter(at, north))?;
    spot.littered(s, between(2, 5), "survivalistCampsiteClutter")?;
    spot.people(s, 1, pick(&["Survivalist", "Survivalist02", "Survivalist03", "Survivalist04"]), None)?;
    for bag in [
        "Base.Bag_FoodCanned",
        "Base.Bag_SurvivorBag",
        "Base.Bag_WeaponBag",
        "Base.Bag_MedicalBag",
        "Base.Bag_Sheriff",
        "Base.Bag_ProtectiveCaseBulky_Survivalist",
        "Base.Bag_ProtectiveCaseBulkyAmmo",
    ] {
        if one_in(4) {
            if let Some(at) = spot.bare(s)? {
                s.drop(at, bag)?;
            }
        }
    }
    if one_in(2) {
        let kind = pick(&[
            "Base.OffRoad",
            "Base.SUV",
            "Base.PickUpVan",
            "Base.PickUpTruck",
            "Base.PickUpVan_Camo",
            "Base.PickUpTruck_Camo",
        ]);
        if let Some(v) = s.car_on(spot.corner(), None, Car::of(kind).with("Survivalist"))? {
            s.unlocked(&v)?;
            match roll(3) {
                0 => {
                    let v = pz_vehicles::lua::vehicle_value(&v);
                    s.call(&v, "setHotwired", &[Value::Bool(true)])?;
                }
                1 => crate::keys::in_glove_box(s.t, &v)?,
                _ => {}
            }
        }
    }
    Ok(())
}

pub(super) fn trappers(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    fire(s, spot, |s, at| s.simple_fire(at), &[])?;
    spot.tents(s)?;
    for _ in 0..between(2, 5) {
        if let Some(at) = spot.bare(s)? {
            s.tile(at, &format!("constructedobjects_01_{}", pick(&[3, 4, 7, 8, 11, 13, 16])), false)?;
        }
    }
    spot.group(s, between(2, 5), Some("Hunter"), Some(0)).map(|_| ())
}

/// Down by the river.
pub(super) fn van(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    const BRIEFCASE: &[&str] = &[
        "Base.HottieZ",
        "Base.Socks_Ankle_Black",
        "Base.Boxers_White",
        "Base.Whiskey",
        "Base.BeerCan",
        "Base.BeerBottle",
        "Base.BeefJerky",
        "Base.TVDinner",
        "Base.BeefJerky",
        "Base.Hotdog",
        "Base.Burger",
        "Base.BaloneySlice",
        "Base.Mustard",
        "Base.Coffee2",
        "Base.Suit_Jacket",
        "Base.Suit_JacketTINT",
        "Base.Trousers_Suit",
        "Base.Tie_Full",
        "Base.ToiletPaper",
        "Base.Shirt_FormalWhite_ShortSleeve",
        "Base.Shirt_FormalWhite",
        "Base.Paperwork",
        "Base.Paperback_SelfHelp",
        "Base.PokerChips",
    ];
    spot.cleared(s)?;
    s.fire(spot.middle(), Fire::Camp)?;
    s.tile(spot.at(0, -2), "furniture_seating_indoor_01_60", false)?;
    s.tile(spot.at(-1, 2), "carpentry_02_76", false)?;
    s.tile(spot.at(0, 2), "carpentry_02_77", false)?;
    spot.packed(s, "Base.Briefcase", between(2, 5), BRIEFCASE)?;
    spot.littered(s, between(2, 5), "vanCampClutter")?;
    spot.people(s, 1, "OfficeWorker", Some(0))?;
    if let Some(v) = s.car_on(spot.corner(), None, Car::of("Base.Van"))? {
        s.unlocked(&v)?;
    }
    Ok(())
}
