//! What a stretch of map has when somebody comes to it: the animals of the
//! farms, bodies on the ground and those that feed on them, blood, somebody
//! the dead have just caught, vermin around the rubbish, and the grass that
//! has grown again (what `IsoChunk.doLoadGridsquare` adds).

use crate::bind_character_sim::{character_value, LuaGameCharacterRef};
use crate::bind_world::{look_at_world, square_value, with_world};
use crate::item_tooltip::chr::call_or;
use crate::lua_zombies::{self, Dress, Order};
use pz_core::random::{next, next_float, next_range};
use pz_kahlua::{LuaResult, Thread, Value};
use pz_world::save::visual::DeadBodyRef;
use pz_world::zones::ZoneId;
use pz_world::IsoDirections;
use std::cell::Cell;
use std::rc::Rc;

pub(crate) mod ranch;
pub(crate) mod vermin;
#[cfg(test)]
mod tests;

/// A square.
pub(crate) type At = (i32, i32, i32);

thread_local! {
    /// `IsoWorld.timeSinceLastSurvivorInHorde`, in new chunks.
    static UNTIL_SURVIVOR: Cell<i32> = const { Cell::new(4000) };
}

/// Another world.
pub fn reset() {
    UNTIL_SURVIVOR.with(|u| u.set(4000));
}

fn call(t: &mut Thread, on: &Value, name: &str, args: &[Value]) -> LuaResult<Value> {
    call_or(t, on, name, args, Value::Nil)
}

/// What the square says of itself: nothing if it is not there.
fn ask(t: &mut Thread, at: At, name: &str, args: &[Value]) -> LuaResult<Value> {
    if !there(at) {
        return Ok(Value::Nil);
    }
    call(t, &square_value(at.0, at.1, at.2), name, args)
}

pub(crate) fn is(t: &mut Thread, at: At, name: &str) -> LuaResult<bool> {
    Ok(ask(t, at, name, &[])?.truthy())
}

pub(crate) fn free(t: &mut Thread, at: At, of_movers: bool) -> LuaResult<bool> {
    Ok(ask(t, at, "isFree", &[Value::Bool(of_movers)])?.truthy())
}

pub(crate) fn there((x, y, z): At) -> bool {
    look_at_world(|w| w.cell.as_ref().is_some_and(|c| c.get_grid_square(x, y, z).is_some()))
}

pub(crate) fn beside((x, y, z): At, dir: IsoDirections) -> At {
    let (dx, dy) = dir.delta();
    (x + dx, y + dy, z)
}

/// `IsoDirections.getRandom()`.
fn any_way() -> IsoDirections {
    IsoDirections::ALL[next(8) as usize]
}

/// One in `n`.
fn one_in(n: i32) -> bool {
    next(n) == 0
}

/// `time_since_apo` of the sandbox: 1 when the world has just ended.
fn time_since_apo() -> i32 {
    crate::bind_sandbox::current_int("TimeSinceApo").unwrap_or(1)
}

/// `Zombies` of the sandbox: from insane, 1, to none at all, 6.
fn population() -> i32 {
    crate::bind_sandbox::current_int("Zombies").unwrap_or(4)
}

/// The chunk is on the map with everything it has. `new`: nobody had been
/// there before.
pub fn arrives(t: &mut Thread, chunk: (i32, i32), new: bool) {
    let tell = |what: &str, done: LuaResult<()>| {
        if let Err(e) = done {
            eprintln!("{what} of the chunk {chunk:?}: {e}");
        }
    };
    tell("The ranches", ranch::fill(t, chunk));
    tell("The grass", crate::bare_grass::grow_again(chunk));
    crate::stories::chunk_arrives(chunk, new);
    crate::rooms_seen::chunk_arrives(chunk);
    if !new {
        return;
    }
    tell("The survivor", survivor(t, chunk));
    let odds = (5 + time_since_apo()).min(20);
    if one_in(odds) {
        tell("The bodies", corpses(t, chunk));
    }
    if one_in(odds * 2) {
        tell("The blood", blood(t, chunk));
    }
    tell("The vermin", vermin::around_rubbish(t, chunk));
}

/// The zones that touch the chunk.
fn zones(chunk: (i32, i32)) -> Vec<ZoneId> {
    look_at_world(|w| {
        w.meta_grid.as_ref().and_then(|m| m.get_chunk_data(chunk.0, chunk.1)).map_or_else(Vec::new, |c| c.zones().to_vec())
    })
}

// ---- bodies ----

/// `IsoMetaChunk.getZombieIntensity()` for a chunk the map gives `of_map`
/// and a sandbox with `population`; how much there is to see of the dead.
fn intensity(of_map: u8, everywhere: bool, population: i32, roll: &mut dyn FnMut(i32) -> i32) -> f32 {
    let of_map = if everywhere { 128.0 } else { f32::from(of_map) };
    let (more, one_in) = match population {
        1 => (4.0, 500),
        2 => (3.0, 588),
        3 => (2.0, 666),
        5 => (0.35, 1500),
        6 => (0.0, 1000),
        _ => (1.0, 1000),
    };
    let part = of_map * 0.5 * more / 255.0;
    if roll(3) == 0 {
        return 0.0;
    }
    if (roll(one_in) as f32) < part * 5.0 && population != 6 {
        return 12.0;
    }
    0.06 + 11.94 * part
}

fn intensity_here(chunk: (i32, i32)) -> Option<f32> {
    let of_map =
        look_at_world(|w| Some(w.meta_grid.as_ref()?.get_chunk_data(chunk.0, chunk.1)?.get_zombie_intensity()))?;
    let everywhere = crate::bind_sandbox::current_int("Distribution") == Some(2);
    Some(intensity(of_map, everywhere, population(), &mut next))
}

/// How many times something happens for `amount`: below one, a chance.
fn times(amount: f32) -> i32 {
    if amount < 1.0 {
        i32::from((next(100) as f32) < amount * 100.0)
    } else {
        next(amount as i32)
    }
}

/// `VirtualZombieManager.canSpawnAt`: free, and not a hole between walls.
pub(crate) fn can_stand(t: &mut Thread, at: At) -> LuaResult<bool> {
    if !free(t, at, false)? || is(t, at, "HasStairs")? {
        return Ok(false);
    }
    let shut = |t: &mut Thread, at: At, dir: IsoDirections| -> LuaResult<bool> {
        let to = beside(at, dir);
        if !there(to) {
            return Ok(false);
        }
        Ok(ask(t, at, "isBlockedTo", &[square_value(to.0, to.1, to.2)])?.truthy())
    };
    use IsoDirections::{E, N, S, W};
    // Between two walls it has to lead somewhere, one way or the other.
    for (walls, ways) in [([N, S], [W, E]), ([W, E], [N, S])] {
        if !(shut(t, at, walls[0])? && shut(t, at, walls[1])?) {
            continue;
        }
        let mut dead_ends = 0;
        for way in ways {
            let mut on = at;
            loop {
                if !(shut(t, on, walls[0])? && shut(t, on, walls[1])?) || !there(beside(on, way)) {
                    break;
                }
                if shut(t, on, way)? {
                    dead_ends += 1;
                    break;
                }
                on = beside(on, way);
            }
        }
        if dead_ends == 2 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `RandomizedWorldBase.is2x2AreaClear`: a body fits lying down.
fn room_to_lie(t: &mut Thread, at: At) -> LuaResult<bool> {
    fn clear(t: &mut Thread, at: At) -> LuaResult<bool> {
        if !can_stand(t, at)? || is(t, at, "HasTree")? {
            return Ok(false);
        }
        let properties = ask(t, at, "getProperties", &[])?;
        for flag in ["bed", "waterPiped"] {
            let flag = crate::expose::enum_value(crate::bind_iso_enums::ISO_FLAG_TYPE, flag);
            if call(t, &properties, "has", &[flag])?.truthy() {
                return Ok(false);
            }
        }
        Ok(true)
    }
    if !clear(t, at)? {
        return Ok(false);
    }
    let room = ask(t, at, "getRoomID", &[])?;
    for dir in [IsoDirections::N, IsoDirections::W, IsoDirections::NW] {
        let to = beside(at, dir);
        if !clear(t, to)?
            || ask(t, at, "isSomethingTo", &[square_value(to.0, to.1, to.2)])?.truthy()
            || !ask(t, to, "getRoomID", &[])?.raw_equals(&room)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A square of the ground floor for which `good`, out of a hundred.
fn some_square(
    t: &mut Thread,
    chunk: (i32, i32),
    good: impl Fn(&mut Thread, At) -> LuaResult<bool>,
) -> LuaResult<Option<At>> {
    for _ in 0..100 {
        let (x, y) = (next(10), next(10));
        // Two in ten fall outside the chunk.
        if x < 8 && y < 8 && good(t, (chunk.0 * 8 + x, chunk.1 * 8 + y, 0))? {
            return Ok(Some((chunk.0 * 8 + x, chunk.1 * 8 + y, 0)));
        }
    }
    Ok(None)
}

/// `n` splats up to a square and a half around, of the kinds from `first`.
pub(crate) fn splats((x, y, z): At, n: i32, first: i32) -> LuaResult<()> {
    let around = |c: i32| c as f32 + next(3000) as f32 / 1000.0 - 1.0;
    let drops: Vec<_> = (0..n).map(|_| (around(x), around(y), z as f32, first + next(20 - first))).collect();
    splat(&drops)
}

/// `IsoChunk.addBloodSplat(x, y, z, kind)` for each.
pub(crate) fn splat(drops: &[(f32, f32, f32, i32)]) -> LuaResult<()> {
    let age = crate::bind_climate::shared_game_time().borrow().world_age_hours();
    let sprites = crate::bind_sprites::manager()?;
    let sprites = sprites.try_borrow().map_err(|_| crate::bind_world_object::borrowed("IsoSpriteManager"))?;
    with_world(|w| {
        let Some(cell) = w.cell.as_mut() else { return };
        for &(x, y, z, kind) in drops {
            let chunk = ((x.floor() as i32).div_euclid(8), (y.floor() as i32).div_euclid(8));
            if let Some(chunk) = cell.chunks.get_mut(&chunk) {
                chunk.add_blood_splat(x, y, z, kind, age, |sq| sq.treat_as_solid_floor(&sprites));
            }
        }
    });
    Ok(())
}

/// Five, ten or `most` more: how much blood there is somewhere.
fn mess([few, some, most]: [i32; 3]) -> i32 {
    let n = if one_in(10) { some } else { few };
    if one_in(40) {
        most
    } else {
        n
    }
}

/// `IsoGridSquare.addCorpse(skeleton)`: somebody of the area, long dead.
fn corpse(t: &mut Thread, at: At, skeleton: bool) -> LuaResult<Option<DeadBodyRef>> {
    splats(at, mess([14, 50, 100]), 0)?;
    let (x, y, z) = (at.0 as f32, at.1 as f32, at.2 as f32);
    let who = lua_zombies::body(&Order { x, y, z, dir: Some(any_way()), ..Default::default() })?;
    let value = character_value(&who);
    who.borrow_mut().health = 0.0;
    if skeleton {
        call(t, &value, "setSkeleton", &[Value::Bool(true)])?;
        let skin = call(t, &value, "getHumanVisual", &[])?;
        call(t, &skin, "setSkinTextureIndex", &[Value::from(2)])?;
    } else {
        lua_zombies::dress(t, &who, Dress::Random);
        for _ in 0..10 {
            call(t, &value, "addHole", &[Value::Nil])?;
            call(t, &value, "addBlood", &[Value::Nil, Value::Bool(false), Value::Bool(true), Value::Bool(false)])?;
            call(t, &value, "addDirt", &[Value::Nil, Value::Nil, Value::Bool(false)])?;
        }
        call(t, &value, "DoZombieInventory", &[])?;
    }
    lua_zombies::dead_body(t, &who, true, true)
}

/// Somebody who has been dead for some time (`IsoGridSquare.addCorpse()`).
pub(crate) fn somebody_dead(t: &mut Thread, at: At) -> LuaResult<Option<DeadBodyRef>> {
    let skeleton = one_in(15 - time_since_apo());
    corpse(t, at, skeleton)
}

/// `createRandomDeadBody(square, blood)`: somebody dead, dressed, with what
/// they had on them.
pub(crate) fn stranger(t: &mut Thread, at: At, blood: i32) -> LuaResult<Option<DeadBodyRef>> {
    let within = |c: i32| c as f32 + next_float(0.05, 0.95);
    let (x, y, z) = (within(at.0), within(at.1), at.2 as f32);
    let who = lua_zombies::body(&Order { x, y, z, dir: Some(any_way()), ..Default::default() })?;
    let value = character_value(&who);
    who.borrow_mut().health = 0.0;
    lua_zombies::dress(t, &who, Dress::Random);
    for _ in 0..blood {
        call(t, &value, "addBlood", &[Value::Nil, Value::Bool(false), Value::Bool(true), Value::Bool(false)])?;
    }
    call(t, &value, "DoZombieInventory", &[])?;
    lua_zombies::dead_body(t, &who, true, true)
}

/// `IsoChunk.AddCorpses`: a body, or bones, and sometimes who feeds on it,
/// rats, or somebody who only looks dead.
fn corpses(t: &mut Thread, chunk: (i32, i32)) -> LuaResult<()> {
    let Some(amount) = intensity_here(chunk) else { return Ok(()) };
    if population() == 6 || times(amount * 0.1) == 0 {
        return Ok(());
    }
    let Some(at) = some_square(t, chunk, room_to_lie)? else { return Ok(()) };
    splats(at, mess([14, 50, 100]), 0)?;
    let skeleton = one_in(15 - time_since_apo());
    let Some(body) = corpse(t, at, skeleton)? else { return Ok(()) };
    if one_in(if skeleton { 6 } else { 3 }) {
        fed_on(t, at, &body, next_range(1, 4))?;
    } else if !skeleton && one_in(10) {
        let mut body = body.borrow_mut();
        body.fake_dead = true;
        body.crawling = one_in(5);
    }
    vermin::around_body(t, at)
}

/// The id of a body that lies on a square.
pub(crate) fn corpse_on(at: At, body: &DeadBodyRef) -> Option<i64> {
    look_at_world(|w| {
        let square = w.cell.as_ref()?.get_grid_square(at.0, at.1, at.2)?;
        let square = square.borrow();
        let i = square.static_moving.iter().position(|b| Rc::ptr_eq(b, body))?;
        Some(pz_world_states::corpse_id(at.0, at.1, at.2, i))
    })
}

/// `VirtualZombieManager.createEatingZombies(body, n)`.
pub(crate) fn fed_on(t: &mut Thread, at: At, body: &DeadBodyRef, n: i32) -> LuaResult<()> {
    let (x, y, z) = {
        let b = body.borrow();
        (b.base.x, b.base.y, b.base.z)
    };
    let Some(corpse) = corpse_on(at, body) else { return Ok(()) };
    use IsoDirections::{E, N, S, W};
    // Each on a side, looking at it.
    let sides = [(-0.5, 0.0, E), (0.5, 0.0, W), (0.0, -0.5, S), (0.0, 0.5, N)];
    for (dx, dy, dir) in sides.into_iter().take(n as usize) {
        let (x, y) = (x + dx, y + dy);
        let on = (x.floor() as i32, y.floor() as i32, at.2);
        let reaches =
            on == at || !ask(t, at, "isBlockedTo", &[square_value(on.0, on.1, on.2)])?.truthy();
        if !reaches || !can_stand(t, on)? {
            continue;
        }
        if let Some(zombie) = lua_zombies::make(t, Order { x, y, z, dir: Some(dir), ..Default::default() })? {
            lua_zombies::eats(&zombie, corpse);
        }
    }
    Ok(())
}

/// `IsoChunk.AddBlood`: something happened here.
fn blood(t: &mut Thread, chunk: (i32, i32)) -> LuaResult<()> {
    let Some(amount) = intensity_here(chunk) else { return Ok(()) };
    let much = if one_in(40) { 10.0 } else { 0.0 };
    for _ in 0..times(amount * 0.1 + much) {
        if let Some(at) = some_square(t, chunk, |t, at| free(t, at, false))? {
            splats(at, mess([5, 10, 20]), 8)?;
        }
    }
    Ok(())
}

// ---- the living ----

/// `IsoChunk.addSurvivorInHorde`: on a road, once in a long while, fifteen
/// to twenty of them and in the middle one that was better prepared.
fn survivor(t: &mut Thread, chunk: (i32, i32)) -> LuaResult<()> {
    let wait = UNTIL_SURVIVOR.with(|u| {
        u.set((u.get() - 1).max(0));
        u.get()
    });
    if wait > 0 || population() == 6 {
        return Ok(());
    }
    let days = crate::bind_climate::world_age_days_since_begin() as f32;
    let odds = 0.4 * ((4.0 + days * 0.03) as i32).min(15) as f32;
    for id in zones(chunk) {
        let road = look_at_world(|w| {
            let z = w.meta_grid.as_ref()?.zone(id);
            (z.zone_type == "Nav" && z.hour_last_seen == 0 && !z.have_construction).then_some((z.x, z.y, z.w, z.h))
        });
        let Some((x, y, w, h)) = road else { continue };
        if UNTIL_SURVIVOR.with(Cell::get) > 0 || next_float(0.0, 500.0) >= odds {
            continue;
        }
        with_world(|w| {
            if let Some(meta) = w.meta_grid.as_mut() {
                meta.zone_mut(id).hour_last_seen += 1;
            }
        });
        UNTIL_SURVIVOR.with(|u| u.set(5000));
        let middle = |from: i32, long: i32, chunk: i32| {
            let (from, to) = (from.max(chunk * 8), (from + long).min((chunk + 1) * 8));
            from + (to - from) / 2
        };
        surrounded(t, chunk, (middle(x, w, chunk.0), middle(y, h, chunk.1), 0))?;
    }
    Ok(())
}

/// Ground where something may lie, though somebody stands on it.
pub(crate) fn open_floor(t: &mut Thread, at: At) -> LuaResult<bool> {
    Ok(there(at) && !is(t, at, "isSolid")? && !is(t, at, "isSolidTrans")? && !is(t, at, "HasTree")?)
}

/// `isGoodSquare()` outside and without a car on it.
fn open_ground(t: &mut Thread, at: At) -> LuaResult<bool> {
    Ok(!is(t, at, "isWaterSquare")?
        && is(t, at, "isSolidFloor")?
        && !is(t, at, "HasStairs")?
        && !is(t, at, "isVehicleIntersecting")?
        && ask(t, at, "getBuilding", &[])?.is_nil()
        && free(t, at, false)?)
}

fn surrounded(t: &mut Thread, chunk: (i32, i32), middle: At) -> LuaResult<()> {
    let mut around = Vec::new();
    for dx in -3..3 {
        for dy in -3..3 {
            let at = (middle.0 + dx, middle.1 + dy, 0);
            if (at.0.div_euclid(8), at.1.div_euclid(8)) == chunk && open_ground(t, at)? {
                around.push(at);
            }
        }
    }
    if around.is_empty() {
        return Ok(());
    }
    let one = |t: &mut Thread, at: At, outfit: Option<&str>| -> LuaResult<Option<LuaGameCharacterRef>> {
        let (x, y) = (at.0 as f32 + 0.5, at.1 as f32 + 0.5);
        lua_zombies::make(t, Order { x, y, z: 0.0, dir: Some(any_way()), outfit, ..Default::default() })
    };
    for _ in 0..next_range(15, 20) {
        one(t, around[next(around.len() as i32) as usize], None)?;
    }
    if around.contains(&middle) {
        let ready = ["Survivalist", "Survivalist02", "Survivalist03", "Survivalist04", "Survivalist05"];
        one(t, middle, Some(ready[next(5) as usize]))?;
    }
    Ok(())
}
