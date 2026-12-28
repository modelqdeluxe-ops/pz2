//! People with a name, each at their own place of the map.

use super::*;

/// Somebody with a name, where they are found.
fn one(s: &mut Stage<'_>, spot: &Spot, outfit: &str, female: i32, skin: i32, name: (&str, &str)) -> LuaResult<Option<(LuaGameCharacterRef, Value)>> {
    let Some(at) = spot.bare(s)? else { return Ok(None) };
    named(s, at, outfit, female, skin, name)
}

fn named(
    s: &mut Stage<'_>,
    at: At,
    outfit: &str,
    female: i32,
    skin: i32,
    name: (&str, &str),
) -> LuaResult<Option<(LuaGameCharacterRef, Value)>> {
    let Some(who) = s.zombies_at(at, 1, Some(outfit), Some(female))?.into_iter().next() else { return Ok(None) };
    let person = s.known(&who, skin, name)?;
    Ok(Some((who, person)))
}

fn press_card(s: &mut Stage<'_>, who: &LuaGameCharacterRef, person: &Value) -> LuaResult<()> {
    if let Some(card) = s.make("Base.PressID")? {
        s.call(&item_value(&card), "nameAfterDescriptor", std::slice::from_ref(person))?;
        carries(who, &card);
    }
    Ok(())
}

/// Somebody famous, among those who had come to see them.
fn mobbed(s: &mut Stage<'_>, spot: &Spot, outfit: &str, female: i32, skin: i32, name: (&str, &str)) -> LuaResult<Option<(LuaGameCharacterRef, Value)>> {
    let Some(at) = spot.bare(s)? else { return Ok(None) };
    s.zombies_at(at, between(15, 20), None, None)?;
    let found = named(s, at, outfit, female, skin, name)?;
    if let Some((who, _)) = &found {
        crate::lua_zombies::dress(s.t, who, crate::lua_zombies::Dress::Hurt);
    }
    Ok(found)
}

pub(super) fn jackie(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    match one(s, spot, "Jackie_Jaye", 100, 1, ("Jackie", "Jaye"))? {
        Some((who, person)) => press_card(s, &who, &person),
        None => Ok(()),
    }
}

pub(super) fn duke(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    one(s, spot, "Duke", 0, 4, ("Duke", "Redding")).map(|_| ())
}

pub(super) fn frank(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    mobbed(s, spot, "FrankHemingway", 0, 1, ("Frank", "Hemingway")).map(|_| ())
}

pub(super) fn kirsty(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    match mobbed(s, spot, "KirstyKormick", 100, 4, ("Kirsty", "Cormick"))? {
        Some((who, person)) => press_card(s, &who, &person),
        None => Ok(()),
    }
}

pub(super) fn twiggy(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let Some((who, _)) = one(s, spot, "Sir_Twiggy", 0, 0, ("Ted", "Wigginton"))? else { return Ok(()) };
    if let Some(paper) = s.make("Base.OfficialDocument")? {
        let name = crate::bind_text::translate("IGUI_Document_Twiggys");
        s.call(&item_value(&paper), "setName", &[Value::str(&name)])?;
        carries(&who, &paper);
    }
    Ok(())
}

/// A hiker by the fire, with what he cooked in.
pub(super) fn dean(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    let middle = spot.middle();
    if !there(middle) {
        return Ok(());
    }
    s.clean_around(middle)?;
    s.simple_fire(middle)?;
    s.drop(middle, "Base.TinCanEmpty")?;
    s.drop(middle, pick(&["Base.PanForged", "Base.PotForged", "Base.MetalCup"]))?;
    spot.bed(s, |s, at, north| s.lean_to(at, north))?;
    for _ in 0..2 {
        if let Some(at) = spot.free(s)? {
            s.litter(at, "oldShelterClutter")?;
        }
    }
    one(s, spot, "Dean", 0, 1, ("Dean", "Porch")).map(|_| ())
}

/// The ranger, and the basket of a picnic he had confiscated.
pub(super) fn ranger(s: &mut Stage<'_>, spot: &Spot) -> LuaResult<()> {
    spot.cleared(s)?;
    let middle = spot.middle();
    let body = s.body(middle, &Body { blood: 100, outfit: Some("Ranger"), ..Default::default() })?;
    if let Some(body) = body {
        s.blood(middle, 100)?;
        s.torn_clothes(&body)?;
    }
    if there(middle) {
        s.drop(beside(middle, any_way()), "Base.Bag_PicnicBasket")?;
    }
    Ok(())
}
