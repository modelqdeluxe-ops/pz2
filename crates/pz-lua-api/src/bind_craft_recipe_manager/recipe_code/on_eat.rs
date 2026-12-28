//! `RecipeCodeOnEat`: what some things do to whoever takes them, besides
//! feeding (`OnEat = RecipeCodeOnEat.<name>`); and `RecipeCodeOnCooked`, what
//! becomes of some foods once cooked.

use super::deed::{is, npe, one_in, Deed};
use crate::bind_items::{item_arg_value, ItemRef};
use crate::expose::ClassBuilder;
use crate::item_tooltip::chr::static_field;
use pz_inventory::ItemClass;
use pz_kahlua::{LuaResult, Value};

type Does = fn(&mut Deed<'_>, &ItemRef, f32) -> LuaResult<()>;

/// `character.getStats().<deed>(CharacterStat.<stat>, by)`.
fn stat(d: &mut Deed<'_>, deed: &str, stat: &str, by: f32) -> LuaResult<()> {
    let chr = d.chr.clone();
    let stats = d.ask(&chr, "getStats", &[])?;
    let stat = static_field(d.t, "CharacterStat", stat);
    d.ask(&stats, deed, &[stat, Value::Num(f64::from(by))]).map(drop)
}

fn most_of(d: &mut Deed<'_>, stat: &str) -> LuaResult<f32> {
    let stat = static_field(d.t, "CharacterStat", stat);
    Ok(d.ask(&stat, "getMaximumValue", &[])?.as_num().unwrap_or(1.0) as f32)
}

/// Who smokes is relieved; who does not feels sick, and may cough.
fn nicotine(d: &mut Deed<'_>, item: &ItemRef, share: f32) -> LuaResult<()> {
    let share = if is(item, ItemClass::Food) { share } else { 1.0 };
    let sick = d.num(item, "getFoodSicknessChange")?;
    let stress = d.num(item, "getStressChange")?;
    let smokes = d.has_trait("SMOKER")?;
    if smokes {
        stat(d, "add", "UNHAPPINESS", stress * share)?;
        stat(d, "add", "STRESS", stress * share)?;
        let most = most_of(d, "NICOTINE_WITHDRAWAL")?;
        stat(d, "remove", "NICOTINE_WITHDRAWAL", most * share)?;
        let chr = d.chr.clone();
        let stats = d.ask(&chr, "getStats", &[])?;
        let which = static_field(d.t, "CharacterStat", "NICOTINE_WITHDRAWAL");
        let left = d.ask(&stats, "get", &[which])?.as_num().unwrap_or(0.0);
        d.ask(&chr, "setTimeSinceLastSmoke", &[Value::Num(left / f64::from(most))])?;
    } else {
        stat(d, "add", "FOOD_SICKNESS", sick * share)?;
    }
    stat(d, "add", "HUNGER", -0.03)?;
    let one_of = d.num(item, if smokes { "getInverseCoughProbabilitySmoker" } else { "getInverseCoughProbability" })?;
    if one_of > 0.0 && one_in(one_of as i32) {
        let chr = d.chr.clone();
        d.ask(&chr, "triggerCough", &[])?;
    }
    Ok(())
}

fn correction_fluid(d: &mut Deed<'_>, item: &ItemRef, _: f32) -> LuaResult<()> {
    stat(d, "remove", "UNHAPPINESS", 5.0)?;
    stat(d, "remove", "BOREDOM", 5.0)?;
    let sick = d.num(item, "getFoodSicknessChange")?;
    stat(d, "add", "FOOD_SICKNESS", sick)
}

fn rat_poison(d: &mut Deed<'_>, item: &ItemRef, _: f32) -> LuaResult<()> {
    for what in ["POISON", "THIRST"] {
        let most = most_of(d, what)?;
        stat(d, "set", what, most)?;
    }
    let sick = d.num(item, "getFoodSicknessChange")?;
    stat(d, "add", "FOOD_SICKNESS", sick)
}

/// Berries and mushrooms: some of them are bad.
fn wild_food(d: &mut Deed<'_>, item: &ItemRef, share: f32) -> LuaResult<()> {
    if d.num(item, "getPoisonPower")? > 0.0 {
        stat(d, "add", "FOOD_SICKNESS", 50.0 * share)?;
    }
    Ok(())
}

pub(super) const EATEN: [(&str, Does); 4] = [
    ("consumeNicotine", nicotine),
    ("consumeCorrectionFluid", correction_fluid),
    ("consumeRatPoison", rat_poison),
    ("consumeWildFoodGeneric", wild_food),
];

/// `(item, character[, percent])`.
pub(super) fn register(b: &ClassBuilder) {
    for (name, does) in EATEN {
        b.static_fn(name, move |c| {
            let (item, chr) = (item_arg_value(&c.arg(0)).ok_or_else(npe)?, c.arg(1));
            let share = c.arg(2).as_num().unwrap_or(1.0) as f32;
            does(&mut Deed { t: c.thread, data: Value::Nil, chr }, &item, share)?;
            Ok(0)
        });
    }
}

/// Of `RecipeCodeOnCooked`: `(food)`.
pub(super) fn register_cooked(b: &ClassBuilder) {
    // `cannedFood`: a jar boiled keeps for months, as aged as it was.
    b.static_fn("cannedFood", |c| {
        let food = item_arg_value(&c.arg(0)).ok_or_else(npe)?;
        let mut d = Deed { t: c.thread, data: Value::Nil, chr: Value::Nil };
        let aged = d.num(&food, "getAge")? / d.num(&food, "getOffAgeMax")?;
        d.set(&food, "setOffAgeMax", 1560.0)?;
        d.set(&food, "setOffAge", 730.0)?;
        d.set(&food, "setAge", f64::from(1560.0 * aged))?;
        Ok(0)
    });
    // `nameCakePrep`: the mix is a cake now, whatever it was called.
    b.static_fn("nameCakePrep", |c| {
        let cake = item_arg_value(&c.arg(0)).ok_or_else(npe)?;
        let sm = crate::bind_registry::shared_script_manager();
        let raw = crate::item_picker::find_item(&sm, "Base.CakeRaw").map(|i| i.borrow().display_name());
        let mut d = Deed { t: c.thread, data: Value::Nil, chr: Value::Nil };
        d.set(&cake, "setCustomName", true)?;
        d.set(&cake, "setName", Value::str(&raw.ok_or_else(npe)?))?;
        Ok(0)
    });
}
