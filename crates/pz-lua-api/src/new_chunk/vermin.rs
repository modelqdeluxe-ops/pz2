//! Rats, mice and raccoons: more of them as the days go by, around rubbish
//! and bodies (`IsoChunk.addRatsAfterLoading`, `AddCorpses`).

use super::ranch::animal;
use super::{any_way, ask, beside, call, free, is, one_in, At};
use crate::bind_world::{look_at_world, square_value};
use pz_core::random::{next, next_float, next_range};
use pz_kahlua::{LuaResult, Thread, Value};

/// `SandboxOptions.getCurrentRatIndex()`.
pub(crate) fn index() -> i32 {
    let days = crate::bind_climate::world_age_days_since_begin();
    crate::bind_sandbox::with_current(|s| s.current_rat_index(f64::from(days as f32))).unwrap_or(0)
}

/// What there is around a square, as far as rats mind.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Quarter {
    /// `StreetPoor` or a trailer park.
    pub poor: bool,
    pub rich: bool,
    pub below: bool,
}

impl Quarter {
    /// They come if a roll of this is under the index.
    pub(super) fn odds(self) -> i32 {
        let mut n = 400;
        if self.poor {
            n /= 2;
        }
        if self.rich {
            n *= 2;
        }
        if self.below {
            n /= 2;
        }
        n
    }

    /// How many at the very most, with this index.
    pub(super) fn most(self, index: i32) -> i32 {
        (index / 10 * if self.poor { 2 } else { 1 }).clamp(1, 7)
    }
}

struct Place {
    quarter: Quarter,
    /// Where there are white rats.
    school: bool,
}

fn place(t: &mut Thread, at: At) -> LuaResult<Place> {
    let named = look_at_world(|w| {
        let meta = w.meta_grid.as_ref()?;
        let of = |kind: &str| {
            let ids = meta.get_zones_at(at.0, at.1, 0);
            ids.into_iter().map(|id| meta.zone(id)).find(|z| z.zone_type.eq_ignore_ascii_case(kind)).map(|z| z.name.clone())
        };
        Some((of("ZombiesType"), of("LootZone")))
    });
    let (who, loot) = named.unwrap_or_default();
    let (who, loot) = (who.unwrap_or_default(), loot.unwrap_or_default());
    let zone = ask(t, at, "getZoneType", &[])?.as_str().unwrap_or_default().to_owned();
    let building = ask(t, at, "getBuilding", &[])?;
    let mut school = !building.is_nil() && who == "University";
    if !building.is_nil() {
        for room in ["laboratory", "classroom", "secondaryclassroom"] {
            school |= call(t, &building, "hasRoom", &[Value::str(room)])?.truthy();
        }
    }
    Ok(Place {
        quarter: Quarter {
            poor: who == "StreetPoor" || zone == "TrailerPark",
            rich: who == "Rich" || loot == "Rich",
            below: at.2 < 0,
        },
        school,
    })
}

/// `canSpawnVermin()`. It asks for the region too, which every square has.
pub(crate) fn can_live(t: &mut Thread, at: At) -> LuaResult<bool> {
    Ok(!is(t, at, "isVehicleIntersecting")?
        && !is(t, at, "isWaterSquare")?
        && is(t, at, "isSolidFloor")?
        && (at.2 == 0 || !is(t, at, "isOutside")?))
}

/// A square next to this one where something could be.
fn next_to(t: &mut Thread, at: At) -> LuaResult<Option<At>> {
    let to = beside(at, any_way());
    Ok((free(t, to, true)? && is(t, to, "isSolidFloor")?).then_some(to))
}

/// It runs, if there is a way, or is about to do something.
fn startled(t: &mut Thread, who: &Value, from: At, to: Option<At>) -> LuaResult<bool> {
    if one_in(3) {
        call(t, who, "setStateEventDelayTimer", &[Value::from(0.0)])?;
        return Ok(true);
    }
    let Some(to) = to else { return Ok(false) };
    let square = square_value(to.0, to.1, to.2);
    let runs = !ask(t, from, "isBlockedTo", &[square.clone()])?.truthy();
    if runs {
        call(t, who, "fleeTo", &[square])?;
    }
    Ok(runs)
}

/// The square has rubbish and nobody had been here.
pub(super) fn around_rubbish(t: &mut Thread, chunk: (i32, i32)) -> LuaResult<()> {
    let index = index();
    if index <= 0 {
        return Ok(());
    }
    for at in rubbish(chunk) {
        if !can_live(t, at)? {
            continue;
        }
        let place = place(t, at)?;
        if next(place.quarter.odds()) < index {
            nest(t, at, &place, place.quarter.most(index))?;
        } else if is(t, at, "isOutside")? && next(600) < index && free(t, at, true)? {
            let kind = if one_in(2) { "raccoonsow" } else { "raccoonboar" };
            let raccoon = animal(t, at, kind, Some("grey"))?;
            let to = next_to(t, at)?;
            startled(t, &raccoon, at, to)?;
        }
    }
    Ok(())
}

/// The squares of the chunk with rubbish or a bin (`hasTrash()`).
fn rubbish(chunk: (i32, i32)) -> Vec<At> {
    let Ok(sprites) = crate::bind_sprites::manager() else { return Vec::new() };
    let Ok(sprites) = sprites.try_borrow() else { return Vec::new() };
    look_at_world(|w| {
        let Some(chunk) = w.cell.as_ref().and_then(|c| c.chunks.get(&chunk)) else { return Vec::new() };
        chunk
            .squares()
            .filter_map(|square| {
                let square = square.try_borrow().ok()?;
                let trash = square.objects.iter().any(|o| {
                    let Ok(o) = o.try_borrow() else { return false };
                    let sprite = o.sprite.try_read(&sprites).ok().flatten();
                    sprite.is_some_and(|s| {
                        s.name.as_deref().is_some_and(|n| n.contains("trash"))
                            || s.properties.has_name(&sprites.alias, "IsTrashCan")
                    })
                });
                trash.then_some((square.x, square.y, square.z))
            })
            .collect()
    })
}

fn nest(t: &mut Thread, at: At, place: &Place, most: i32) -> LuaResult<()> {
    let mice = !is(t, at, "isOutside")? && one_in(3);
    let (kind, female, dung) =
        if mice { ("mouse", "mousefemale", "Base.Dung_Mouse") } else { ("rat", "ratfemale", "Base.Dung_Rat") };
    let breed = if place.school && !one_in(3) {
        "white"
    } else if mice {
        "deer"
    } else {
        "grey"
    };
    let more = next_range(1, most);
    if free(t, at, true)? {
        let one = animal(t, at, if one_in(2) { female } else { kind }, Some(breed))?;
        let to = next_to(t, at)?;
        startled(t, &one, at, to)?;
    }
    let mut taken = Vec::new();
    for _ in 0..more {
        let Some(here) = next_to(t, at)?.filter(|s| !taken.contains(s)) else { continue };
        let one = animal(t, here, kind, Some(breed))?;
        let to = next_to(t, at)?.filter(|s| !taken.contains(s));
        if !startled(t, &one, here, to)? {
            taken.push(here);
        }
    }
    droppings(t, at, dung, most)?;
    let bin = ask(t, at, "getTrashReceptacle", &[])?;
    let bin = call(t, &bin, "getContainer", &[])?;
    if !bin.is_nil() {
        for _ in 0..next_range(0, most) {
            if let Some(item) = crate::bind_items::try_create_item(dung, 1.0)? {
                call(t, &bin, "AddItem", &[crate::bind_items::item_value(&item)])?;
            }
        }
    }
    Ok(())
}

fn droppings(t: &mut Thread, at: At, dung: &str, most: i32) -> LuaResult<()> {
    for _ in 0..next_range(0, most) {
        let Some(here) = next_to(t, at)? else { continue };
        let Some(item) = crate::bind_items::try_create_item(dung, 1.0)? else { continue };
        crate::bind_items::initialise_item(t, &item);
        crate::world_actions::place(here, &item, next_float(0.2, 0.8), next_float(0.2, 0.8), 0.0)?;
    }
    Ok(())
}

/// The rats of a body that lies at `at`.
pub(super) fn around_body(t: &mut Thread, at: At) -> LuaResult<()> {
    let index = index();
    if index <= 0 || !can_live(t, at)? {
        return Ok(());
    }
    let place = place(t, at)?;
    if next(place.quarter.odds()) >= index {
        return Ok(());
    }
    let most = place.quarter.most(index);
    let breed = if place.school && !one_in(3) { "white" } else { "grey" };
    let kind = || if one_in(2) { "rat" } else { "ratfemale" };
    animal(t, at, kind(), Some(breed))?;
    for _ in 1..next_range(1, most) {
        if let Some(here) = next_to(t, at)? {
            let one = animal(t, here, kind(), Some(breed))?;
            startled(t, &one, here, Some(at))?;
        }
    }
    droppings(t, at, "Base.Dung_Rat", most)
}
