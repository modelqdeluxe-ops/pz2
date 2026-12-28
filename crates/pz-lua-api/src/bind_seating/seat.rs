//! Sitting down on a piece of furniture: where to stand before, what it
//! sounds like and when it can no longer be sat on (`SeatingManager.
//! getAdjacentPosition`, `PlayerSitOnFurnitureState`).

use std::cell::RefCell;

use pz_kahlua::{LuaResult, Value};
use pz_world::IsoDirections;

use super::{object_sprite_name, shared_seating_manager, split_sprite_name};
use crate::bind_character_sim::LuaGameCharacterRef;
use crate::bind_world::square_coords;
use crate::bind_world_object::{object_from_value, object_ref, object_square};

/// The sides one sits down from, and the turn of the body from looking
/// where the seat looks, in degrees.
pub const SIDES: [(&str, f32); 3] = [("Front", 0.0), ("Left", 90.0), ("Right", -90.0)];
/// `dm.scale(1.5F)`: a step of the animation in squares.
const STEP_SCALE: f32 = 1.5;
/// How far the animations step back, while nobody has loaded them.
const USUAL_STEP: (f32, f32) = (0.0, -0.45);

thread_local! {
    static STEPS: RefCell<[(f32, f32); 3]> = const { RefCell::new([USUAL_STEP; 3]) };
}

/// The way the body goes in the animation of each side ([`SIDES`]), from
/// its first frame to its last, not scaled yet.
pub fn set_steps(steps: [(f32, f32); 3]) {
    STEPS.with(|s| *s.borrow_mut() = steps.map(|(x, y)| (x * STEP_SCALE, y * STEP_SCALE)));
}

/// Where to stand to sit down on `furniture` looking to `direction`, from
/// its `side`; none when it is off the map, cannot be sat on that way or
/// `seating.txt` closes the side.
pub(crate) fn beside(furniture: &Value, direction: &str, side: &str) -> LuaResult<Option<[f32; 3]>> {
    let Some(object) = object_from_value(furniture) else { return Ok(None) };
    let Some((sx, sy, sz)) = square_coords(&object_square(object)?) else { return Ok(None) };
    let Some(name) = object_sprite_name(furniture) else { return Ok(None) };
    let Some((tileset, col, row)) = split_sprite_name(&name) else { return Ok(None) };
    let manager = shared_seating_manager();
    let manager = manager.borrow();
    let Some(position) = manager.merged.get_tile(tileset, col, row).and_then(|t| t.position_by_id(direction)) else { return Ok(None) };
    let closed = match side {
        "Left" => position.properties.contains_key("BlockLeft"),
        "Right" => position.properties.contains_key("BlockRight"),
        _ => false,
    };
    if closed {
        return Ok(None);
    }
    let from = SIDES.iter().position(|(s, _)| *s == side).unwrap_or(0);
    let looks = match direction {
        "N" => 180.0,
        "W" => 90.0,
        "E" => 270.0,
        _ => 0.0,
    };
    let (sin, cos) = (f64::from(looks + SIDES[from].1)).to_radians().sin_cos();
    let (x, y) = STEPS.with(|s| s.borrow()[from]);
    let (x, y) = (f64::from(x), f64::from(y));
    let step = ((x * cos - y * sin) as f32, (x * sin + y * cos) as f32);
    let [right, _, down] = position.translate;
    Ok(Some([sx as f32 + 0.5 + right - step.0, sy as f32 + 0.5 + down - step.1, sz as f32]))
}

/// `PlayerSitOnFurnitureState.enter`: puts the character beside its seat.
/// The way it has to look there.
pub fn sit_down(chr: &LuaGameCharacterRef) -> LuaResult<Option<IsoDirections>> {
    use pz_anim::AnimationVariableSource;
    let (seat, looks, side) = {
        let c = chr.borrow();
        let Some(looks) = c.path.sit_on_furniture_direction else { return Ok(None) };
        (c.sit_on_furniture_object.clone().unwrap_or(Value::Nil), looks, c.get_variable_string("SitOnFurnitureDirection"))
    };
    let Some([x, y, _]) = beside(&seat, &format!("{looks:?}"), &side)? else { return Ok(None) };
    // Two eighths of a turn, to the right or to the left.
    let before = match &*side {
        "Left" => looks.turned(-2),
        "Right" => looks.turned(2),
        _ => looks,
    };
    let mut c = chr.borrow_mut();
    c.vars.x = x;
    c.vars.y = y;
    let (dx, dy) = pz_characters::character::combat::direction_vector(before);
    c.set_forward_direction(dx, dy);
    Ok(Some(before))
}

/// `SitDown<material>` or `StandUp<material>` of the character's seat.
pub fn sound(chr: &LuaGameCharacterRef, down: bool) -> Option<String> {
    let seat = chr.borrow().sit_on_furniture_object.clone()?;
    object_from_value(&seat)?;
    let made_of = object_sprite_name(&seat).and_then(|n| crate::bind_sprites::sprite_property(&n, "SeatMaterial")).flatten();
    Some(format!("{}{}", if down { "SitDown" } else { "StandUp" }, made_of.as_deref().unwrap_or("Fabric")))
}

/// The seat was taken away, or somebody else sits on it already
/// (`isFurnitureOccupied`).
pub fn lost(chr: &LuaGameCharacterRef, everybody: &[LuaGameCharacterRef]) -> bool {
    use pz_anim::AnimationVariableSource;
    let seat = |c: &LuaGameCharacterRef| c.borrow().sit_on_furniture_object.as_ref().and_then(|s| object_ref(s).ok().flatten());
    let Some(mine) = seat(chr) else { return true };
    everybody.iter().any(|other| {
        !std::rc::Rc::ptr_eq(other, chr)
            && other.borrow().get_variable_string("SitOnFurnitureAnim") == "Idle"
            && seat(other) == Some(mine)
    })
}
