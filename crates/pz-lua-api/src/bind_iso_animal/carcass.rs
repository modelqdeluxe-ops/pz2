//! The corpse of an animal in a trailer, where it goes as the animal it was.

use super::*;
use crate::bind_dead_body::dead_body_of;

fn data(thread: &mut Thread, body: &Value) -> LuaResult<Option<pz_kahlua::TableRef>> {
    if dead_body_of(body).is_none() {
        return Ok(None);
    }
    Ok(method(thread, body, "getModData", &[])?.as_table().cloned())
}

/// What `setAnimalBodyData` wrote that it takes up; more than any trailer
/// has for what is no animal.
pub(crate) fn size(thread: &mut Thread, body: &Value) -> LuaResult<f32> {
    let size = data(thread, body)?.map(|d| d.get_str("animalTrailerSize"));
    Ok(size.and_then(|s| s.as_num()).map_or(f32::INFINITY, |s| s as f32))
}

/// `IsoAnimal.createAnimalFromCorpse(body)`, dead.
pub(crate) fn back_to_animal(thread: &mut Thread, body: &Value) -> LuaResult<Option<LuaGameCharacterRef>> {
    let (Some(data), Some(dead)) = (data(thread, body)?, dead_body_of(body)) else { return Ok(None) };
    let at = {
        let b = dead.try_borrow().map_err(|_| busy())?;
        (b.base.x, b.base.y, b.base.z)
    };
    let Value::Str(kind) = data.get_str("AnimalType") else { return Ok(None) };
    let Some(animal) = globals::made(at, &kind.to_string(), &data.get_str("AnimalBreed"), false)? else { return Ok(None) };
    let this = character_value(&animal);
    for (from, to) in [
        ("getCustomName", "setCustomName"),
        ("getModData", "setModData"),
        ("getAnimalGenome", "copyGenome"),
        ("getAnimalGeneticDisorder", "copyGeneticDisorder"),
    ] {
        let had = method(thread, body, from, &[])?;
        if !had.is_nil() {
            method(thread, &this, to, &[had])?;
        }
    }
    let was = method(thread, body, "getAnimalVisual", &[])?;
    let skin = method(thread, &was, "getSkinTexture", &[])?;
    let visual = method(thread, &this, "getAnimalVisual", &[])?;
    method(thread, &visual, "setSkinTextureName", &[skin])?;
    let weight = method(thread, body, "getWeight", &[])?;
    let its = method(thread, &this, "getData", &[])?;
    method(thread, &its, "setWeight", &[weight])?;
    method(thread, &this, "setHealth", &[Value::Num(0.0)])?;
    Ok(Some(animal))
}

/// `square.removeCorpse(body, false)`.
pub(crate) fn off_the_ground(thread: &mut Thread, body: &Value) -> LuaResult<()> {
    let square = method(thread, body, "getSquare", &[])?;
    method(thread, &square, "removeCorpse", &[body.clone(), Value::Bool(false)])?;
    Ok(())
}

/// The corpse in the hands of `player` is no longer there.
pub(crate) fn out_of_hands(thread: &mut Thread, player: &Value) -> LuaResult<()> {
    let item = method(thread, player, "getPrimaryHandItem", &[])?;
    let bag = method(thread, player, "getInventory", &[])?;
    if !item.is_nil() {
        method(thread, &bag, "Remove", &[item])?;
    }
    for hand in ["setPrimaryHandItem", "setSecondaryHandItem"] {
        method(thread, player, hand, &[Value::Nil])?;
    }
    Ok(())
}
