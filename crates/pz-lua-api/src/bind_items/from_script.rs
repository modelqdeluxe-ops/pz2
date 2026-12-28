//! What an item answers from its script (its sounds, how it pours, how long
//! it takes to cook), and the pages, stains and patches that the actions
//! read and change.

use super::deeds::{read, write};
use super::{part_arg, this, GAME_ENTITY_CLASS, INVENTORY_ITEM_CLASS};
use crate::expose::{bool_arg, expose_class, int_arg, num_arg, str_arg};
use crate::item_tooltip::chr::call_or;
use pz_inventory::item::ItemKind;
use pz_inventory::InventoryItem;
use pz_kahlua::{Thread, Value};

const CLOTHING: &str = "zombie.inventory.types.Clothing";
const WEAPON: &str = "zombie.inventory.types.HandWeapon";
const FOOD: &str = "zombie.inventory.types.Food";
const BAG: &str = "zombie.inventory.types.InventoryContainer";
const ALARM_CLOCK: &str = "zombie.inventory.types.AlarmClock";
const LITERATURE: &str = "zombie.inventory.types.Literature";

/// The getters that hand back what the script says.
const OF_SCRIPT: [&str; 20] = [
    "getConditionLowerChance", "getDigType", "getDoubleClickRecipe", "getDropSound", "getFabricType",
    "getFillFromDispenserSound", "getFillFromLakeSound", "getFillFromTapSound", "getFillFromToiletSound",
    "getFireFuelRatio", "getIconsForTexture", "getItemAfterCleaning",
    "getPlaceMultipleSound", "getPlaceOneSound", "getPourType", "hasResearchableRecipes", "isIsCookable", "isSpice",
    "isVisualAid", "getMapID",
];
/// Those of a weapon.
const OF_WEAPON: [&str; 12] = [
    "getDoorHitSound", "getEjectAmmoSound", "getEjectAmmoStartSound", "getEjectAmmoStopSound", "getEnduranceMod",
    "getInsertAmmoSound", "getInsertAmmoStartSound", "getInsertAmmoStopSound", "getSoundRadius", "getSoundVolume",
    "getSwingSound", "isUseEndurance",
];

fn literature(i: &InventoryItem) -> i32 {
    match &i.kind {
        ItemKind::Literature(l) => l.already_read_pages,
        _ => 0,
    }
}

pub(super) fn register(t: &mut Thread) {
    let b = &expose_class(t, INVENTORY_ITEM_CLASS, Some(GAME_ENTITY_CLASS));
    let w = &expose_class(t, WEAPON, Some(INVENTORY_ITEM_CLASS));
    let l = &expose_class(t, LITERATURE, Some(INVENTORY_ITEM_CLASS));
    for (b, name) in OF_SCRIPT.iter().map(|n| (b, n)).chain(OF_WEAPON.iter().map(|n| (w, n))).chain([(l, &"getReadType")]) {
        b.method(name, move |c| {
            let this = c.arg(0);
            let script = call_or(c.thread, &this, "getScriptItem", &[], Value::Nil)?;
            let v = call_or(c.thread, &script, name, &[], Value::Nil)?;
            Ok(c.push(v))
        });
    }
    // Those with an argument.
    for name in ["getReplaceType", "getSoundByID", "getResearchableRecipes"] {
        b.method(name, move |c| {
            let this = c.arg(0);
            let args: Vec<Value> = (1..c.nargs()).map(|i| c.arg(i)).collect();
            let script = call_or(c.thread, &this, "getScriptItem", &[], Value::Nil)?;
            let v = call_or(c.thread, &script, name, &args, Value::Nil)?;
            Ok(c.push(v))
        });
    }
    write(b, "setCustomColor", |i, c| i.custom_color = bool_arg(c, 1));
    write(b, "setCustomName", |i, c| i.custom_name = bool_arg(c, 1));
    write(b, "setRemoteControlID", |i, c| i.remote_control_id = int_arg(c, 1));
    b.method("setColor", |c| {
        let color = c.arg(1);
        let mut v = [1.0f32; 4];
        for (v, get) in v.iter_mut().zip(["getRedFloat", "getGreenFloat", "getBlueFloat", "getAlphaFloat"]) {
            *v = call_or(c.thread, &color, get, &[], Value::Num(1.0))?.as_num().unwrap_or(1.0) as f32;
        }
        let item = this(c)?;
        let mut item = item.borrow_mut();
        item.col = v;
        Ok(0)
    });
    // `getMediaType()`: of the tape or disc it holds; the others none.
    b.method("getMediaType", |c| {
        let this = c.arg(0);
        let media = call_or(c.thread, &this, "getMediaData", &[], Value::Nil)?;
        let v = call_or(c.thread, &media, "getMediaType", &[], Value::Num(-1.0))?;
        Ok(c.push(v))
    });
    b.method("isWaterOnlySource", |c| {
        let this = c.arg(0);
        let fluid = call_or(c.thread, &this, "getFluidContainer", &[], Value::Nil)?;
        let v = call_or(c.thread, &fluid, "isWaterOnlySource", &[], Value::Bool(false))?;
        Ok(c.push(v))
    });

    // The pages read, which a book keeps.
    read(l, "getAlreadyReadPages", |i| Value::from(literature(i)));
    write(l, "setAlreadyReadPages", |i, c| {
        let pages = int_arg(c, 1);
        if let ItemKind::Literature(l) = &mut i.kind {
            l.already_read_pages = pages;
        }
    });

    // The stains by part of the body, which the garment's looks keep.
    let k = &expose_class(t, CLOTHING, Some(INVENTORY_ITEM_CLASS));
    for (name, dirt) in [("getBlood", false), ("getDirt", true)] {
        b.method(name, move |c| {
            let part = part_arg(c, 1);
            let item = this(c)?;
            let item = item.borrow();
            let v = item.visual.as_ref().map_or(0.0, |v| if dirt { v.get_dirt(part) } else { v.get_blood(part) });
            Ok(c.push(f64::from(v)))
        });
    }
    b.method("setDirt", |c| {
        let (part, v) = (part_arg(c, 1), num_arg(c, 2) as f32);
        if let Some(looks) = &mut this(c)?.borrow_mut().visual {
            looks.set_dirt(part, v, super::deeds::PARTS);
        }
        Ok(0)
    });
    // `removePatch(part)`: the hole it covered shows again.
    k.method("removePatch", |c| {
        let part = part_arg(c, 1);
        let (this, kind) = (c.arg(0), c.arg(1));
        let hole = {
            let item = super::this(c)?;
            let mut item = item.borrow_mut();
            let patch = match &mut item.kind {
                ItemKind::Clothing(k) | ItemKind::AlarmClockClothing(k, _) => k.patches.as_mut().and_then(|all| {
                    let at = all.iter().position(|(p, _)| *p as usize == part)?;
                    Some(all.remove(at).1)
                }),
                _ => None,
            };
            if let Some(v) = &mut item.visual {
                v.remove_patch(part);
            }
            patch.filter(|p| p.has_hole).map(|p| (item.condition, p.condition_gain))
        };
        if let Some((condition, gain)) = hole {
            let visual = call_or(c.thread, &this, "getVisual", &[], Value::Nil)?;
            call_or(c.thread, &visual, "setHole", &[kind], Value::Nil)?;
            let item = super::this(c)?;
            super::outcomes::quietly(c.thread, &item, condition - i32::from(gain))?;
        }
        Ok(0)
    });

    let w = &expose_class(t, WEAPON, Some(INVENTORY_ITEM_CLASS));
    read(w, "getWeaponSprite", |i| match &i.kind {
        ItemKind::Weapon(w) => w.weapon_sprite.as_deref().map_or(Value::Nil, Value::str),
        _ => Value::Nil,
    });
    write(w, "setWeaponSprite", |i, c| {
        if let ItemKind::Weapon(w) = &mut i.kind {
            w.weapon_sprite = str_arg(c, 1).map(|s| s.to_string());
        }
    });
    write(w, "setFireMode", |i, c| {
        if let ItemKind::Weapon(w) = &mut i.kind {
            w.fire_mode = str_arg(c, 1).map(|s| s.to_string());
        }
    });
    write(w, "setMaxRange", |i, c| {
        if let ItemKind::Weapon(w) = &mut i.kind {
            w.max_range = num_arg(c, 1) as f32;
        }
    });
    read(w, "getHitChance", |i| match &i.kind {
        ItemKind::Weapon(w) => Value::Num(f64::from(w.hit_chance)),
        _ => Value::Num(0.0),
    });
    register_rest(t);
    // `getFatigueMod(character)`: it tires those who know it well less;
    // `getKnockbackMod(character)`: and an axe pushes more.
    for (name, from, kinds, skilled) in [
        ("getFatigueMod", 8, &["Blunt", "Axe", "Spear"][..], 0.8),
        ("getKnockbackMod", 6, &["Axe"][..], 2.0),
    ] {
        w.method(name, move |c| {
            let (item, who) = (this(c)?, c.arg(1));
            for kind in kinds {
                let one = super::as_loot::script(&item, |s| {
                    s.weapon_categories.iter().flatten().any(|k| k.path().eq_ignore_ascii_case(kind))
                })
                .unwrap_or(false);
                if one && crate::item_tooltip::chr::perk_level(c.thread, &who, kind)? >= from {
                    return Ok(c.push(skilled));
                }
            }
            Ok(c.push(1.0))
        });
    }
}

/// Bags, food, clocks: the few that only one kind of item has.
fn register_rest(t: &mut Thread) {
    let b = &expose_class(t, INVENTORY_ITEM_CLASS, Some(GAME_ENTITY_CLASS));
    b.method("getTooltip", |c| {
        let item = this(c)?;
        let v = match crate::item_tooltip::mod_value(&item, "Tooltip")? {
            Some(own @ Value::Str(_)) => own,
            _ => super::as_loot::script(&item, |s| s.tooltip.clone()).flatten().map_or(Value::Nil, |s| Value::str(&s)),
        };
        Ok(c.push(v))
    });
    b.method("getOwner", |c| {
        let held = c.arg(0);
        let inside = call_or(c.thread, &held, "getContainer", &[], Value::Nil)?;
        let v = if inside.is_nil() { Value::Nil } else { call_or(c.thread, &inside, "getParent", &[], Value::Nil)? };
        let v = if crate::item_tooltip::chr::instance_of(&v, "zombie.characters.IsoGameCharacter") { v } else { Value::Nil };
        Ok(c.push(v))
    });
    b.method("getMaxMilk", |c| {
        let item = this(c)?;
        let v = super::as_loot::script(&item, |s| s.max_milk).unwrap_or(0);
        Ok(c.push(v))
    });
    // What is left of it when it is used up (`ISDumpContentsAction`).
    for (name, deplete) in [("setReplaceOnUse", false), ("setReplaceOnDeplete", true)] {
        b.method(name, move |c| {
            let with = str_arg(c, 1).map(|s| s.to_string());
            let item = this(c)?;
            let mut item = item.borrow_mut();
            let template = std::rc::Rc::make_mut(&mut item.template);
            if deplete {
                template.replace_on_deplete = with;
            } else {
                template.replace_on_use = with;
            }
            Ok(0)
        });
    }

    let f = &expose_class(t, FOOD, Some(INVENTORY_ITEM_CLASS));
    read(f, "isFertilized", |i| Value::Bool(matches!(&i.kind, ItemKind::Food(f) if f.fertilized)));
    read(f, "getMilkType", |i| match &i.kind {
        ItemKind::Food(f) => f.milk_type.as_deref().map_or(Value::Nil, Value::str),
        _ => Value::Nil,
    });
    write(f, "setFertilized", |i, c| {
        if let ItemKind::Food(f) = &mut i.kind {
            f.fertilized = bool_arg(c, 1);
        }
    });
    type Egg = fn(&pz_inventory::item::EggData) -> Value;
    const EGG: [(&str, Egg); 4] = [
        ("getTimeToHatch", |e| Value::Num(f64::from(e.time_to_hatch))),
        ("getFertilizedTime", |e| Value::Num(f64::from(e.fertilized_time))),
        ("getAnimalHatch", |e| Value::str(&e.animal_hatch)),
        ("getAnimalHatchBreed", |e| Value::str(&e.animal_hatch_breed)),
    ];
    for (name, of) in EGG {
        f.method(name, move |c| {
            let v = match &this(c)?.borrow().kind {
                ItemKind::Food(food) => food.egg.as_ref().map_or(Value::Nil, of),
                _ => Value::Nil,
            };
            Ok(c.push(v))
        });
    }
    write(f, "setTimeToHatch", |i, c| {
        if let ItemKind::Food(food) = &mut i.kind {
            if let Some(egg) = &mut food.egg {
                egg.time_to_hatch = (int_arg(c, 1) as f32 * crate::live_animals::view::hatching()) as i32;
            }
        }
    });

    let bag = &expose_class(t, BAG, Some(INVENTORY_ITEM_CLASS));
    bag.method("getDirtiness", |c| {
        let env = super::item_env();
        let item = this(c)?;
        let item = item.borrow();
        let v = crate::bind_item_name::dirt_of_bag(&item, env.context().assets());
        Ok(c.push(f64::from(v)))
    });
    let clock = &expose_class(t, ALARM_CLOCK, Some(INVENTORY_ITEM_CLASS));
    clock.method("getSoundRadius", |c| {
        let item = this(c)?;
        let v = super::as_loot::script(&item, |s| s.sound_radius).unwrap_or(0);
        Ok(c.push(v))
    });
}
