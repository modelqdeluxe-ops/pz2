//! Fertilized eggs (`Food.checkEggHatch`): an hour of the game at a time,
//! kept warm, until what is inside comes out.

use super::turn::{leaves_floor, on_floor, Turn};
use crate::bind_character_sim::{character_value, LuaGameCharacterRef};
use crate::bind_item_container as bags;
use crate::bind_items::item_value;
use crate::item_tooltip::chr::{call_or, instance_of, is_player};
use pz_characters::pz_animals::save::gene_from_saved;
use pz_inventory::item::EggData;
use pz_inventory::shared::{container_of, ItemRef};
use pz_kahlua::{LuaResult, Thread, Value};

const VEHICLE: &str = "zombie.vehicles.BaseVehicle";

/// Whether the egg is no more.
pub(super) fn hatches(turn: &mut Turn, t: &mut Thread, item: &ItemRef) -> LuaResult<bool> {
    let hour = turn.hour;
    let due = {
        let Ok(mut i) = item.try_borrow_mut() else { return Ok(false) };
        let clock = i.clock.egg_hour;
        let pz_inventory::ItemKind::Food(f) = &mut i.kind else { return Ok(false) };
        if !f.fertilized || clock == hour {
            return Ok(false);
        }
        let Some(egg) = f.egg.as_mut().filter(|e| !e.animal_hatch.is_empty()) else { return Ok(false) };
        egg.fertilized_time += 1;
        let due = (egg.fertilized_time >= egg.time_to_hatch).then(|| {
            egg.fertilized_time = 0;
            egg.clone()
        });
        i.clock.egg_hour = hour;
        due
    };
    let Some(egg) = due else { return Ok(false) };
    let bag = container_of(item).filter(|c| !c.borrow().kind.eq_ignore_ascii_case("floor"));
    let holder = bag.as_ref().map_or(Value::Nil, bags::parent);
    let floor = on_floor(item);
    let place = |t: &mut Thread, v: &Value| -> LuaResult<(f32, f32, f32)> {
        let mut at = [0.0f32; 3];
        for (at, name) in at.iter_mut().zip(["getX", "getY", "getZ"]) {
            *at = call_or(t, v, name, &[], Value::Num(0.0))?.as_num().unwrap_or(0.0).floor() as f32;
        }
        Ok((at[0], at[1], at[2]))
    };
    let trailer = instance_of(&holder, VEHICLE)
        && call_or(t, &holder, "getAnimalTrailerSize", &[], Value::Num(0.0))?.as_num().is_some_and(|s| s > 0.0);
    let at = match floor {
        Some((x, y, z)) => (x as f32, y as f32, z as f32),
        None if trailer || is_player(&holder) => place(t, &holder)?,
        None if bag.is_some() => (0.0, 0.0, 0.0),
        None => return Ok(false),
    };
    let Some(baby) = chick(&egg, at)? else { return Ok(false) };
    let v = character_value(&baby);
    if let Some(bag) = &bag {
        // In a bag or a cupboard it is something to carry.
        let Some(carried) = crate::bind_items::try_create_item("Base.Animal", 1.0)? else { return Ok(false) };
        call_or(t, &item_value(&carried), "setAnimal", &[v], Value::Nil)?;
        bags::add_item(t, bag, Some(carried))?;
        bags::remove(t, bag, item)?;
    } else {
        call_or(t, &v, "addToWorld", &[], Value::Nil)?;
        let object = crate::bind_world_object::get_world_item(item)?;
        leaves_floor(t, item, &object)?;
    }
    Ok(true)
}

/// The animal of an egg, in the world for nobody yet.
pub(crate) fn chick(egg: &EggData, at: (f32, f32, f32)) -> LuaResult<Option<LuaGameCharacterRef>> {
    let breed = Value::str(egg.animal_hatch_breed.as_str());
    let Some(baby) = crate::bind_iso_animal::made(at, &egg.animal_hatch, &breed, false)? else { return Ok(None) };
    if let Some(f) = baby.borrow_mut().animal_fields_mut() {
        for gene in &egg.genome {
            f.animal.full_genome.insert(gene.name.clone(), gene_from_saved(gene));
        }
        f.animal.attach_back_to_mother = egg.mother_id;
        f.animal.check_genetic_disorder();
    }
    Ok(Some(baby))
}
