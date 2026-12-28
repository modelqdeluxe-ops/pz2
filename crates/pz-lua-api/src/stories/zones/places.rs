//! What was going on out there that day.

use super::super::cars::Car;
use super::*;

/// A breed, its female and its male.
type Breed = (&'static str, &'static str, &'static str);

const BREEDS: [Breed; 10] = [
    ("rhodeisland", "hen", "cockerel"),
    ("leghorn", "hen", "cockerel"),
    ("angus", "cow", "bull"),
    ("simmental", "cow", "bull"),
    ("holstein", "cow", "bull"),
    ("landrace", "sow", "boar"),
    ("largeblack", "sow", "boar"),
    ("suffolk", "ewe", "ram"),
    ("rambouillet", "ewe", "ram"),
    ("friesian", "ewe", "ram"),
];

impl Stage<'_> {
    /// One that a hunter got, or that nobody was looking after.
    pub(super) fn dead_animal(&mut self, at: At, kind: &str, breed: &str) -> LuaResult<()> {
        if !there(at) {
            return Ok(());
        }
        let animal = ranch::animal(self.t, at, kind, Some(breed))?;
        self.call(&animal, "setHealth", &[Value::from(0.0)]).map(|_| ())
    }

    /// The clothes of somebody who was killed.
    pub(super) fn torn_clothes(&mut self, body: &DeadBodyRef) -> LuaResult<()> {
        let Some(clothes) = pockets(body) else { return Ok(()) };
        let clothes = clothes.borrow().items.clone();
        for item in clothes {
            crate::bind_items::as_loot::clothes(self.t, &item, 0, 25, 50, 50)?;
        }
        Ok(())
    }

    pub(super) fn radio(&mut self, at: At, picture: &str) -> LuaResult<()> {
        if there(at) {
            self.made("IsoRadio", at, picture, false)?;
        }
        Ok(())
    }

    fn hurries(&mut self, animal: &Value) -> LuaResult<()> {
        self.call(animal, "setStateEventDelayTimer", &[Value::from(0.0)]).map(|_| ())
    }

    fn covered_in_blood(&mut self, item: &ItemRef) -> LuaResult<()> {
        let value = item_value(item);
        self.call(&value, "setBloodLevel", &[Value::from(1.0)])?;
        self.call(&value, "randomizeGeneralCondition", &[]).map(|_| ())
    }
}

/// A farm animal that somebody left tied to a stake.
pub(super) fn tied(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let (breed, cow, bull) = pick(&BREEDS[2..]);
    let (Some(at), Some(stake)) = (spot.empty(s)?, spot.empty(s)?) else { return Ok(()) };
    let animal = ranch::animal(s.t, at, if one_in(5) { bull } else { cow }, Some(breed))?;
    let picture = "location_community_cemetary_01_31";
    s.tile(stake, picture, false)?;
    let stake = things(stake)?.into_iter().rev().find(|o| o.sprite == picture);
    if let (Some(stake), false) = (stake, animal.is_nil()) {
        let data = s.call(&animal, "getData", &[])?;
        s.call(&data, "setAttachedTree", &[stake.value()?])?;
    }
    Ok(())
}

pub(super) fn escaped(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let (breed, cow, bull) = pick(&BREEDS);
    let kind = if one_in(5) { bull } else { cow };
    let Some(at) = spot.empty(s)? else { return Ok(()) };
    let animal = ranch::animal(s.t, at, kind, Some(breed))?;
    if one_in(3) {
        s.hurries(&animal)?;
    }
    Ok(())
}

pub(super) fn herd(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let (breed, cow, bull) = pick(&BREEDS);
    for i in 0..=between(1, 6) {
        let Some(at) = spot.empty(s)? else { return Ok(()) };
        let animal = ranch::animal(s.t, at, if i == 0 { bull } else { cow }, Some(breed))?;
        if i > 0 && one_in(2) {
            s.hurries(&animal)?;
        }
    }
    Ok(())
}

pub(super) fn barbecue(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let middle = spot.middle();
    if one_in(2) {
        s.barbecue(middle, "appliances_cooking_01_35")?;
    } else {
        s.clean_around(middle)?;
        s.fire(middle, Fire::CookingPit)?;
    }
    spot.chairs(s, between(1, 4))?;
    spot.packed(s, "Base.Cooler", between(4, 8), camps::COOLER)?;
    spot.littered(s, between(3, 7), "bbqClutter")?;
    spot.people(s, between(2, 7), "Tourist", None)?;
    spot.people(s, 1, "Meat_Master", None)
}

pub(super) fn beach(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let middle = spot.middle();
    if one_in(2) {
        s.clean_around(middle)?;
        if one_in(2) {
            s.tile(middle, "camping_01_6", false)?;
        } else {
            s.fire(middle, Fire::CookingPit)?;
        }
    }
    for _ in 0..between(1, 4) {
        // A deck chair is two squares long.
        let (one, other, way) = pick(&[(25, 24, S), (26, 27, E), (28, 29, N), (31, 30, W)]);
        if let Some(at) = spot.bare(s)? {
            s.tile(at, &format!("furniture_seating_outdoor_01_{one}"), false)?;
            s.tile(beside(at, way), &format!("furniture_seating_outdoor_01_{other}"), false)?;
        }
    }
    spot.chairs(s, between(1, 3))?;
    spot.packed(s, "Base.Cooler", between(4, 8), camps::COOLER)?;
    spot.littered(s, between(3, 7), "beachPartyClutter")?;
    spot.people(s, between(3, 8), "Swimmer", None)?;
    spot.people(s, between(1, 3), "Tourist", None)
}

pub(super) fn baseball(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let teams = ["BaseballPlayer_KY", "BaseballPlayer_Rangers", "BaseballPlayer_Z"];
    let first = roll(3) as usize;
    let second = (first + between(1, 3) as usize) % 3;
    for _ in 0..20 {
        for (n, kind) in [(4, "Base.BaseballBat"), (6, "Base.Baseball")] {
            if one_in(n) {
                if let Some(at) = spot.free(s)? {
                    s.drop(at, kind)?;
                }
            }
        }
    }
    for _ in 0..10 {
        for team in [first, second] {
            if let Some(at) = spot.free(s)? {
                s.zombies_at(at, 1, Some(teams[team]), Some(0))?;
            }
        }
    }
    Ok(())
}

pub(super) fn wreck(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    s.car_on(spot.corner(), None, Car::from("normalburnt"))?;
    if one_in(2) {
        spot.strewn(s, between(2, 5), &["Base.BeerCanEmpty", "Base.BeerEmpty", "Base.SmashedBottle"])?;
    }
    Ok(())
}

/// Somebody was burying the others.
pub(super) fn graves(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let along_x = one_in(2);
    let (x, y, ..) = spot.place;
    let z = spot.z;
    // `i` along the row of graves, `j` from its head.
    let at = |i: i32, j: i32| if along_x { (x + 1 + i, y + j, z) } else { (x + j, y + 1 + i, z) };
    let picture = |n: i32| format!("location_community_cemetary_01_{n}");
    let (head, open, shut) = if along_x { (22, [35, 34], [43, 42]) } else { (23, [32, 33], [40, 41]) };
    for i in 0..between(3, 7) {
        s.tile(at(i, 2), &picture(head), false)?;
        let grave = if i == 2 { open } else { shut };
        s.tile(at(i, 3), &picture(grave[0]), false)?;
        s.tile(at(i, 4), &picture(grave[1]), false)?;
        if i != 2 && one_in(2) {
            s.tile(at(i, 6), &format!("vegetation_ornamental_01_{}", between(16, 19)), false)?;
        }
    }
    let beside_it = at(2, 5);
    s.drop((beside_it.0 + 1, beside_it.1 + 1, z), "Base.Shovel")?;
    if let Some(who) = spot.group(s, 1, None, None)?.into_iter().next() {
        if let Some(body) = s.body(beside_it, &Body { blood: between(7, 12), ..Default::default() })? {
            s.blood(beside_it, 10)?;
            s.feeds(&who, &body);
        }
    }
    spot.strewn(s, 1, &["Base.WhiskeyEmpty"])?;
    spot.strewn(s, 1, &["Base.WineEmpty"])
}

pub(super) fn fishing(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    const FISH: &[&str] = &[
        "Base.BlueCatfish",
        "Base.ChannelCatfish",
        "Base.FlatheadCatfish",
        "Base.LargemouthBass",
        "Base.SmallmouthBass",
        "Base.WhiteBass",
        "Base.StripedBass",
        "Base.SpottedBass",
        "Base.YellowPerch",
        "Base.WhiteCrappie",
        "Base.BlackCrappie",
        "Base.BaitFish",
    ];
    const TACKLE: &[&str] = &[
        "Base.Bobber",
        "Base.Bobber",
        "Base.JigLure",
        "Base.JigLure",
        "Base.MinnowLure",
        "Base.MinnowLure",
        "Base.FishingHook",
        "Base.FishingHook",
        "Base.FishingHookBox",
        "Base.FishingLine",
        "Base.FishingLine",
        "Base.PremiumFishingLine",
        "Base.FishingNet",
        "Base.FishingNet",
        "Base.Worm",
        "Base.Worm",
        "Base.Worm",
        "Base.Worm",
        "Base.Worm",
    ];
    spot.cleared(s)?;
    let (x, y, ..) = spot.place;
    s.car_on((x, y, spot.z), None, Car::of("Base.PickUpTruck").with("Fisherman"))?;
    spot.chairs(s, between(1, 3))?;
    spot.packed(s, "Base.Cooler", between(4, 10), FISH)?;
    spot.packed(s, "Base.Tacklebox", between(3, 8), TACKLE)?;
    spot.strewn(s, between(2, 5), &["Base.FishingRod"])?;
    spot.group(s, between(2, 5), Some("Fisherman"), Some(0)).map(|_| ())
}

/// The pigs got out.
pub(super) fn hogs(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    let Some(at) = spot.bare(s)? else { return Ok(()) };
    if s.remains(at, true)?.is_none() {
        return Ok(());
    }
    s.blood(at, 20)?;
    for (n, at) in [(1, at), (3, beside(at, any_way())), (4, beside(at, any_way()))] {
        if one_in(n) && there(at) && (n == 1 || s.square(at, "isFree", &[Value::Bool(true)])?.truthy()) {
            ranch::animal(s.t, at, pick(&["boar", "sow"]), Some(pick(&["largeblack", "landrace"])))?;
            s.blood(at, between(7, 12))?;
        }
    }
    Ok(())
}

pub(super) fn murder(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    let middle = spot.middle();
    let body = Body { blood: roll(100), crawler: 10, female: Some(0), ..Default::default() };
    if let Some(body) = s.body(middle, &body)? {
        s.blood(middle, 20)?;
        s.torn_clothes(&body)?;
    }
    if one_in(2) {
        s.car_on(spot.corner(), None, Car::from("normalburnt"))?;
        if one_in(2) {
            spot.strewn(s, 1, &["Base.EmptyPetrolCan"])?;
        }
    }
    if one_in(2) {
        if let Some((x, y, z)) = spot.bare(s)? {
            s.tile((x, y, z), "location_community_cemetary_01_32", false)?;
            s.tile((x + 1, y, z), "location_community_cemetary_01_33", false)?;
            s.drop((x, y + 2, z), "Base.Shovel")?;
        }
    }
    for _ in 0..between(2, 5) {
        let Some(at) = spot.bare(s)? else { continue };
        s.blood(at, between(15, 20))?;
        let Some(kind) = some("murderSceneClutter") else { continue };
        let Some(item) = s.make(&kind)? else { continue };
        if crate::bind_items::as_loot::is_weapon(&item) {
            s.covered_in_blood(&item)?;
        }
        crate::bind_items::as_loot::clothes(s.t, &item, 25, 50, 100, 0)?;
        crate::bind_items::as_loot::clothes(s.t, &item, 0, 0, 100, 0)?;
        if crate::bind_items::as_loot::is_drainable(&item) {
            crate::bind_items::as_loot::randomize_uses(&item);
        }
        s.drop_item(at, &item, false)?;
    }
    spot.group(s, 3, Some("MobCasual"), Some(0)).map(|_| ())
}

pub(super) fn festival(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    for _ in 0..between(20, 50) {
        if let Some(at) = spot.anywhere(s)? {
            s.drop(at, pick(&["Base.BeerCan", "Base.BeerBottle", "Base.BeerCanEmpty", "Base.BeerEmpty"]))?;
        }
    }
    Ok(())
}

pub(super) fn stage(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let guitar = || if one_in(4) { "Base.GuitarAcoustic" } else { "Base.GuitarElectric" };
    let things = [
        (1, guitar()),
        (2, "Base.GuitarPick"),
        (1, guitar()),
        (2, "Base.GuitarPick"),
        (1, "Base.GuitarElectricBass"),
        (6, "Base.Keytar"),
        (1, "Base.Speaker"),
        (1, "Base.Speaker"),
        (1, "Base.Drumstick"),
        (1, "Base.Bag_ProtectiveCaseBulky_Audio"),
        (2, "Base.GuitarElectricNeck_Broken"),
        (2, "Base.GuitarElectricBassNeck_Broken"),
    ];
    for (n, kind) in things {
        if one_in(n) {
            if let Some(at) = spot.anywhere(s)? {
                s.drop(at, kind)?;
            }
        }
    }
    for female in [0, 0, 0, 0, 100] {
        if let Some(at) = spot.anywhere(s)? {
            s.zombies_at(at, 1, Some("Punk"), Some(female))?;
        }
    }
    Ok(())
}

pub(super) fn occult(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    let middle = spot.middle();
    if !there(middle) {
        return Ok(());
    }
    let stone = spot.at(0, -1);
    if there(stone) {
        s.earth(middle)?;
        if one_in(2) {
            s.earth(stone)?;
        }
        s.tile(stone, "location_community_cemetary_01_30", false)?;
    }
    s.fire(middle, Fire::Camp)?;
    let books = beside(middle, E);
    if there(books) {
        s.drop(books, "Base.Book_Occult")?;
        s.drop(books, "Base.Paperback_Occult")?;
        if one_in(2) {
            s.drop(books, if one_in(2) { "Base.TarotCardDeck" } else { "Base.OujaBoard" })?;
        }
        if one_in(3) {
            s.drop(books, "Base.BlackRobe")?;
        }
        if let Some(candle) = s.make("Base.Candle")? {
            let value = item_value(&candle);
            let half = s.call(&value, "getMaxUses", &[])?.as_num().unwrap_or(2.0) / 2.0;
            s.call(&value, "setCurrentUses", &[Value::from(half.floor())])?;
            s.drop_item(books, &candle, false)?;
        }
    }
    let knife = beside(middle, W);
    if there(knife) {
        s.clean(knife)?;
        let kinds = ["Base.HuntingKnife", "Base.KitchenKnife", "Base.SwitchKnife", "Base.Machete", "Base.FightingKnife"];
        if let Some(item) = s.make(pick(&kinds))? {
            s.covered_in_blood(&item)?;
            s.drop_item(knife, &item, false)?;
        }
    }
    let rabbit = beside(middle, S);
    if there(rabbit) {
        s.clean(rabbit)?;
        s.dead_animal(rabbit, "rabdoe", "swamp")?;
        s.trail((rabbit.0 as f32, rabbit.1 as f32, rabbit.2 as f32), 0.0, 1);
        s.blood(rabbit, between(7, 12))?;
    }
    Ok(())
}

pub(super) fn fawn(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    if let Some(doe) = spot.empty(s)? {
        s.clean(doe)?;
        s.dead_animal(doe, "doe", "whitetailed")?;
        let mut young = beside(doe, any_way());
        if there(young) && !s.square(young, "isFree", &[Value::Bool(true)])?.truthy() {
            young = spot.empty(s)?.unwrap_or((0, 0, -1));
        }
        if there(young) {
            let fawn = ranch::animal(s.t, young, "fawn", Some("whitetailed"))?;
            s.call(&fawn, "setDebugStress", &[Value::from(100.0)])?;
        }
    }
    if let Some(hunter) = spot.empty(s)? {
        s.zombies_at(hunter, 1, Some("Hunter"), Some(0))?;
        s.drop(hunter, pick(&["Base.VarmintRifle", "Base.HuntingRifle", "Base.Shotgun", "Base.DoubleBarrelShotgun"]))?;
    }
    Ok(())
}

/// The crew of an ambulance, off duty.
pub(super) fn ambulance(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    const SHOES: &[&str] = &["Base.Shoes_Random", "Base.Shoes_TrainerTINT"];
    const TOPS: &[&str] = &[
        "Base.Shirt_FormalWhite",
        "Base.Shirt_FormalWhite_ShortSleeve",
        "Base.Tshirt_DefaultTEXTURE_TINT",
        "Base.Tshirt_PoloTINT",
        "Base.Tshirt_WhiteLongSleeveTINT",
        "Base.Tshirt_WhiteTINT",
    ];
    const TROUSERS: &[&str] = &["Base.TrousersMesh_DenimLight", "Base.Trousers_DefaultTEXTURE_TINT", "Base.Trousers_Denim"];
    const SKIRTS: &[&str] = &["Base.Skirt_Knees", "Base.Skirt_Long", "Base.Skirt_Short", "Base.Skirt_Normal"];
    spot.cleared(s)?;
    let Some(v) = s.car_on(spot.middle(), None, Car::of("Base.VanAmbulance"))? else { return Ok(()) };
    let men = one_in(7);
    let women = one_in(7);
    let both = match (men, women) {
        (true, _) => [true, true],
        (_, true) => [false, false],
        _ => [true, false],
    };
    // The game gives 100 for the men and 0 for the women, and that is the
    // chance of a woman.
    for man in both {
        for who in s.zombies_by(&v, 1, Some("Naked"), Some(if man { 100 } else { 0 }))? {
            let at = {
                let w = who.borrow();
                (w.vars.x.floor() as i32, w.vars.y.floor() as i32, w.vars.z.floor() as i32)
            };
            for kinds in [SHOES, TOPS, if man { TROUSERS } else { SKIRTS }] {
                s.drop(at, pick(kinds))?;
            }
        }
    }
    Ok(())
}

/// He was going to ask.
pub(super) fn picnic(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    let middle = spot.middle();
    if !there(middle) {
        return Ok(());
    }
    s.clean_around(middle)?;
    if let Some(basket) = s.make("Base.Bag_PicnicBasket")? {
        s.drop_item(middle, &basket, true)?;
        let inside = inventory_of(&basket.borrow());
        if let (Some(inside), Some(ring)) = (inside, s.make("Base.Ring_Left_RingFinger_GoldDiamond")?) {
            s.into(&inside, &ring)?;
        }
    }
    let on = [0; 4].map(|_| beside(middle, any_way()));
    s.clean(on[0])?;
    s.drop(on[0], if one_in(2) { "Base.GuitarAcoustic" } else { "Base.Paperback_Sexy" })?;
    if one_in(2) {
        s.drop(on[0], "Base.Bra_Strapless_AnimalPrint")?;
    }
    s.drop(on[1], if one_in(2) { "Base.Wine" } else { "Base.Wine2" })?;
    for kind in ["Base.Corkscrew", "Base.GlassWine", "Base.GlassWine"] {
        s.drop(on[1], kind)?;
    }
    s.drop(on[2], "Base.Chocolate_HeartBox")?;
    if one_in(2) {
        s.drop(on[3], "Base.Pillow_Heart")?;
    }
    Ok(())
}

pub(super) fn dump(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    for _ in 0..between(6, 14) {
        if let Some(at) = spot.bare(s)? {
            let what = pick(&[
                "crafted_01_32",
                "industry_01_22",
                "industry_01_23",
                "location_military_generic_01_6",
                "location_military_generic_01_7",
                "location_military_generic_01_14",
                "location_military_generic_01_15",
                "construction_01_5",
            ]);
            s.tile(at, what, true)?;
        }
    }
    Ok(())
}

pub(super) fn pump(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    let middle = spot.middle();
    if !there(middle) {
        return Ok(());
    }
    s.earth(middle)?;
    s.tile(middle, &format!("camping_01_6{}", 4 + roll(4)), false)?;
    for kind in ["Base.MetalCup", "Base.Bucket", "Base.BucketWood"] {
        if one_in(2) {
            s.drop(middle, kind)?;
            break;
        }
    }
    Ok(())
}
