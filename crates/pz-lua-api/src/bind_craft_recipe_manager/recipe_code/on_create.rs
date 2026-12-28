//! `RecipeCodeOnCreate`: what a recipe does besides using things up and making
//! others (`OnCreate = RecipeCodeOnCreate.<name>`): the edge a stone gives, the
//! battery in a taken apart torch, the cut of whoever opens a can with a knife.

use super::deed::{first, from_to, is, is_one_of, made, npe, one_in, tagged, Deed};
use crate::bind_items::{try_item_value, ItemRef};
use crate::expose::ClassBuilder;
use crate::item_tooltip::chr::static_field;
use pz_core::random::{next, next_float, next_range};
use pz_inventory::ItemClass;
use pz_kahlua::{LuaResult, TableRef, Value};

type Does = fn(&mut Deed<'_>) -> LuaResult<()>;

/// `mysteryCans`: what a can without a label may hold.
const MYSTERY_CANS: [&str; 12] = [
    "CannedBologneseOpen",
    "CannedCarrotsOpen",
    "CannedChiliOpen",
    "CannedCornOpen",
    "CannedFruitCocktailOpen",
    "CannedPeachesOpen",
    "CannedPeasOpen",
    "CannedPineappleOpen",
    "CannedPotatoOpen",
    "CannedTomatoOpen",
    "DogfoodOpen",
    "OpenBeans",
];
/// `ZomboidGlobals.refillBlowtorchPropaneAmount`, when Lua does not say.
const PROPANE_OF_A_TORCH: f64 = 70.0;
const NUTRIENTS: [&str; 4] = ["Carbohydrates", "Lipids", "Proteins", "Calories"];

fn put(item: &ItemRef, d: &mut Deed<'_>, set: &str, v: f32) -> LuaResult<()> {
    d.set(item, set, f64::from(v))
}

fn uses(item: &ItemRef) -> i32 {
    item.borrow().get_current_uses()
}

fn uses_left(item: &ItemRef) -> f32 {
    item.borrow().get_current_uses_float()
}

/// `Math.max(food.getBaseHunger(), food.getHungChange())`.
fn hunger(d: &mut Deed<'_>, food: &ItemRef) -> LuaResult<f32> {
    Ok(d.num(food, "getBaseHunger")?.max(d.num(food, "getHungChange")?))
}

fn set_hunger(d: &mut Deed<'_>, food: &ItemRef, hunger: f32) -> LuaResult<()> {
    put(food, d, "setBaseHunger", hunger)?;
    put(food, d, "setHungChange", hunger)
}

fn name(item: &ItemRef, d: &mut Deed<'_>) -> LuaResult<String> {
    Ok(d.text(item, "getDisplayName")?.unwrap_or_default())
}

// Coffee, dishes and food cut up.

fn make_coffee(d: &mut Deed<'_>) -> LuaResult<()> {
    let cup = first(&d.created()?)?;
    if !is(&cup, ItemClass::Food) {
        return Ok(());
    }
    let called = format!("{} {}", d.says("ContextMenu_FoodType_Coffee", &[])?, d.says("ContextMenu_EvolvedRecipe_HotDrink", &[])?);
    d.set(&cup, "setName", Value::str(&called))?;
    d.set(&cup, "addExtraItem", Value::str("Base.Coffee2"))?;
    d.set(&cup, "setCooked", true)?;
    put(&cup, d, "setHeat", 2.5)?;
    set_hunger(d, &cup, -0.05)?;
    put(&cup, d, "setFatigueChange", -0.25)
}

fn bowl_name(d: &mut Deed<'_>) -> LuaResult<()> {
    let bowls = d.created_of(ItemClass::Food)?;
    for food in d.used_of(ItemClass::Food)? {
        let evolved = if d.yes(&food, "isCustomName")? { None } else { d.text(&food, "getEvolvedRecipeName")? };
        let of = match evolved {
            Some(n) => n,
            None => {
                let n = name(&food, d)?;
                let plain = ["Pasta", "Rice"].into_iter().find(|p| n.contains(p)).map(str::to_string);
                plain.unwrap_or(n)
            }
        };
        let called = d.says("Tooltip_food_Bowl", &[&of])?;
        for bowl in &bowls {
            d.set(bowl, "setName", Value::str(&called))?;
            d.set(bowl, "setCustomName", true)?;
        }
    }
    Ok(())
}

fn slice_name(d: &mut Deed<'_>) -> LuaResult<()> {
    let slices = d.created_of(ItemClass::Food)?;
    for food in d.used_of(ItemClass::Food)? {
        let of = name(&food, d)?;
        if of.is_empty() {
            continue;
        }
        let called = d.says("Tooltip_food_Slice", &[&of])?;
        for slice in &slices {
            d.set(slice, "setName", Value::str(&called))?;
            d.set(slice, "setCustomName", true)?;
        }
    }
    Ok(())
}

fn muffin_name(d: &mut Deed<'_>) -> LuaResult<()> {
    let tray = first(&d.used()?)?;
    if d.yes(&tray, "haveExtraItems")? {
        let called = name(&tray, d)?;
        for muffin in d.created_of(ItemClass::Food)? {
            d.set(&muffin, "setName", Value::str(&called))?;
        }
    }
    Ok(())
}

/// `copyFoodValuesFromList`: one dish with what all of them feed.
fn all_in_one(d: &mut Deed<'_>, foods: &[ItemRef]) -> LuaResult<()> {
    let mut total = [0.0f32; 5];
    let asked = ["getBaseHunger", "getCalories", "getCarbohydrates", "getProteins", "getLipids"];
    for food in foods {
        if d.yes(food, "isSpice")? && !is_one_of(food, &["FishRoe"]) {
            continue;
        }
        for (sum, get) in total.iter_mut().zip(asked) {
            *sum += d.num(food, get)?;
        }
    }
    let dish = first(&d.created()?)?;
    set_hunger(d, &dish, total[0])?;
    for (v, set) in total[1..].iter().zip(["setCalories", "setCarbohydrates", "setProteins", "setLipids"]) {
        put(&dish, d, set, *v)?;
    }
    Ok(())
}

fn make_omelette(d: &mut Deed<'_>) -> LuaResult<()> {
    let eggs = d.used_tagged("base:egg")?;
    all_in_one(d, &eggs)
}

fn make_jar(d: &mut Deed<'_>) -> LuaResult<()> {
    let foods = d.used_of(ItemClass::Food)?;
    all_in_one(d, &foods)?;
    // The lid suffers the more the less the cook knows.
    let lid = first(&d.used_named(&["JarLid"])?)?;
    let jar = first(&d.created()?)?;
    let worse = i32::from(next(11) >= d.level("Cooking")?);
    let condition = lid.borrow().condition - worse;
    d.notes(&jar)?.set_str("LidCondition", f64::from(condition));
    d.of(&jar, "syncItemFields")?;
    d.set(&jar, "setCustomWeight", true)?;
    put(&jar, d, "setWeight", 0.8)
}

fn lid_of_a_jar(d: &mut Deed<'_>) -> LuaResult<()> {
    let jar = first(&d.used()?)?;
    let condition = d.notes(&jar)?.get_str("LidCondition").as_num().map_or(9, |n| n as i32);
    let lid = made("JarLid")?;
    d.set(&lid, "setCondition", if condition == -1 { 9.0 } else { f64::from(condition) })?;
    d.give(&lid)
}

fn make_sushi(d: &mut Deed<'_>) -> LuaResult<()> {
    const LEAST: f32 = 0.01;
    let pots = d.used_tagged("base:ricerecipe")?;
    if pots.is_empty() {
        return Ok(());
    }
    let mut needed = d.recipe(|r| {
        let rice = |tag: &Option<std::rc::Rc<pz_scripts::registry::RegistryKey>>| {
            tag.as_ref().is_some_and(|t| t.to_string().eq_ignore_ascii_case("base:ricerecipe"))
        };
        let cooked = pz_scripts::objects::entity::components::crafting::InputFlag::IsCookedFoodItem;
        let input = r.inputs().find(|i| i.has_flag(cooked) && i.item_tags().iter().any(rice));
        input.map_or(0.0, |i| i.amount() / 100.0)
    })?;
    for pot in pots {
        let rice = d.num(&pot, "getHungChange")?.abs();
        if rice - needed <= LEAST {
            if let Some(empty) = d.text(&pot, "getReplaceOnUseFullType")? {
                let empty = made(&empty)?;
                let condition = pot.borrow().condition;
                d.set(&empty, "setCondition", f64::from(condition))?;
                d.give(&empty)?;
            }
            needed -= rice;
        } else {
            needed = 0.0;
        }
        if needed <= LEAST {
            break;
        }
    }
    Ok(())
}

fn cut_fish(d: &mut Deed<'_>) -> LuaResult<()> {
    const GUTS: f32 = 0.1;
    let fish = first(&d.used_of(ItemClass::Food)?)?;
    let weight = d.num(&fish, "getActualWeight")?;
    let feeds = hunger(d, &fish)?;
    let called = name(&fish, d)?;
    let month = crate::bind_climate::shared_game_time().borrow().month;
    let chance = match month {
        3 => 2,
        2 | 4 => 4,
        _ => 10,
    };
    let mut roe = 0.0;
    if one_in(chance) {
        roe = if called.contains(&d.says("IGUI_Fish_Legendary", &[])?) {
            0.15
        } else if called.contains(&d.says("IGUI_Fish_Big", &[])?) {
            0.1
        } else {
            0.05
        };
    }
    let cooked = d.yes(&fish, "isCooked")?;
    if !cooked {
        let guts = made("FishGuts")?;
        let own = hunger(d, &guts)?;
        put(&guts, d, "setWeight", weight * GUTS)?;
        set_hunger(d, &guts, own)?;
        d.give(&guts)?;
        if roe > 0.0 {
            let sac = made("FishRoeSac")?;
            put(&sac, d, "setWeight", weight * roe)?;
            set_hunger(d, &sac, feeds * roe)?;
            d.give(&sac)?;
        }
    }
    for fillet in d.created_of(ItemClass::Food)? {
        set_hunger(d, &fillet, feeds / 2.0)?;
        // (As written there: what is thrown away, not what is left.)
        let half = weight * (GUTS + roe) / 2.0;
        put(&fillet, d, "setActualWeight", half)?;
        put(&fillet, d, "setWeight", half)?;
        d.set(&fillet, "setCustomWeight", true)?;
        for what in NUTRIENTS {
            let v = d.num(&fish, &format!("get{what}"))?;
            put(&fillet, d, &format!("set{what}"), v / 2.0)?;
        }
        d.set(&fillet, "setCooked", cooked)?;
    }
    Ok(())
}

fn cut_small_animal(d: &mut Deed<'_>) -> LuaResult<()> {
    let Some(animal) = d.used_of(ItemClass::Food)?.first().cloned() else { return Ok(()) };
    let feeds = d.num(&animal, "getHungChange")?;
    for meat in d.created_of(ItemClass::Food)? {
        set_hunger(d, &meat, feeds)?;
        d.set(&meat, "setCustomWeight", true)?;
        for (what, part) in
            [("Weight", 0.7), ("ActualWeight", 0.7), ("Lipids", 0.75), ("Proteins", 0.75), ("Calories", 0.75), ("Carbohydrates", 0.75), ("UnhappyChange", 0.75)]
        {
            let v = d.num(&animal, &format!("get{what}"))?;
            put(&meat, d, &format!("set{what}"), v * part)?;
        }
    }
    Ok(())
}

fn cut_chicken(d: &mut Deed<'_>) -> LuaResult<()> {
    let chicken = first(&d.used_of(ItemClass::Food)?)?;
    let whole = hunger(d, &chicken)?;
    let cooked = d.yes(&chicken, "isCooked")?;
    let pieces = d.created_of(ItemClass::Food)?;
    let mut together = 0.0;
    for piece in &pieces {
        together += hunger(d, piece)?;
    }
    let ratio = whole / together;
    for piece in &pieces {
        d.scale(piece, "BaseHunger", ratio)?;
        d.scale(piece, "HungChange", ratio)?;
        d.scale(piece, "ActualWeight", 0.9 * ratio)?;
        let weight = d.num(piece, "getActualWeight")?;
        put(piece, d, "setWeight", weight)?;
        d.set(piece, "setCustomWeight", true)?;
        for what in NUTRIENTS {
            d.scale(piece, what, ratio)?;
        }
        d.set(piece, "setCooked", cooked)?;
    }
    Ok(())
}

fn slice_head(d: &mut Deed<'_>) -> LuaResult<()> {
    let head = first(&d.used_tagged("base:animalhead")?)?;
    if !d.yes(&head, "isRotten")? {
        d.give_new("Animal_Brain")?;
    }
    Ok(())
}

fn mac_and_cheese(d: &mut Deed<'_>) -> LuaResult<()> {
    let pasta: Vec<_> = d.created()?.into_iter().filter(|i| tagged(i, "base:pasta")).collect();
    let pasta = first(&pasta)?;
    let itself = try_item_value(&pasta)?;
    d.ask(&itself, "copyFoodFromSplit", &[itself.clone(), Value::Num(6.0)]).map(drop)
}

/// Eats at once what was opened, as much as was asked.
fn open_and_eat(d: &mut Deed<'_>) -> LuaResult<()> {
    let data = d.data.clone();
    let percent = d.ask(&data, "getEatPercentage", &[])?.as_num().unwrap_or(0.0);
    let chr = d.chr.clone();
    let moodles = d.ask(&chr, "getMoodles", &[])?;
    let full = static_field(d.t, "MoodleType", "FOOD_EATEN");
    if percent <= 0.0 || d.ask(&moodles, "getMoodleLevel", &[full])?.as_num().unwrap_or(0.0) >= 3.0 {
        return Ok(());
    }
    let food = try_item_value(&first(&d.created()?)?)?;
    let action = d.t.globals().get_str("ISEatFoodAction");
    // (Whole hundreds: a part of it is nothing.)
    let share = f64::from(percent as i32 / 100);
    let action = d.global("ISEatFoodAction.new", &[action, chr, food, Value::Num(share)])?;
    d.global("ISTimedActionQueue.add", &[action]).map(drop)
}

// Cans.

/// The cut of whoever opens one with something that is not for it.
fn open_can(d: &mut Deed<'_>) -> LuaResult<()> {
    if d.chr.is_nil() {
        return Ok(());
    }
    let (mut opener, mut proper, mut stone) = (None, false, false);
    for item in d.used()? {
        stone |= is_one_of(&item, &["SharpedStone"]);
        proper |= tagged(&item, "base:canopener");
        if is(&item, ItemClass::Weapon) || tagged(&item, "base:sharpknife") || is_one_of(&item, &["SharpedStone"]) {
            let hurt = d.of(&item, "damageCheck")?;
            d.set(&item, "checkSyncItemFields", hurt)?;
            opener = Some(item.clone());
        }
        if proper {
            continue;
        }
        let mut chance = 3 + i32::from(stone);
        if d.has_trait("DEXTROUS")? {
            chance -= 2;
        }
        if d.has_trait("CLUMSY")? {
            chance += 2;
        }
        let blades = d.level("SmallBlade")?;
        if blades > 5 {
            chance -= 2;
        } else if blades > 3 {
            chance -= 1;
        } else if d.level("Cooking")? < 1 {
            chance += 1;
        }
        let mut roll = 20;
        if chance < 1 {
            (chance, roll) = (1, 30);
        }
        if next(roll) <= chance {
            let weapon = match opener.clone().filter(|o| is(o, ItemClass::Weapon)) {
                Some(weapon) => weapon,
                None => made("KitchenKnife")?,
            };
            let chr = d.chr.clone();
            let body = d.ask(&chr, "getBodyDamage", &[])?;
            // `BodyPartType.ToIndex(Hand_L)`.
            d.ask(&body, "DamageFromWeapon", &[try_item_value(&weapon)?, Value::Num(0.0)])?;
        }
    }
    Ok(())
}

fn some_can(d: &mut Deed<'_>) -> LuaResult<ItemRef> {
    d.give_new(MYSTERY_CANS[next(MYSTERY_CANS.len() as i32) as usize])
}

fn open_mystery_can(d: &mut Deed<'_>) -> LuaResult<()> {
    let food = some_can(d)?;
    d.looks(&food, "Item_CannedUnlabeled_Open", "TinCanEmpty")?;
    d.set(&food, "setStaticModel", Value::str("MysteryCan_Open"))?;
    d.notes(&food)?.set_str("NoLabel", true);
    Ok(())
}

fn open_dented_can(d: &mut Deed<'_>) -> LuaResult<()> {
    let food = some_can(d)?;
    d.notes(&food)?.set_str("NoLabel", true);
    let mut model = "DentedCan_Open";
    let (off, rotten) = (d.num(&food, "getOffAge")? as i32, d.num(&food, "getOffAgeMax")? as i32);
    if one_in(10) {
        d.set(&food, "setAge", f64::from(rotten))?;
        d.set(&food, "setRotten", true)?;
        model = "DentedCan_Open_Gross";
    } else if !one_in(10) {
        d.set(&food, "setAge", f64::from(next_range(off, rotten)))?;
    }
    if !d.yes(&food, "isFresh")? && one_in(4) {
        d.set(&food, "setPoisonPower", f64::from(next(10)))?;
        d.set(&food, "setPoisonDetectionLevel", f64::from(next(5)))?;
    }
    d.looks(&food, "Item_CannedUnlabeled_Gross", model)?;
    d.set(&food, "setStaticModel", Value::str(model))
}

fn open_water_can(d: &mut Deed<'_>) -> LuaResult<()> {
    let can = d.give_new("WaterRationCanEmpty")?;
    let water = static_field(d.t, "FluidType", "Water");
    let inside = d.of(&can, "getFluidContainer")?;
    d.ask(&inside, "addFluid", &[water, Value::Num(f64::from(0.3f32))]).map(drop)
}

// Fluids, fuel and batteries.

fn milk_from_powder(d: &mut Deed<'_>) -> LuaResult<()> {
    let bucket = first(&d.kept()?)?;
    let milk = static_field(d.t, "FluidType", "AnimalMilk");
    let inside = d.of(&bucket, "getFluidContainer")?;
    let capacity = d.ask(&inside, "getCapacity", &[])?;
    d.ask(&inside, "addFluid", &[milk, capacity]).map(drop)
}

/// A litre at a time.
fn purify_water(d: &mut Deed<'_>) -> LuaResult<()> {
    let bucket = first(&d.kept()?)?;
    let inside = d.of(&bucket, "getFluidContainer")?;
    let [bad, good] = ["TaintedWater", "Water"].map(|f| static_field(d.t, "Fluid", f));
    let tainted = d.ask(&inside, "getSpecificFluidAmount", &[bad.clone()])?.as_num().unwrap_or(0.0);
    let clean = tainted.min(1.0);
    d.ask(&inside, "adjustSpecificFluidAmount", &[bad, Value::Num(tainted - clean)])?;
    d.ask(&inside, "addFluid", &[good, Value::Num(clean)]).map(drop)
}

fn refill_torch(d: &mut Deed<'_>) -> LuaResult<()> {
    let (torch, old, tank) = (first(&d.created()?)?, first(&d.used()?)?, first(&d.kept()?)?);
    if ![&torch, &old, &tank].iter().all(|i| is(i, ItemClass::Drainable)) {
        return Ok(());
    }
    d.set(&torch, "setCurrentUsesFloat", f64::from(uses_left(&old)))?;
    let condition = old.borrow().condition;
    d.set(&torch, "setCondition", f64::from(condition))?;
    let per_use = match d.t.globals().get_str("ZomboidGlobals") {
        Value::Table(g) => g.get_str("RefillBlowtorchPropaneAmount").as_num().unwrap_or(PROPANE_OF_A_TORCH),
        _ => PROPANE_OF_A_TORCH,
    };
    let most = f64::from(torch.borrow().get_max_uses()) * per_use;
    let has = f64::from(uses_left(&torch)) * most;
    let moved = (most - has).min(f64::from(uses(&tank)));
    if moved > 0.0 {
        d.set(&torch, "setCurrentUsesFloat", (has + moved) / most)?;
        d.set(&tank, "setCurrentUses", (f64::from(uses(&tank)) - moved).round())?;
        d.of(&tank, "syncItemFields")?;
        d.of(&torch, "syncItemFields")?;
    }
    Ok(())
}

fn refill_lighter(d: &mut Deed<'_>) -> LuaResult<()> {
    let (lighter, fluid) = (first(&d.kept()?)?, first(&d.used()?)?);
    if is(&lighter, ItemClass::Drainable) && is(&fluid, ItemClass::Drainable) {
        d.set(&lighter, "setCurrentUsesFloat", f64::from(uses_left(&fluid) + 0.3))?;
    }
    Ok(())
}

fn fill_lighter(d: &mut Deed<'_>) -> LuaResult<()> {
    let lighter = first(&d.kept()?)?;
    if is(&lighter, ItemClass::Drainable) {
        let most = lighter.borrow().get_max_uses();
        d.set(&lighter, "setCurrentUses", f64::from(most))?;
    }
    Ok(())
}

fn refill_lantern(d: &mut Deed<'_>) -> LuaResult<()> {
    const SIP: f32 = 0.1;
    let new = first(&d.created_of(ItemClass::Drainable)?)?;
    let petrol = static_field(d.t, "Fluid", "Petrol");
    let mut can = None;
    for item in d.kept()? {
        let inside = d.of(&item, "getFluidContainer")?;
        if !inside.is_nil() && d.ask(&inside, "contains", &[petrol.clone()])?.truthy() {
            can = Some(inside);
            break;
        }
    }
    let can = can.ok_or_else(npe)?;
    let lanterns = ["Lantern_Hurricane", "Lantern_Hurricane_Copper", "Lantern_Hurricane_Forged", "Lantern_Hurricane_Gold"];
    let old = first(&d.used_named(&lanterns)?)?;
    let most = new.borrow().get_max_uses();
    let per_sip = most / 10;
    d.set(&new, "setCurrentUses", f64::from(uses(&old) + per_sip))?;
    loop {
        let left = d.ask(&can, "getAmount", &[])?.as_num().unwrap_or(0.0) as f32;
        let now = uses(&new);
        if per_sip <= 0 || now >= most || left < SIP {
            return Ok(());
        }
        d.set(&new, "setCurrentUses", f64::from((now + per_sip).min(most)))?;
        d.ask(&can, "adjustAmount", &[Value::Num(f64::from(left - SIP))])?;
    }
}

/// A battery as full as the thing it was in.
fn give_battery(d: &mut Deed<'_>, charge: f32) -> LuaResult<()> {
    let battery = d.give_new("Battery")?;
    d.set(&battery, "setCurrentUsesFloat", f64::from(charge))?;
    d.of(&battery, "syncItemFields").map(drop)
}

fn insert_battery(d: &mut Deed<'_>) -> LuaResult<()> {
    let (battery, item) = (first(&d.used()?)?, first(&d.kept()?)?);
    if is(&item, ItemClass::Radio) {
        let device = d.of(&item, "getDeviceData")?;
        d.ask(&device, "setPower", &[Value::Num(f64::from(uses_left(&battery)))])?;
        d.ask(&device, "setHasBattery", &[Value::Bool(true)])?;
        d.ask(&device, "transmitBatteryChange", &[])?;
    } else if is(&item, ItemClass::Drainable) || is(&item, ItemClass::WeaponPart) {
        let battery = try_item_value(&battery)?;
        d.set(&item, "setCurrentUsesFrom", battery)?;
    }
    Ok(())
}

fn dismantle_torch(d: &mut Deed<'_>) -> LuaResult<()> {
    for item in d.used_of(ItemClass::Drainable)? {
        let powered = tagged(&item, "base:flashlight") || tagged(&item, "base:usesbattery");
        if powered && uses_left(&item) > 0.0 {
            give_battery(d, uses_left(&item))?;
        }
    }
    Ok(())
}

fn dismantle_misc(d: &mut Deed<'_>) -> LuaResult<()> {
    for item in d.used()? {
        let charge = d.num(&item, "getCurrentUsesFloat")?;
        let mut battery_radio = false;
        if is(&item, ItemClass::Radio) {
            let device = d.of(&item, "getDeviceData")?;
            battery_radio = d.ask(&device, "getIsBatteryPowered", &[])?.truthy();
        }
        if (battery_radio || tagged(&item, "base:usesbattery")) && charge > 0.0 {
            give_battery(d, charge)?;
        } else if is_one_of(&item, &["Remote"]) && next(100) < 60 {
            give_battery(d, next_float(0.01, 1.0))?;
        }
    }
    Ok(())
}

/// What comes out of a radio, a two-way one or a television.
fn dismantle_electronics(d: &mut Deed<'_>) -> LuaResult<()> {
    const TWO_WAY: [&str; 8] = [
        "WalkieTalkie1",
        "WalkieTalkie2",
        "WalkieTalkie3",
        "WalkieTalkie4",
        "WalkieTalkie5",
        "ManPackRadio",
        "HamRadio1",
        "HamRadio2",
    ];
    for item in d.used()? {
        let two_way = is_one_of(&item, &TWO_WAY);
        let screen = is_one_of(&item, &["TvAntique", "TvWideScreen", "TvBlack"]);
        if !two_way && !screen && !is_one_of(&item, &["RadioRed", "RadioBlack"]) {
            continue;
        }
        let success = 50 + d.level("Electricity")? * 5;
        let perhaps = |d: &mut Deed<'_>, what: &str| -> LuaResult<()> {
            if next(100) < success {
                d.give_new(what)?;
            }
            Ok(())
        };
        if two_way {
            perhaps(d, "RadioTransmitter")?;
            perhaps(d, "LightBulbGreen")?;
        }
        for _ in 0..next(3) {
            d.give_new(["ElectronicsScrap", "ElectricWire", "AluminumFragments"][next(3) as usize])?;
        }
        perhaps(d, "Amplifier")?;
        perhaps(d, "LightBulb")?;
        if screen {
            if !is_one_of(&first(&d.used()?)?, &["TvAntique"]) {
                perhaps(d, "LightBulbRed")?;
                perhaps(d, "LightBulbGreen")?;
            }
            continue;
        }
        perhaps(d, "RadioReceiver")?;
        let pocket = d.pocket()?;
        for radio in d.used_of(ItemClass::Radio)? {
            let device = d.of(&radio, "getDeviceData")?;
            d.ask(&device, "getBattery", &[pocket.clone()])?;
            d.ask(&device, "addHeadphonesToInventory", &[pocket.clone()])?;
        }
    }
    Ok(())
}

/// `getRandomRadioValue`: better the more is known.
fn radio_value(least: f32, most: f32, level: i32) -> f32 {
    let range = most - least;
    next_float(range * ((level - 1) as f32 / 10.0), range * (level as f32 / 10.0)) + least
}

fn make_radio(d: &mut Deed<'_>) -> LuaResult<()> {
    let radio = first(&d.created()?)?;
    if !is(&radio, ItemClass::Radio) {
        return Ok(());
    }
    let device = d.of(&radio, "getDeviceData")?;
    let level = d.level("Electricity")?;
    let clumsy = 10 - level + 1;
    let whole = |v: f32| Value::Num(f64::from(v.floor()));
    let exact = |v: f32| Value::Num(f64::from(v));
    let mut set = vec![
        ("setUseDelta", exact(radio_value(0.007, 0.3, clumsy))),
        ("setBaseVolumeRange", exact(radio_value(8.0, 16.0, level))),
        ("setMinChannelRange", whole(radio_value(200.0, 88_000.0, clumsy))),
        ("setMaxChannelRange", whole(radio_value(108_000.0, 1_000_000.0, level))),
        ("setTransmitRange", whole(radio_value(500.0, 5000.0, level))),
        ("setHasBattery", Value::Bool(false)),
        ("setPower", Value::Num(0.0)),
    ];
    if level == 10 && next(100) < 25 {
        set.push(("setIsHighTier", Value::Bool(true)));
        set.push(("setTransmitRange", whole(radio_value(5500.0, 7500.0, level))));
        set.push(("setUseDelta", exact(radio_value(0.002, 0.007, level))));
    }
    for (name, v) in set {
        d.ask(&device, name, &[v])?;
    }
    d.ask(&device, "transmitBatteryChange", &[]).map(drop)
}

// Clothes, dye and masks.

fn ecru(d: &mut Deed<'_>) -> LuaResult<()> {
    let item = first(&d.created()?)?;
    d.colour(&item, [0.76, 0.7, 0.5]);
    Ok(())
}

fn dye(d: &mut Deed<'_>) -> LuaResult<()> {
    let data = d.data.clone();
    let colour = match d.first_flagged("InheritColor")? {
        Some(item) => {
            let i = item.borrow();
            Some([i.col[0], i.col[1], i.col[2]])
        }
        None => {
            let sample = d.ask(&data, "getFirstInputFluidWithFlag", &[Value::str("InheritColor")])?;
            if sample.is_nil() {
                None
            } else {
                let c = d.ask(&sample, "getColor", &[])?;
                let mut rgb = [0.0; 3];
                for (v, get) in rgb.iter_mut().zip(["getRedFloat", "getGreenFloat", "getBlueFloat"]) {
                    *v = d.ask(&c, get, &[])?.as_num().unwrap_or(1.0) as f32;
                }
                Some(rgb)
            }
        }
    };
    let Some(colour) = colour else { return Ok(()) };
    let mut dyed = d.created()?;
    if dyed.is_empty() {
        dyed = d.flagged("IsNotWorn")?;
    }
    for item in dyed {
        d.colour(&item, colour);
    }
    Ok(())
}

/// What is left whole of a garment.
fn whole_parts(d: &mut Deed<'_>, item: &ItemRef) -> LuaResult<i32> {
    let covers = d.num(item, "getNbrOfCoveredParts")? as i32;
    let spoilt = d.num(item, "getHolesNumber")? as i32 + d.num(item, "getPatchesNumber")? as i32;
    Ok((covers - spoilt).max(1))
}

fn rip_clothing(d: &mut Deed<'_>) -> LuaResult<()> {
    let clothing = first(&d.used_of(ItemClass::Clothing)?)?;
    let Some(fabric) = d.text(&clothing, "getFabricType")? else { return Ok(()) };
    let table = |v: Value, name: &str| match v {
        Value::Table(t) => Ok(t.get_str(name)),
        _ => Err(npe()),
    };
    let all = table(Value::Table(d.t.globals().clone()), "ClothingRecipesDefinitions")?;
    let of = table(table(all, "FabricType")?, &fabric)?;
    let (clean, dirty) = (table(of.clone(), "material")?, table(of, "materialDirty")?);
    let most = whole_parts(d, &clothing)?;
    let some = from_to(if most == 1 { 1 } else { 2 }, most);
    let count = (some + d.level("Tailoring")? / 2).clamp(1, most);
    let grime = d.num(&clothing, "getDirtiness")? + d.num(&clothing, "getBloodLevel")?;
    let filter = 1.0 - grime.min(100.0) / 100.0;
    for _ in 0..count {
        let soiled = (next(99) + 1) as f32 <= grime;
        let kind = if soiled { &dirty } else { &clean };
        let scrap = made(kind.as_str().ok_or_else(npe)?)?;
        if !soiled && is_one_of(&scrap, &["RippedSheets"]) {
            d.notes(&scrap)?.set_str("filterLife", f64::from(filter));
            d.of(&scrap, "syncItemFields")?;
        }
        d.give(&scrap)?;
    }
    buckle(d, &clothing)
}

fn buckle(d: &mut Deed<'_>, item: &ItemRef) -> LuaResult<()> {
    if tagged(item, "base:buckle") {
        d.give_new("Buckle")?;
    }
    Ok(())
}

fn pick_thread(d: &mut Deed<'_>) -> LuaResult<()> {
    let item = first(&d.used_tagged("base:pickaramidthread")?)?;
    let parts = whole_parts(d, &item)?;
    let count = next_range(parts, parts * 2 + d.level("Tailoring")? / 2).clamp(1, 10);
    let thread = first(&d.created()?)?;
    d.set(&thread, "setCurrentUses", f64::from(count))?;
    buckle(d, &item)
}

fn untie_headband(d: &mut Deed<'_>) -> LuaResult<()> {
    let band = first(&d.used()?)?;
    if is(&band, ItemClass::Clothing) && (d.yes(&band, "isDirty")? || d.yes(&band, "isBloody")?) {
        let strips = first(&d.created()?)?;
        d.take(&strips)?;
        d.give_new("LeatherStripsDirty")?;
    }
    Ok(())
}

fn sew_hide(d: &mut Deed<'_>) -> LuaResult<()> {
    let jacket = first(&d.created()?)?;
    let skill = d.level("Tailoring")?;
    let fine = skill >= 6 && next(21) < skill;
    if let Some(v) = jacket.borrow_mut().visual.as_mut() {
        v.base_texture = i8::from(fine);
        v.texture_choice = i8::from(fine);
    }
    Ok(())
}

/// The model again, when it is put on.
fn shown(d: &mut Deed<'_>, item: &ItemRef) -> LuaResult<()> {
    let player = d.of(item, "getPlayer")?;
    if !player.is_nil() && d.ask(&player, "isEquipped", &[try_item_value(item)?])?.truthy() {
        d.ask(&player, "resetModelNextFrame", &[])?;
    }
    Ok(())
}

fn take_filter(d: &mut Deed<'_>, filter: bool) -> LuaResult<()> {
    let kept = d.kept()?;
    let worn: Vec<_> = kept.into_iter().filter(|i| is(i, ItemClass::Clothing)).collect();
    let mask = first(&worn)?;
    let kind = d.text(&mask, if filter { "getFilterType" } else { "getTankType" })?.ok_or_else(npe)?;
    let part = made(&kind)?;
    let left = d.num(&mask, "getUsedDelta")?;
    if is_one_of(&part, &["RagFilter"]) {
        if left >= 0.3 {
            let rag = made("RippedSheets")?;
            d.notes(&rag)?.set_str("filterLife", f64::from(left));
            d.give(&rag)?;
        } else {
            d.give_new("RippedSheetsDirty")?;
        }
    } else {
        d.set(&part, "setCurrentUsesFloat", f64::from(left))?;
        d.give(&part)?;
    }
    d.set(&mask, "setCurrentUses", 0.0)?;
    d.of(&mask, if filter { "setNoFilter" } else { "setNoTank" })?;
    if let Some(bare) = d.text(&mask, "getWithoutDrainable")? {
        let bare = made(&bare)?;
        for what in ["WorldStaticModel", "StaticModel"] {
            let model = d.of(&bare, &format!("get{what}"))?;
            d.set(&mask, &format!("set{what}"), model)?;
        }
    }
    shown(d, &mask)
}

/// `filterLife` of a rag: new, when it does not say.
fn rag_life(d: &mut Deed<'_>, rag: &ItemRef) -> LuaResult<f32> {
    Ok(d.notes(rag)?.get_str("filterLife").as_num().unwrap_or(1.0) as f32)
}

fn put_filter(d: &mut Deed<'_>, filter: bool) -> LuaResult<()> {
    let (mask, part) = (first(&d.kept()?)?, first(&d.items("getAllDestroyInputItems")?)?);
    if !is(&mask, ItemClass::Clothing) {
        return Err(npe());
    }
    let left = if is_one_of(&part, &["RippedSheets"]) {
        d.set(&mask, "setFilterType", Value::str("RagFilter"))?;
        rag_life(d, &part)?
    } else {
        let kind = part.borrow().get_full_type();
        d.set(&mask, if filter { "setFilterType" } else { "setTankType" }, Value::str(&kind))?;
        uses_left(&part)
    };
    d.set(&mask, "setUsedDelta", f64::from(left))?;
    d.set(&mask, "setCurrentUsesFloat", f64::from(left))?;
    let script = d.of(&mask, "getScriptItem")?;
    for what in ["WorldStaticModel", "StaticModel"] {
        let model = d.ask(&script, &format!("get{what}"), &[])?;
        d.set(&mask, &format!("set{what}"), model)?;
    }
    shown(d, &mask)
}

fn rag_filter(d: &mut Deed<'_>) -> LuaResult<()> {
    let (mask, rag) = (first(&d.created()?)?, first(&d.items("getAllDestroyInputItems")?)?);
    let life = rag_life(d, &rag)?;
    d.notes(&mask)?.set_str("filterLife", f64::from(life));
    d.set(&mask, "setUsedDelta", f64::from(life))?;
    d.set(&mask, "setCurrentUsesFloat", f64::from(life))?;
    d.of(&mask, "syncItemFields").map(drop)
}

// Tools and weapons.

/// `tryAttachPart`: the parts of the shotgun go to the sawn-off one.
fn saw_off(d: &mut Deed<'_>) -> LuaResult<()> {
    let short = first(&d.created()?)?;
    let Some(long) = d.used_named(&["Shotgun", "DoubleBarrelShotgun"])?.first().cloned() else { return Ok(()) };
    let parts = d.of(&long, "getAllWeaponParts")?;
    let Value::Object(parts) = parts else { return Ok(()) };
    let parts = parts.as_any().downcast_ref::<crate::bind_java_util::JavaList>().ok_or_else(npe)?.snapshot();
    let gun = try_item_value(&short)?;
    let chr = d.chr.clone();
    for part in parts {
        if d.ask(&part, "canAttach", &[Value::Nil, gun.clone()])?.truthy() {
            d.ask(&gun, "attachWeaponPart", &[chr.clone(), part])?;
        } else if !chr.is_nil() {
            let pocket = d.pocket()?;
            d.ask(&pocket, "AddItem", &[part])?;
        }
    }
    Ok(())
}

fn spear_condition(d: &mut Deed<'_>, spear: &ItemRef, least: i32) -> LuaResult<()> {
    let good = least + d.level("Carving")?;
    let most = spear.borrow().condition_max;
    d.set(spear, "setCondition", f64::from(next_range(good, good + 2).min(most).max(2)))
}

fn carve_spear(d: &mut Deed<'_>) -> LuaResult<()> {
    let spear = first(&d.created()?)?;
    spear_condition(d, &spear, 2)
}

fn harden_spear(d: &mut Deed<'_>) -> LuaResult<()> {
    let (spear, raw) = (first(&d.created()?)?, first(&d.used()?)?);
    let raw = try_item_value(&raw)?;
    d.set(&spear, "copyConditionStatesFrom", raw)?;
    let now = spear.borrow().condition;
    spear_condition(d, &spear, now)
}

fn dismantle_spear(d: &mut Deed<'_>) -> LuaResult<()> {
    let spear = try_item_value(&first(&d.used()?)?)?;
    for part in d.created()? {
        if is_one_of(&part, &["LongStick"]) {
            d.set(&part, "setConditionFrom", spear.clone())?;
        } else if !is_one_of(&part, &["LongStick_Broken"]) {
            d.set(&part, "setConditionFromHeadCondition", spear.clone())?;
        }
    }
    Ok(())
}

fn replace_blade(d: &mut Deed<'_>) -> LuaResult<()> {
    let used = d.used()?;
    let (saw, blade) = (first(&used)?, used.get(1).cloned().ok_or_else(npe)?);
    let old = made(&blade.borrow().get_full_type())?;
    let condition = saw.borrow().condition;
    d.set(&old, "setCondition", f64::from(condition))?;
    d.give(&old)
}

/// As good as whoever makes it.
fn minor_condition(d: &mut Deed<'_>) -> LuaResult<()> {
    let (recipe, chr) = (d.recipe_value()?, d.chr.clone());
    let mut perk = d.ask(&recipe, "getHighestRelevantSkill", &[chr.clone()])?;
    if perk.is_nil() {
        perk = d.ask(&recipe, "getHighestRelevantSkillFromXpAward", &[chr])?;
    }
    let skill = d.level_in(perk)?;
    for item in d.created()? {
        let share = next_range(5 + skill * 10, 10 + skill * 20).clamp(5, 100);
        let most = item.borrow().condition_max;
        let m = most as f32;
        let good = if skill >= 10 { most } else { ((m * (share as f32 / 100.0)).max(m / 2.0) + 0.5).floor() as i32 };
        d.set(&item, "setCondition", f64::from(good))?;
        d.of(&item, "syncItemFields")?;
    }
    Ok(())
}

fn sharpen(d: &mut Deed<'_>) -> LuaResult<()> {
    let stones: Vec<_> =
        d.kept()?.into_iter().filter(|i| tagged(i, "base:whetstone") || tagged(i, "base:file")).collect();
    let stone = first(&stones)?;
    let risk = if tagged(&stone, "base:file") { 20 } else { 10 };
    let blade = match d.first_flagged("IsSharpenable")? {
        Some(blade) => Some(blade),
        None => d.first_flagged("IsDamaged")?,
    };
    edge(d, &blade.ok_or_else(npe)?, risk, Some(&stone))
}

fn grind(d: &mut Deed<'_>) -> LuaResult<()> {
    let blade = d.first_flagged("IsSharpenable")?.ok_or_else(npe)?;
    edge(d, &blade, 5, None)
}

/// `sharpenBladeGeneric`: a tenth of edge at a time, at the risk of wearing the
/// blade down, and the stone with it.
fn edge(d: &mut Deed<'_>, blade: &ItemRef, risk: i32, stone: Option<&ItemRef>) -> LuaResult<()> {
    let risk = risk - d.level("Maintenance")?;
    let mut most = d.num(blade, "getMaxSharpness")?;
    let stone_lasts = |stone: Option<&ItemRef>| stone.is_none_or(|s| !s.borrow().is_broken());
    let wear = |d: &mut Deed<'_>| -> LuaResult<()> {
        if let Some(stone) = stone {
            if one_in(d.num(stone, "getConditionLowerChance")? as i32) {
                d.condition(stone, -1);
            }
        }
        Ok(())
    };
    if d.yes(blade, "hasSharpness")? {
        for _ in 0..10 {
            let now = d.num(blade, "getSharpness")?;
            if now >= most || blade.borrow().is_broken() || !stone_lasts(stone) {
                break;
            }
            put(blade, d, "setSharpness", now + 0.1)?;
            if next(100) <= risk {
                if d.yes(blade, "hasHeadCondition")? {
                    let head = d.num(blade, "getHeadCondition")?;
                    put(blade, d, "setHeadCondition", head - 1.0)?;
                } else {
                    d.condition(blade, -1);
                }
                most = d.num(blade, "getMaxSharpness")?;
            }
            wear(d)?;
        }
    } else {
        while blade.borrow().condition < blade.borrow().condition_max && stone_lasts(stone) {
            d.condition(blade, 1);
            wear(d)?;
        }
    }
    let now = d.num(blade, "getSharpness")?;
    put(blade, d, "setSharpness", now.max(most))?;
    d.of(blade, "syncItemFields")?;
    if let Some(stone) = stone {
        d.of(stone, "syncItemFields")?;
    }
    Ok(())
}

/// `genericFixer`: less each time it has been mended.
fn mend(d: &mut Deed<'_>, factor: i32) -> LuaResult<()> {
    let item = d.first_flagged("IsDamaged")?.ok_or_else(npe)?;
    let skill = d.level("Maintenance")?;
    let times = item.borrow().have_been_repaired;
    d.set(&item, "setHaveBeenRepaired", f64::from(times + 1))?;
    let mut fail = 25 - factor * 5 + times * 2;
    fail += if skill > 0 { -skill * 5 } else { 10 };
    if next(100) <= fail.clamp(0, 95) {
        d.condition(&item, -1);
    } else {
        let share = ((factor * 10) as f32 * (1.0 / times.max(1) as f32) + (skill * 5).min(25) as f32) / 100.0;
        let missing = { let i = item.borrow(); i.condition_max - i.condition };
        d.condition(&item, (missing as f32 * share).max(1.0) as i32);
    }
    d.of(&item, "syncItemFields").map(drop)
}

fn knapp_flake(d: &mut Deed<'_>) -> LuaResult<()> {
    if next(11) < d.level("FlintKnapping")? {
        d.give_new("SharpedStone")?;
    }
    Ok(())
}

fn more_durable(d: &mut Deed<'_>) -> LuaResult<()> {
    if !d.used_tagged("base:inferiorbinding")?.is_empty() {
        let item = first(&d.created()?)?;
        d.condition(&item, 1);
    }
    Ok(())
}

fn smelt(d: &mut Deed<'_>, more: i32) -> LuaResult<()> {
    let had = d.used_of(ItemClass::Drainable)?.first().map_or(0, uses);
    let crucible = first(&d.created_of(ItemClass::Drainable)?)?;
    let most = crucible.borrow().get_max_uses();
    d.set(&crucible, "setCurrentUses", f64::from(most.min(had + more)))?;
    d.of(&crucible, "syncItemFields").map(drop)
}

// Jewels, ropes, boxes, keys and games.

fn scrap_jewellery(d: &mut Deed<'_>) -> LuaResult<()> {
    for item in d.used()? {
        for stone in ["Diamond", "Emerald", "Ruby", "Sapphire", "Amethyst"] {
            let tag = format!("{}jewellery", stone.to_lowercase());
            let mut count = i32::from(tagged(&item, &format!("base:{tag}")));
            if stone != "Amethyst" {
                count += 2 * i32::from(tagged(&item, &format!("base:2{tag}")));
            }
            for _ in 0..count {
                d.give_new(stone)?;
            }
        }
    }
    Ok(())
}

fn tie_logs(d: &mut Deed<'_>) -> LuaResult<()> {
    let ropes = TableRef::new();
    for (i, rope) in d.used_tagged("base:rope")?.iter().enumerate() {
        ropes.rawset(Value::Num(i as f64), Value::str(&rope.borrow().get_full_type()));
    }
    let logs = first(&d.created()?)?;
    d.notes(&logs)?.set_str("ropeItems", Value::Table(ropes));
    Ok(())
}

fn untie_logs(d: &mut Deed<'_>) -> LuaResult<()> {
    let logs = first(&d.used()?)?;
    // Tied by nobody (the game's own error): there is no rope to give.
    let Value::Table(ropes) = d.notes(&logs)?.get_str("ropeItems") else { return Ok(()) };
    for k in ropes.keys() {
        if let Some(rope) = ropes.rawget(&k).as_str() {
            d.give_new(rope)?;
        }
    }
    Ok(())
}

fn tackle(d: &mut Deed<'_>) -> LuaResult<()> {
    let rod = first(&d.created()?)?;
    let notes = d.notes(&rod)?;
    for item in d.used()? {
        let kind = Value::str(&item.borrow().get_full_type());
        if tagged(&item, "base:fishingline") {
            notes.set_str("fishing_LineType", kind.clone());
        }
        if tagged(&item, "base:fishinghook") {
            notes.set_str("fishing_HookType", kind);
        }
    }
    Ok(())
}

fn dismantle_net(d: &mut Deed<'_>) -> LuaResult<()> {
    let twine = first(&d.created()?)?;
    d.set(&twine, "setCurrentUses", f64::from(from_to(1, 5)))
}

fn add_to_pack(d: &mut Deed<'_>) -> LuaResult<()> {
    let packs: Vec<_> = d.kept()?.into_iter().filter(|i| is(i, ItemClass::Drainable)).collect();
    let pack = first(&packs)?;
    d.set(&pack, "setCurrentUses", f64::from(uses(&pack) + 1))
}

/// What was left of each thing goes with the box.
fn pack_box(d: &mut Deed<'_>) -> LuaResult<()> {
    let full = first(&d.created()?)?;
    let notes = d.notes(&full)?;
    for (i, item) in d.used_of(ItemClass::Drainable)?.iter().enumerate() {
        notes.set_str(&format!("drainable{i}"), f64::from(uses_left(item)));
    }
    Ok(())
}

fn unpack_box(d: &mut Deed<'_>) -> LuaResult<()> {
    let full = first(&d.used()?)?;
    let notes = d.notes(&full)?;
    for (i, item) in d.created_of(ItemClass::Drainable)?.iter().enumerate() {
        if let Some(left) = notes.get_str(&format!("drainable{i}")).as_num() {
            d.set(item, "setCurrentUsesFloat", left)?;
        }
    }
    Ok(())
}

fn pack_kinds(d: &mut Deed<'_>) -> LuaResult<()> {
    let full = first(&d.created()?)?;
    let notes = d.notes(&full)?;
    let items = d.used()?;
    for (i, item) in items.iter().enumerate() {
        let favourite = d.yes(item, "isFavorite")?;
        notes.set_str(&format!("packedItem{i}"), Value::str(&item.borrow().get_full_type()));
        notes.set_str(&format!("packedItemCondition{i}"), f64::from(item.borrow().condition));
        notes.set_str(&format!("packedItemFavorite{i}"), favourite);
    }
    notes.set_str("numberOfPackedItems", items.len() as f64);
    Ok(())
}

fn unpack_kinds(d: &mut Deed<'_>) -> LuaResult<()> {
    let full = first(&d.used()?)?;
    let notes = d.notes(&full)?;
    let count = notes.get_str("numberOfPackedItems").as_num().unwrap_or(-1.0) as i32;
    if count <= 0 {
        return Ok(());
    }
    for item in d.created()? {
        d.take(&item)?;
    }
    for i in 0..count {
        let kind = notes.get_str(&format!("packedItem{i}"));
        let Some(kind) = kind.as_str().filter(|k| !k.is_empty()) else { break };
        let Some(item) = crate::bind_items::try_create_item(kind, 1.0)? else { continue };
        if let Some(condition) = notes.get_str(&format!("packedItemCondition{i}")).as_num() {
            d.set(&item, "setCondition", condition)?;
        }
        let favourite = notes.get_str(&format!("packedItemFavorite{i}")).truthy();
        d.set(&item, "setFavorite", favourite)?;
        d.give(&item)?;
    }
    Ok(())
}

fn copy_key(d: &mut Deed<'_>) -> LuaResult<()> {
    let keys: Vec<_> = d.items("getAllInputItems")?.into_iter().filter(|i| tagged(i, "base:buildingkey")).collect();
    let id = d.of(&first(&keys)?, "getKeyId")?;
    let copy = first(&d.created()?)?;
    d.set(&copy, "setKeyId", id)
}

fn draw_card(d: &mut Deed<'_>) -> LuaResult<()> {
    let ranks = ["the Ace", "a Two", "a Three", "a Four", "a Five", "a Six", "a Seven", "an Eight", "a Nine", "a Ten", "the Jack", "the Queen", "the King"];
    let suits = ["Clubs", "Diamonds", "Hearts", "Spades"];
    let card = next(52) as usize;
    let card = d.says(&format!("{} of {}", ranks[card % 13], suits[card / 13]), &[])?;
    d.halo(&card)
}

fn roll_dice(d: &mut Deed<'_>) -> LuaResult<()> {
    let dice = first(&d.kept()?)?;
    let sides = [("base:d4", 4), ("base:d6", 6), ("base:d8", 8), ("base:d10", 10), ("base:d12", 12), ("base:d20", 20), ("base:d00", 100)];
    let roll = sides.iter().find(|(tag, _)| tagged(&dice, tag)).map_or(0, |(_, n)| from_to(1, *n));
    d.halo(&roll.to_string())
}

fn scratch_ticket(d: &mut Deed<'_>) -> LuaResult<()> {
    const PRIZES: [(&str, i32); 11] = [
        ("$1", 500),
        ("$2", 300),
        ("$5", 200),
        ("$10", 100),
        ("$20", 50),
        ("$50", 25),
        ("$100", 10),
        ("$500", 5),
        ("$1000", 2),
        ("$5000", 1),
        ("$10000", 1),
    ];
    let ticket = first(&d.created_of(ItemClass::Literature)?)?;
    d.notes(&ticket)?.set_str("scratched", true);
    let called = name(&ticket, d)?;
    if !one_in(5) {
        let called = d.says("IGUI_ScratchingTicketNameLoser", &[&called])?;
        d.set(&ticket, "setName", Value::str(&called))?;
        return d.looks(&ticket, "Item_ScratchTicket_Loser", "ScratchTicket_Loser");
    }
    let mut roll = next(PRIZES.iter().map(|(_, n)| n).sum());
    let prize = PRIZES.iter().find(|(_, n)| {
        roll -= n;
        roll < 0
    });
    let prize = prize.map_or("$1", |(name, _)| name);
    if !d.chr.is_nil() {
        d.halo(prize)?;
    }
    let called = d.says("IGUI_ScratchingTicketNameWinner", &[&called, prize])?;
    d.set(&ticket, "setName", Value::str(&called))?;
    d.looks(&ticket, "Item_ScratchTicket_Winner", "ScratchTicket_Winner")
}

/// Each, by the name the recipes give it.
pub(super) const ALL: [(&str, Does); 74] = [
    ("addGasFilter", |d| put_filter(d, true)),
    ("addOxygenTank", |d| put_filter(d, false)),
    ("addToPack", add_to_pack),
    ("applyLidCondition", lid_of_a_jar),
    ("assignRagFilterLife", rag_filter),
    ("carveSpear", carve_spear),
    ("copyKey", copy_key),
    ("createLogStack", tie_logs),
    ("cutChicken", cut_chicken),
    ("cutFish", cut_fish),
    ("cutSmallAnimal", cut_small_animal),
    ("dismantleElectronics", dismantle_electronics),
    ("dismantleFishingNet", dismantle_net),
    ("dismantleFlashlight", dismantle_torch),
    ("dismantleMiscElectronics", dismantle_misc),
    ("dismantleSpear", dismantle_spear),
    ("drawRandomCard", draw_card),
    ("fireHardenSpear", harden_spear),
    ("fixFishingRope", tackle),
    ("genericBetterFixing", |d| mend(d, 2)),
    ("genericEvenBetterFixing", |d| mend(d, 3)),
    ("genericFixing", |d| mend(d, 1)),
    ("inheritColorFromMaterial", dye),
    ("inheritFoodDisplayName", slice_name),
    ("inheritFoodNameBowl", bowl_name),
    ("knappFlake", knapp_flake),
    ("makeCoffee", make_coffee),
    ("makeJar", make_jar),
    ("makeMilkFromPowder", milk_from_powder),
    ("makeOmelette", make_omelette),
    ("makeSushi", make_sushi),
    ("minorCondition", minor_condition),
    ("name_muffins", muffin_name),
    ("openAndEat", open_and_eat),
    ("openCan", open_can),
    ("openDentedCan", open_dented_can),
    ("openDentedCanKnife", |d| open_can(d).and_then(|()| open_dented_can(d))),
    ("openMacAndCheese", mac_and_cheese),
    ("openMysteryCan", open_mystery_can),
    ("openMysteryCanKnife", |d| open_can(d).and_then(|()| open_mystery_can(d))),
    ("openWaterCan", open_water_can),
    ("openWaterCanKnife", |d| open_can(d).and_then(|()| open_water_can(d))),
    ("pickAramidThread", pick_thread),
    ("placeInBox", pack_box),
    ("placeItemTypeInBox", pack_kinds),
    ("purifyWater", purify_water),
    ("radioCraft", make_radio),
    ("refillBlowTorch", refill_torch),
    ("refillHurricaneLantern", refill_lantern),
    ("refillLighter", refill_lighter),
    ("refillLighterGasoline", fill_lighter),
    ("removeGasFilter", |d| take_filter(d, true)),
    ("removeOxygenTank", |d| take_filter(d, false)),
    ("replaceSawBlade", replace_blade),
    ("ripClothing", rip_clothing),
    ("rollDice", roll_dice),
    ("scrapJewellery", scrap_jewellery),
    ("scratchTicket", scratch_ticket),
    ("setEcruColor", ecru),
    ("sewHideJacket", sew_hide),
    ("sharpenBlade", sharpen),
    ("sharpenBladeGrindstone", grind),
    ("shotgunSawnoff", saw_off),
    ("sliceAnimalHead", slice_head),
    ("slightlyMoreDurable", more_durable),
    ("smeltIronOrSteelIngot", |d| smelt(d, 12)),
    ("smeltIronOrSteelLarge", |d| smelt(d, 4)),
    ("smeltIronOrSteelMedium", |d| smelt(d, 2)),
    ("smeltIronOrSteelMediumPlus", |d| smelt(d, 3)),
    ("smeltIronOrSteelSmall", |d| smelt(d, 1)),
    ("splitLogStack", untie_logs),
    ("torchBatteryInsert", insert_battery),
    ("unpackBox", unpack_box),
    ("unpackItemTypeFromBox", unpack_kinds),
];

pub(super) fn register(b: &ClassBuilder) {
    // `(data, character)`.
    for (name, does) in ALL.into_iter().chain([("untieHeadband", untie_headband as Does)]) {
        b.static_fn(name, move |c| {
            let (data, chr) = (c.arg(0), c.arg(1));
            does(&mut Deed { t: c.thread, data, chr })?;
            Ok(0)
        });
    }
}
