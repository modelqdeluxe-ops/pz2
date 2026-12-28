//! What stories change of the ground: tents, fires, benches and the earth
//! under them.

use pz_kahlua::{LuaResult, Value};
use pz_world::IsoObjectRef;

use super::stage::*;
use crate::bind_map_objects::{apply_tile, PlacedTile};
use crate::bind_world::{current_cell, look_at_world, square_value};
use crate::bind_world_object::object_from_value;
use crate::item_tooltip::chr::call_or;

/// Something to cook on or to sit around.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fire {
    Camp,
    /// A ring of stones.
    Pit,
    /// One with a grill.
    CookingPit,
    Brazier,
}

impl Stage<'_> {
    /// `Class.new(...)`.
    pub fn new_of(&mut self, class: &str, args: &[Value]) -> LuaResult<Value> {
        self.statics(class, "new", args)
    }

    /// A function of a class; nothing without it.
    pub fn statics(&mut self, class: &str, name: &str, args: &[Value]) -> LuaResult<Value> {
        let function = match self.t.globals().get_str(class) {
            Value::Table(class) => class.get_str(name),
            _ => Value::Nil,
        };
        if function.is_nil() {
            return Ok(Value::Nil);
        }
        self.t.call1(&function, args)
    }

    pub fn floor(&mut self, at: At) -> LuaResult<Option<IsoObjectRef>> {
        let floor = self.square(at, "getFloor", &[])?;
        Ok(object_from_value(&floor).map(|o| o.object.clone()))
    }

    pub fn floor_picture(&mut self, at: At) -> LuaResult<Option<String>> {
        let Some(floor) = self.floor(at)? else { return Ok(None) };
        crate::bind_climb::with_query_world(|w| Ok(w.env().sprite_name(&floor.borrow())))
    }

    /// Bare earth or sand.
    pub fn earthy(&mut self, at: At) -> LuaResult<bool> {
        Ok(self.floor_picture(at)?.is_some_and(|f| is_earth(&f)))
    }

    /// Takes everything off the square but its floor and what lies loose on
    /// it (`cleanSquareForStory`).
    pub fn clean(&mut self, at: At) -> LuaResult<()> {
        if !there(at) {
            return Ok(());
        }
        self.square(at, "removeBlood", &[Value::Bool(false), Value::Bool(false)])?;
        let floor = self.floor(at)?;
        let gone: Vec<_> = things(at)?
            .into_iter()
            .filter(|o| !o.loose && !floor.as_ref().is_some_and(|f| std::rc::Rc::ptr_eq(f, &o.object)))
            .collect();
        for o in gone.into_iter().rev() {
            self.take_away(&o)?;
        }
        self.no_dead(at)?;
        self.settled(at)
    }

    /// Takes the dead off a square.
    pub fn no_dead(&mut self, at: At) -> LuaResult<()> {
        let dead = self.square(at, "getDeadBodys", &[])?;
        let dead = match &dead {
            Value::Object(o) => o.as_any().downcast_ref::<crate::bind_java_util::JavaList>().map(|l| l.snapshot()),
            _ => None,
        };
        for body in dead.unwrap_or_default() {
            self.square(at, "removeCorpse", &[body, Value::Bool(false)])?;
        }
        Ok(())
    }

    /// Takes something off its square.
    pub fn take_away(&mut self, o: &Thing) -> LuaResult<()> {
        let gone = PlacedTile::Remove { object: o.object.clone(), transmit: false, safe: None };
        apply_tile(self.t, o.at, gone).map(|_| ())
    }

    /// The square has changed, and its neighbours look at it again.
    pub fn settled(&mut self, at: At) -> LuaResult<()> {
        apply_tile(self.t, at, PlacedTile::RecalcNeighbours { reverse: true }).map(|_| ())
    }

    /// The same with the squares around it.
    pub fn clean_around(&mut self, at: At) -> LuaResult<()> {
        self.clean(at)?;
        for way in pz_world::IsoDirections::ALL {
            self.clean(crate::new_chunk::beside(at, way))?;
        }
        Ok(())
    }

    /// Trodden earth in the grass, and its edges (`dirtStamp`).
    pub fn earth(&mut self, at: At) -> LuaResult<()> {
        let Some(picture) = self.floor_picture(at)? else { return Ok(()) };
        if is_earth(&picture) {
            return Ok(());
        }
        let floor = self.square(at, "getFloor", &[])?;
        self.call(&floor, "clearAttachedAnimSprite", &[])?;
        self.call(&floor, "setOverlaySprite", &[Value::Nil])?;
        let picture = if one_in(4) { 64 } else { between(69, 72) };
        self.call(&floor, "setSpriteFromName", &[Value::str(&format!("blends_natural_01_{picture}"))])?;
        for (way, rare, usual) in [(N, 75, 79), (S, 72, 76), (E, 73, 77), (W, 74, 78)] {
            let to = crate::new_chunk::beside(at, way);
            if self.floor_picture(to)?.is_none_or(|f| is_earth(&f)) {
                continue;
            }
            self.clean(to)?;
            let edge = format!("blends_natural_01_{}", if one_in(4) { rare } else { usual });
            let floor = self.square(to, "getFloor", &[])?;
            self.call(&floor, "addAttachedAnimSpriteByName", &[Value::str(&edge)])?;
            self.settled(to)?;
        }
        Ok(())
    }

    /// An object by its picture next to what there already is.
    pub fn add_tile(&mut self, at: At, picture: &str) -> LuaResult<()> {
        if there(at) {
            apply_tile(self.t, at, PlacedTile::Named(picture.into()))?;
            self.wakes(at)?;
        }
        Ok(())
    }

    /// The same instead of what there is, on trodden earth if `earth`.
    pub fn tile(&mut self, at: At, picture: &str, earth: bool) -> LuaResult<()> {
        self.clean(at)?;
        if earth && there(at) {
            self.earth(at)?;
        }
        self.add_tile(at, picture)
    }

    /// The scripts of the game that look after some objects (fires, traps,
    /// rain barrels) hear of the new ones (`MapObjects`).
    fn wakes(&mut self, at: At) -> LuaResult<()> {
        let square = look_at_world(|w| Some(w.cell.as_ref()?.get_grid_square(at.0, at.1, at.2)?.clone()));
        let Some(square) = square else { return Ok(()) };
        let sprites = crate::bind_sprites::manager()?;
        for new in [true, false] {
            crate::bind_map_objects::dispatch_square(self.t, &square, &sprites, None, new)?;
        }
        Ok(())
    }

    /// `new Class(cell, square, picture)` on its square.
    pub fn made(&mut self, class: &str, at: At, picture: &str, special: bool) -> LuaResult<Value> {
        let here = square_value(at.0, at.1, at.2);
        let made = self.new_of(class, &[current_cell(), here.clone(), Value::str(picture)])?;
        let add = if special { "AddSpecialObject" } else { "AddTileObject" };
        call_or(self.t, &here, add, &[made.clone()], Value::Nil)?;
        Ok(made)
    }

    pub fn fire(&mut self, at: At, fire: Fire) -> LuaResult<()> {
        if !there(at) {
            return Ok(());
        }
        self.earth(at)?;
        let picture = match fire {
            Fire::Camp => return self.tile(at, "camping_01_6", true),
            Fire::Pit => "camping_03_16",
            Fire::CookingPit => "camping_03_19",
            Fire::Brazier => "crafted_02_42",
        };
        self.clean(at)?;
        self.made("IsoFireplace", at, picture, false)?;
        self.wakes(at)
    }

    /// Where a camper made a fire: with nothing special, or any kind.
    pub fn simple_fire(&mut self, at: At) -> LuaResult<()> {
        self.fire(at, pick(&[Fire::Camp, Fire::Pit]))
    }

    pub fn any_fire(&mut self, at: At) -> LuaResult<()> {
        self.fire(at, pick(&[Fire::Camp, Fire::Pit, Fire::CookingPit]))
    }

    pub fn fire_or_pit(&mut self, at: At) -> LuaResult<()> {
        self.fire(at, pick(&[Fire::Camp, Fire::CookingPit]))
    }

    pub fn barbecue(&mut self, at: At, picture: &str) -> LuaResult<()> {
        if there(at) {
            self.made("IsoBarbecue", at, picture, false)?;
            self.wakes(at)?;
        }
        Ok(())
    }

    /// A barrel where wood turns into charcoal.
    pub fn charcoal_burner(&mut self, at: At) -> LuaResult<()> {
        if !there(at) {
            return Ok(());
        }
        self.clean_around(at)?;
        self.earth(at)?;
        let (kind, picture) = pick(&[("DarkGreenBarrel", 50), ("LightGreenBarrel", 48), ("OrangeBarrel", 49), ("MetalDrum", 51)]);
        let script = self.entity(&format!("Base.Charcoal_Burner_{kind}"))?;
        if script.is_nil() {
            return Ok(());
        }
        let made = self.made("IsoBarbecue", at, &format!("crafted_02_{picture}"), true)?;
        self.statics("GameEntityFactory", "CreateIsoObjectEntity", &[made, script, Value::Bool(true)])?;
        Ok(())
    }

    fn entity(&mut self, name: &str) -> LuaResult<Value> {
        let scripts = self.statics("ScriptManager", "getInstance", &[])?;
        let scripts = if scripts.is_nil() { self.global("getScriptManager", &[])? } else { scripts };
        self.call(&scripts, "getGameEntityScript", &[Value::str(name)])
    }

    /// A global function of Lua; nothing without it.
    pub fn global(&mut self, name: &str, args: &[Value]) -> LuaResult<Value> {
        let function = self.t.globals().get_str(name);
        if function.is_nil() {
            return Ok(Value::Nil);
        }
        self.t.call1(&function, args)
    }

    /// A bench or a machine to work with (`addWorkstationEntity`).
    pub fn machine(&mut self, at: At, kind: &str, picture: &str) -> LuaResult<()> {
        self.square(at, "addWorkstationEntity", &[Value::str(kind), Value::str(picture)]).map(|_| ())
    }

    pub fn generator(&mut self, kind: &str, at: At) -> LuaResult<()> {
        let Some(item) = self.make(kind)? else { return Ok(()) };
        let args = [crate::bind_items::item_value(&item), current_cell(), square_value(at.0, at.1, at.2)];
        self.new_of("IsoGenerator", &args).map(|_| ())
    }

    /// A box that looks like something else, of a kind of container
    /// (`plankstash`).
    pub fn build_box(&mut self, at: At, picture: &str, kind: &str) -> LuaResult<()> {
        let here = square_value(at.0, at.1, at.2);
        let made =
            self.new_of("IsoThumpable", &[current_cell(), here.clone(), Value::str(picture), Value::Bool(false), Value::Nil])?;
        if made.is_nil() {
            return Ok(());
        }
        self.call(&made, "setIsThumpable", &[Value::Bool(false)])?;
        let inside = self.new_of("ItemContainer", &[Value::str(kind), here.clone(), made.clone()])?;
        self.call(&made, "setContainer", &[inside])?;
        self.square(at, "AddSpecialObject", &[made])?;
        self.settled(at)
    }

    // ---- to sleep ----

    /// `(x, y, z)` is the square of the feet to the south or the east.
    pub fn sleeping_bag(&mut self, at: At, north: bool) -> LuaResult<()> {
        let i = roll(10) * 8 + if one_in(2) { 4 } else { 0 };
        let (head, feet) = if north { (i + 3, i + 2) } else { (i, i + 1) };
        self.pair(at, north, "camping_02", [head, feet], false)
    }

    pub fn mattress(&mut self, at: At, north: bool) -> LuaResult<()> {
        self.pair(at, north, "carpentry_02", if north { [79, 78] } else { [76, 77] }, true)
    }

    /// Two pictures of a sheet, that of the head first.
    fn pair(&mut self, (x, y, z): At, north: bool, sheet: &str, [head, feet]: [i32; 2], earth: bool) -> LuaResult<()> {
        let other = if north { (x, y - 1, z) } else { (x - 1, y, z) };
        self.tile(other, &format!("{sheet}_{head}"), earth)?;
        self.tile((x, y, z), &format!("{sheet}_{feet}"), earth)
    }

    pub fn tent(&mut self, (x, y, z): At, north: bool) -> LuaResult<()> {
        if one_in(5) {
            return if north {
                self.pair((x, y - 1, z), true, "camping_01", [1, 0], false)
            } else {
                self.pair((x - 1, y, z), false, "camping_01", [2, 3], false)
            };
        }
        let colour = roll(4) * 32;
        for i in 0..8 {
            let (row, along) = (i / 4, i % 4);
            let (at, n) =
                if north { ((x - 1 + row, y - along, z), i) } else { ((x - 3 + along, y - 1 + row, z), 16 + i) };
            self.tile(at, &format!("camping_04_{}", n + colour), false)?;
        }
        Ok(())
    }

    pub fn tent_or_bag(&mut self, (x, y, z): At, north: bool) -> LuaResult<()> {
        if one_in(2) {
            self.tent((x, y, z), north)
        } else {
            self.sleeping_bag(if north { (x, y + 1, z) } else { (x + 1, y, z) }, north)
        }
    }

    /// Something made of branches or a sheet.
    pub fn lean_to(&mut self, at: At, north: bool) -> LuaResult<()> {
        let (north, pictures) = match (north, roll(3)) {
            (true, 0) => (true, [5, 4]),
            (true, 1) => (true, [13, 12]),
            (true, _) => (false, [26, 27]),
            (false, 0) => (false, [2, 3]),
            (false, 1) => (false, [14, 15]),
            (false, _) => (true, [25, 24]),
        };
        self.pair(at, north, "camping_03", pictures, true)
    }

    /// Any of those. One of branches opens the other way.
    pub fn shelter(&mut self, at: At, north: bool) -> LuaResult<()> {
        if one_in(2) {
            self.tent_or_bag(at, north)
        } else {
            self.lean_to(at, !north)
        }
    }

    /// Rubbish on the floor.
    pub fn trash(&mut self, at: At) -> LuaResult<()> {
        let n = roll(51);
        self.add_tile(at, &format!("trash_01_{}", if n > 12 { n + 12 } else { n }))
    }
}

/// The pictures of bare earth and of sand.
fn is_earth(picture: &str) -> bool {
    let Some((sheet, n)) = picture.rsplit_once('_') else { return false };
    let Ok(n) = n.parse::<i32>() else { return false };
    match sheet {
        "blends_natural_01" => matches!(n, 0 | 5..=7 | 64 | 69..=71 | 80 | 85..=87),
        "floors_exterior_natural" => matches!(n, 16..=19 | 24),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earth_is_told_from_grass() {
        assert!(is_earth("blends_natural_01_64") && is_earth("blends_natural_01_6") && is_earth("blends_natural_01_87"));
        assert!(!is_earth("blends_natural_01_21") && !is_earth("floors_interior_tilesandwood_01_64") && !is_earth(""));
    }
}
