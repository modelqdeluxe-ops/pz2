//! What every story has at hand: squares, rooms and furniture to look at;
//! and people, bodies, things and blood to put there.

use pz_kahlua::{LuaResult, Thread, Value};
use pz_inventory::shared::{inventory_of, ContainerRef, ItemRef};
use pz_world::objects::ObjectKind;
use pz_world::save::visual::DeadBodyRef;
use pz_world::{IsoDirections, IsoObjectRef};

use crate::bind_character_sim::{character_value, LuaGameCharacterRef};
use crate::bind_items::as_loot::{self, tag};
use crate::bind_items::{initialise_item, item_value, try_create_item};
use crate::bind_randomized_world::{clutter, clutter_item};
use crate::bind_world::{look_at_world, square_value};
use crate::bind_world_object::object_value;
use crate::item_tooltip::chr::call_or;
use super::Bit;
use crate::lua_zombies::{self, Dress, Order};
use crate::new_chunk::{can_stand, free, is};

pub(crate) use crate::new_chunk::{beside, there, At};
pub(crate) use pz_core::random::{next as roll, next_float as float, next_range as between};
pub(crate) use IsoDirections::{E, N, NW, S, W};

/// Once in `n` times.
pub(crate) fn one_in(n: i32) -> bool {
    roll(n) == 0
}

pub(crate) fn percent(n: i32) -> bool {
    roll(100) < n
}

/// Any of these.
pub(crate) fn pick<T: Copy>(of: &[T]) -> T {
    of[roll(of.len() as i32) as usize]
}

pub(crate) fn any_way() -> IsoDirections {
    IsoDirections::ALL[roll(8) as usize]
}

/// The angle of a direction, east is 0 and south a quarter of a turn.
pub(crate) fn angle(dir: IsoDirections) -> f32 {
    let (dx, dy) = dir.delta();
    (dy as f32).atan2(dx as f32)
}

/// The direction nearest to an angle.
pub(crate) fn towards(way: f32) -> IsoDirections {
    let turns = (-std::f32::consts::FRAC_PI_2 - way) / std::f32::consts::FRAC_PI_4;
    IsoDirections::ALL[(turns.round() as i32).rem_euclid(8) as usize]
}

/// Something of one of the game's lists of clutter.
pub(crate) fn some(list: &str) -> Option<String> {
    match list {
        "kidClutter" if one_in(100) => Some("Base.SpiffoBig".into()),
        "sidetableClutter" if one_in(10) => clutter_item("watchClutter"),
        _ => clutter_item(list),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Room {
    pub id: usize,
    pub name: String,
    pub level: i32,
    pub area: i32,
    pub explored: bool,
    /// `(x, y, w, h)` of its rectangles.
    rects: Vec<(i32, i32, i32, i32)>,
}

impl Room {
    /// The squares of the room, loaded or not.
    pub fn squares(&self) -> impl Iterator<Item = At> + '_ {
        let one = |&(x, y, w, h): &(i32, i32, i32, i32)| (x..x + w).flat_map(move |x| (y..y + h).map(move |y| (x, y)));
        self.rects.iter().flat_map(one).map(|(x, y)| (x, y, self.level))
    }

    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }
}

/// A building of the map as it was when the story began.
#[derive(Clone, Debug)]
pub(crate) struct House {
    pub id: usize,
    pub x: i32,
    pub y: i32,
    pub x2: i32,
    pub y2: i32,
    pub rooms: Vec<Room>,
}

impl House {
    pub fn of(id: usize) -> Option<House> {
        look_at_world(|w| {
            let meta = w.meta_grid.as_ref()?;
            let def = meta.building_defs.get(id)?;
            let rooms = def.rooms.iter().map(|r| {
                let r = (r.0 as usize, &meta.room_defs[r.0 as usize]);
                Room {
                    id: r.0,
                    name: r.1.name.clone(),
                    level: r.1.level,
                    area: r.1.area,
                    explored: r.1.explored,
                    rects: r.1.rects.iter().map(|r| (r.x, r.y, r.w, r.h)).collect(),
                }
            });
            Some(House { id, x: def.x, y: def.y, x2: def.x2, y2: def.y2, rooms: rooms.collect() })
        })
    }

    pub fn room(&self, name: &str) -> Option<&Room> {
        self.rooms.iter().find(|r| r.is(name))
    }

    pub fn room_at(&self, (x, y, z): At) -> Option<&Room> {
        let inside = |r: &(i32, i32, i32, i32)| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3;
        self.rooms.iter().find(|r| r.level == z && r.rects.iter().any(inside))
    }

    pub fn has(&self, name: &str) -> bool {
        self.rooms.iter().any(|r| r.name == name)
    }

    pub fn living_room_or_kitchen(&self) -> Option<&Room> {
        self.room("livingroom").or_else(|| self.room("kitchen"))
    }

    pub fn middle(&self) -> (i32, i32) {
        ((self.x + self.x2) / 2, (self.y + self.y2) / 2)
    }

    /// The loaded squares of the building and of the strip around it, on
    /// every floor.
    pub fn squares(&self) -> Vec<At> {
        look_at_world(|w| {
            let Some(cell) = w.cell.as_ref() else { return Vec::new() };
            let mut all = Vec::new();
            for x in self.x - 1..=self.x2 {
                for y in self.y - 1..=self.y2 {
                    let Some(chunk) = cell.chunks.get(&(x.div_euclid(8), y.div_euclid(8))) else { continue };
                    all.extend(
                        (chunk.min_level..=chunk.max_level)
                            .filter(|&z| cell.get_grid_square(x, y, z).is_some())
                            .map(|z| (x, y, z)),
                    );
                }
            }
            all
        })
    }

    /// What the map knows of the building.
    pub fn def<R>(&self, f: impl FnOnce(&mut pz_world::defs::BuildingDef) -> R) -> Option<R> {
        crate::keys::change_building(self.id, f)
    }

    pub fn no_alarm(&self) {
        self.def(|d| d.alarmed = false);
    }

    /// Somebody has gone through all of it: no more dead come in.
    pub fn all_seen(&self) {
        crate::bind_world::with_world(|w| {
            let Some(meta) = w.meta_grid.as_mut() else { return };
            for room in &self.rooms {
                meta.room_defs[room.id].explored = true;
            }
        });
    }

    pub fn all_explored(&self) -> bool {
        look_at_world(|w| {
            let meta = w.meta_grid.as_ref();
            meta.is_some_and(|m| self.rooms.iter().all(|r| m.room_defs[r.id].explored))
        })
    }

    pub fn key(&self) -> i32 {
        self.def(|d| d.key_id).unwrap_or(-1)
    }
}

/// The kinds of object a story tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Door,
    Window,
    Stove,
    Radio,
    Built,
    Other,
}

/// An object of a square.
#[derive(Clone, Debug)]
pub(crate) struct Thing {
    pub at: At,
    pub object: IsoObjectRef,
    pub what: What,
    /// The name of its picture, empty without one.
    pub sprite: String,
    /// The kind of container it is.
    pub holds: Option<String>,
    pub facing: Option<IsoDirections>,
    pub table: bool,
    pub bed: bool,
    /// Which of the pieces of a large piece of furniture it is.
    pub piece: Option<(i32, i32)>,
    /// How high things lie on it, in squares.
    pub top: f32,
    /// An item that lies there.
    pub loose: bool,
    /// One of those that have been built or that work (`getSpecialObjects`).
    pub special: bool,
}

impl Thing {
    pub fn value(&self) -> LuaResult<Value> {
        object_value(&self.object)
    }

    pub fn holds(&self, kind: &str) -> bool {
        self.holds.as_deref() == Some(kind)
    }

    /// What it holds, filled if nobody had looked yet.
    pub fn inside(&self) -> LuaResult<Option<ContainerRef>> {
        crate::bind_world_object::main_container(&self.object)
    }

    /// Everything it holds: a fridge has two.
    pub fn all_inside(&self) -> LuaResult<Vec<ContainerRef>> {
        let first = self.inside()?;
        let o = self.object.borrow();
        let more = o.runtime_containers.iter().flat_map(|c| c.secondary.iter().cloned());
        Ok(first.into_iter().chain(more).collect())
    }

    /// Whether it is a piece of furniture without drawers or with those of a
    /// `kind`.
    pub fn bare_or(&self, kind: &str) -> bool {
        self.holds.as_deref().is_none_or(|h| h == kind)
    }

    /// A property of its picture.
    pub fn prop(&self, name: &str) -> Option<String> {
        crate::bind_climb::with_query_world(|w| Ok(w.env().obj_prop(&self.object.borrow(), name))).unwrap_or(None)
    }
}

/// Everything on a square, the floor first.
pub(crate) fn things(at: At) -> LuaResult<Vec<Thing>> {
    crate::bind_climb::with_query_world(|w| {
        let Some(square) = w.cell.get_grid_square(at.0, at.1, at.2) else { return Ok(Vec::new()) };
        let square = square.borrow();
        let env = w.env();
        let special: Vec<_> = square.get_special_objects().collect();
        let one = |object: pz_world::IsoObjectRef| {
            let o = object.borrow();
            let what = match &o.kind {
                ObjectKind::Door(_) => What::Door,
                ObjectKind::Window(_) => What::Window,
                ObjectKind::Stove(_) => What::Stove,
                ObjectKind::Radio(_) | ObjectKind::Television(_) => What::Radio,
                ObjectKind::Thumpable(_) => What::Built,
                _ => What::Other,
            };
            let sprite = env.sprite_name(&o).unwrap_or_default();
            let holds = container_kind(&o);
            let mut thing = Thing {
                at,
                what,
                holds,
                facing: None,
                table: false,
                bed: false,
                piece: None,
                top: 0.0,
                loose: matches!(o.kind, ObjectKind::WorldInventory(_)),
                special: special.iter().any(|s| std::rc::Rc::ptr_eq(s, &object)),
                object: object.clone(),
                sprite,
            };
            if !thing.sprite.is_empty() && !env.obj_has_flag(&o, "solidfloor") {
                thing.facing = env.obj_prop(&o, "Facing").and_then(|f| IsoDirections::from_name(&f));
                thing.table = env.obj_has_prop(&o, "IsTable");
                thing.bed = env.obj_has_prop(&o, "BedType");
                thing.piece = piece(w.sprites, &o);
                thing.top = crate::bind_world_object::everyday::top(w, &o) / 96.0;
            }
            thing
        };
        Ok(square.objects.iter().map(|slot| one(slot.ref_handle())).collect())
    })
}

/// Where in its grid the picture of the object is.
fn piece(sprites: &pz_world::sprite::IsoSpriteManager, o: &pz_world::IsoObject) -> Option<(i32, i32)> {
    let picture = o.sprite.tile_projection()?;
    let grid = &sprites.grids[sprites.sprites[picture].sprite_grid?];
    let i = grid.sprites.iter().position(|s| *s == Some(picture))? as i32;
    let i = i % (grid.width * grid.height);
    Some((i % grid.width, i / grid.width))
}

fn container_kind(o: &pz_world::IsoObject) -> Option<String> {
    if let Some(live) = &o.runtime_containers {
        return live.main.as_ref().map(|c| c.borrow().kind.clone());
    }
    o.container.as_ref().and_then(|c| c.kind.clone())
}

/// A body to be found.
#[derive(Default)]
pub(crate) struct Body<'a> {
    pub dir: Option<IsoDirections>,
    pub blood: i32,
    /// How many of a hundred only look dead.
    pub crawler: i32,
    pub outfit: Option<&'a str>,
    pub female: Option<i32>,
}

/// Where a story is told, and what has been put there.
pub(crate) struct Stage<'t> {
    pub t: &'t mut Thread,
    /// Somebody already has the key of the car.
    pub key_given: bool,
    /// Whether what stories leave can be taken out of the game.
    picky: bool,
}

impl<'t> Stage<'t> {
    pub fn new(t: &'t mut Thread) -> Self {
        Stage { t, key_given: false, picky: crate::bind_sandbox::current_bool("RemoveStoryLoot").unwrap_or(false) }
    }

    pub fn call(&mut self, on: &Value, name: &str, args: &[Value]) -> LuaResult<Value> {
        call_or(self.t, on, name, args, Value::Nil)
    }

    /// A method of the square there; nothing where the map is not loaded.
    pub fn square(&mut self, at: At, name: &str, args: &[Value]) -> LuaResult<Value> {
        call_or(self.t, &square_value(at.0, at.1, at.2), name, args, Value::Nil)
    }

    pub fn square_is(&mut self, at: At, name: &str) -> LuaResult<bool> {
        Ok(self.square(at, name, &[])?.truthy())
    }

    /// The thing itself, asked by one of its methods.
    pub fn of(&mut self, thing: &Thing, name: &str, args: &[Value]) -> LuaResult<Value> {
        let value = thing.value()?;
        call_or(self.t, &value, name, args, Value::Nil)
    }

    // ---- squares ----

    /// One of the squares of the room for which `good`.
    pub fn square_in(&mut self, room: &Room, mut good: impl FnMut(&mut Self, At) -> LuaResult<bool>) -> LuaResult<Option<At>> {
        let mut all: Vec<At> = room.squares().filter(|&at| there(at)).collect();
        // Any of the good ones is as likely as another: the first good one
        // of a shuffled list.
        while !all.is_empty() {
            let at = all.swap_remove(roll(all.len() as i32) as usize);
            if good(self, at)? {
                return Ok(Some(at));
            }
        }
        Ok(None)
    }

    pub fn free_in(&mut self, room: &Room) -> LuaResult<Option<At>> {
        self.square_in(room, |s, at| free(s.t, at, false))
    }

    /// Free, and with nobody on it.
    pub fn empty_in(&mut self, room: &Room) -> LuaResult<Option<At>> {
        self.square_in(room, |s, at| free(s.t, at, true))
    }

    /// With nothing at all on it.
    pub fn is_bare(&mut self, at: At) -> LuaResult<bool> {
        Ok(there(at) && objects_on(at) < 2 && free(self.t, at, false)? && !is(self.t, at, "HasStairs")?)
    }

    pub fn bare_in(&mut self, room: &Room) -> LuaResult<Option<At>> {
        self.square_in(room, Self::is_bare)
    }

    /// Where somebody can stand.
    pub fn standing_in(&mut self, room: &Room) -> LuaResult<Option<At>> {
        self.square_in(room, |s, at| can_stand(s.t, at))
    }

    pub fn free_in_house(&mut self, house: &House) -> LuaResult<Option<At>> {
        crate::keys::free_square_in(self.t, house.id)
    }

    /// Somebody of the game starts there, or there is something hidden in it.
    pub fn is_somebodys(&self, house: &House) -> bool {
        self.is_a_start(house) || self.is_a_stash(house)
    }

    pub fn is_a_start(&self, house: &House) -> bool {
        house.def(|d| d.id).is_some_and(crate::bind_spawn_points::is_spawn_building_id)
    }

    pub fn is_a_stash(&self, house: &House) -> bool {
        crate::bind_stash::is_stash_building(house.x, house.y, house.x2, house.y2)
    }

    /// One of the players is inside.
    pub fn is_taken(&self, house: &House) -> bool {
        (0..crate::bind_players::num_players()).any(|n| {
            let player = crate::bind_players::player(n as usize);
            player.is_some_and(|p| {
                let v = &p.borrow().vars;
                house_at((v.x.floor() as i32, v.y.floor() as i32, v.z.floor() as i32)) == Some(house.id)
            })
        })
    }

    fn clear(&mut self, at: At) -> LuaResult<bool> {
        if !there(at) || !can_stand(self.t, at)? || is(self.t, at, "HasTree")? {
            return Ok(false);
        }
        crate::bind_climb::with_query_world(|w| {
            let square = w.cell.get_grid_square(at.0, at.1, at.2);
            Ok(square.is_some_and(|s| ["bed", "waterPiped"].iter().all(|flag| !w.env().sq_has(&s.borrow(), flag))))
        })
    }

    /// Clear there and on the squares beside it these ways, in the same room.
    pub fn clear_to(&mut self, at: At, ways: &[IsoDirections]) -> LuaResult<bool> {
        if !self.clear(at)? {
            return Ok(false);
        }
        let room = self.square(at, "getRoomID", &[])?;
        for &way in ways {
            let to = beside(at, way);
            if !self.clear(to)?
                || self.square(at, "isSomethingTo", &[square_value(to.0, to.1, to.2)])?.truthy()
                || !self.square(to, "getRoomID", &[])?.raw_equals(&room)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The square and those to the north and the west of it are clear.
    pub fn wide(&mut self, at: At) -> LuaResult<bool> {
        self.clear_to(at, &[N, W, NW])
    }

    /// Two squares in a row are clear, one way or the other.
    pub fn lying(&mut self, at: At) -> LuaResult<bool> {
        Ok(self.clear_to(at, &[W])? || self.clear_to(at, &[N])?)
    }

    /// Where a body can lie: with room around it if there is some.
    pub fn lying_in(&mut self, room: &Room) -> LuaResult<Option<At>> {
        let wide = self.square_in(room, Self::wide)?;
        let narrow = self.square_in(room, |s, at| s.lying(at))?;
        Ok(if wide.is_none() || narrow.is_some() && one_in(4) { narrow } else { wide })
    }

    /// Somebody can stand next to it.
    pub fn reachable(&mut self, at: At) -> LuaResult<bool> {
        for way in IsoDirections::ALL {
            let to = beside(at, way);
            if there(to) && self.square_is(to, "canStand")? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // ---- rooms ----

    /// A room for children by its name or its furniture.
    pub fn for_kids(&self, house: &House, room: &Room) -> bool {
        if room.name == "kidsbedroom" {
            return true;
        }
        house.rooms.len() <= MANY_ROOMS && room.squares().any(|at| sprites_on(at).iter().any(|s| is_for_kids(s)))
    }

    /// Any room of at least `area` squares, if one turns up.
    pub fn any_room<'h>(&self, house: &'h House, area: i32, no_kids: bool) -> Option<&'h Room> {
        let mut room = None;
        for _ in 0..22 {
            let r = &house.rooms[roll(i32::try_from(house.rooms.len()).ok().filter(|n| *n > 0)?) as usize];
            room = Some(r);
            if r.area >= area && !(no_kids && self.for_kids(house, r)) {
                break;
            }
        }
        room
    }

    pub fn room_no_kids<'h>(&self, house: &'h House, name: &str) -> Option<&'h Room> {
        house.rooms.iter().find(|r| r.is(name) && !self.for_kids(house, r))
    }

    /// One of the containers of the building of these kinds.
    pub fn container_in(&mut self, house: &House, kinds: &[&str]) -> LuaResult<Option<(At, ContainerRef)>> {
        let mut all = Vec::new();
        for at in house.rooms.iter().flat_map(Room::squares).filter(|&at| there(at)) {
            all.extend(containers_on(at).into_iter().filter(|(_, c)| kinds.contains(&c.borrow().kind.as_str())));
        }
        Ok((!all.is_empty()).then(|| all.swap_remove(roll(all.len() as i32) as usize)))
    }

    // ---- things ----

    /// Whether the sandbox leaves things of this kind in the stories.
    fn left_in(&self, kind: &str) -> bool {
        !self.picky || {
            use crate::item_picker::{loot_modifier, loot_settings};
            loot_modifier(&crate::bind_registry::shared_script_manager(), &loot_settings(), kind) != 0.0
        }
    }

    pub fn make(&mut self, kind: &str) -> LuaResult<Option<ItemRef>> {
        let Some(item) = try_create_item(kind, 1.0)? else { return Ok(None) };
        initialise_item(self.t, &item);
        Ok(Some(item))
    }

    /// An item on a square, at a place within it (`ItemSpawner.spawnItem`).
    pub fn lay(&mut self, item: &ItemRef, at: At, (x, y, z): (f32, f32, f32), filled: bool) -> LuaResult<()> {
        if !there(at) {
            return Ok(());
        }
        crate::world_actions::place(at, item, x, y, z)?;
        let floor = crate::bind_world_object::get_world_item(item)?;
        self.call(&floor, "setIgnoreRemoveSandbox", &[Value::Bool(true)])?;
        if filled {
            crate::bind_item_picker::after::usual_contents(self.t, &crate::item_picker::shared(), item)?;
        }
        as_loot::auto_age(self.t, item)
    }

    /// Something on the floor of a square (`addItemOnGround`).
    pub fn drop(&mut self, at: At, kind: &str) -> LuaResult<Option<ItemRef>> {
        if !there(at) || !self.left_in(kind) {
            return Ok(None);
        }
        let Some(item) = self.make(kind)? else { return Ok(None) };
        self.lay(&item, at, (float(0.2, 0.8), float(0.2, 0.8), 0.0), true)?;
        Ok(Some(item))
    }

    pub fn drop_item(&mut self, at: At, item: &ItemRef, filled: bool) -> LuaResult<()> {
        let kind = item.borrow().get_full_type().to_string();
        if !self.left_in(&kind) {
            return Ok(());
        }
        self.lay(item, at, (float(0.2, 0.8), float(0.2, 0.8), 0.0), filled)
    }

    /// Something of a list of clutter on the floor.
    pub fn litter(&mut self, at: At, list: &str) -> LuaResult<Option<ItemRef>> {
        match some(list) {
            Some(kind) => self.drop(at, &kind),
            None => Ok(None),
        }
    }

    /// `n` things of these kinds here and there.
    pub fn scatter(&mut self, room: &Room, kinds: &[&str], n: i32) -> LuaResult<()> {
        for _ in 0..n {
            if let Some(at) = self.standing_in(room)? {
                self.drop(at, pick(kinds))?;
            }
        }
        Ok(())
    }

    /// `n` things of a list of clutter here and there.
    pub fn strew(&mut self, room: &Room, list: &str, n: i32) -> LuaResult<()> {
        let all = clutter(list);
        for _ in 0..if all.is_empty() { 0 } else { n } {
            if let Some(at) = self.standing_in(room)? {
                self.drop(at, &all[roll(all.len() as i32) as usize])?;
            }
        }
        Ok(())
    }

    /// Something on a piece of furniture just as it comes.
    pub fn put(&mut self, kind: &str, at: At, (x, y, z): (f32, f32, f32)) -> LuaResult<Option<ItemRef>> {
        if !self.left_in(kind) {
            return Ok(None);
        }
        let Some(item) = self.make(kind)? else { return Ok(None) };
        self.lay(&item, at, (x, y, z), true)?;
        Ok(Some(item))
    }

    /// Something that has been used, turned some degrees (`addWorldItem`).
    pub fn set(&mut self, kind: &str, at: At, (x, y, z): (f32, f32, f32), degrees: i32) -> LuaResult<Option<ItemRef>> {
        if !there(at) || !self.left_in(kind) {
            return Ok(None);
        }
        let Some(item) = self.make(kind)? else { return Ok(None) };
        item.borrow_mut().world_z_rotation = degrees as f32;
        self.lived_in(&item)?;
        self.lay(&item, at, (x, y, z), true)?;
        Ok(Some(item))
    }

    /// As things are where somebody lives: cooked, opened, not new.
    fn lived_in(&mut self, item: &ItemRef) -> LuaResult<()> {
        as_loot::auto_age(self.t, item)?;
        if as_loot::is_food(item) && as_loot::has_tag(item, tag::SPAWN_COOKED) {
            as_loot::served(self.t, item);
        }
        if as_loot::is_weapon(item) && percent(90) {
            as_loot::firearm(self.t, item)?;
        }
        let shows = as_loot::has_tag(item, tag::SHOW_CONDITION)
            || as_loot::is_weapon(item)
            || crate::item_tooltip::components::has_sharpness(&item.borrow());
        if shows {
            crate::item_tooltip::chr::call_or(self.t, &item_value(item), "randomizeGeneralCondition", &[], Value::Nil)?;
        }
        as_loot::unseal(self.t, item)?;
        if let Some(inside) = inventory_of(&item.borrow()) {
            inside.borrow_mut().explored = true;
        }
        Ok(())
    }

    /// Something on top of a piece of furniture, where a hand would leave it
    /// (`spawnItemToObjectSurface`).
    pub fn on(&mut self, kind: &str, thing: &Thing) -> LuaResult<Option<ItemRef>> {
        if !self.left_in(kind) || !self.reachable(thing.at)? {
            return Ok(None);
        }
        let Some(item) = self.make(kind)? else { return Ok(None) };
        as_loot::turned(&item);
        self.lived_in(&item)?;
        let (x, y) = hand_place(thing.facing);
        self.lay(&item, thing.at, (x, y, thing.top), true)?;
        Ok(Some(item))
    }

    /// One thing of a list of clutter on top of it.
    pub fn some_on(&mut self, list: &str, thing: &Thing) -> LuaResult<()> {
        if let Some(kind) = some(list) {
            self.on(&kind, thing)?;
        }
        Ok(())
    }

    /// `n` things of a list spread over the top of it.
    pub fn spread(&mut self, list: &str, thing: &Thing, n: i32) -> LuaResult<()> {
        for _ in 0..n {
            if let Some(kind) = some(list) {
                self.put(&kind, thing.at, (float(0.4, 0.8), float(0.4, 0.8), thing.top))?;
            }
        }
        Ok(())
    }

    /// A gun loaded with a few rounds less than it takes.
    pub fn loaded(&mut self, kind: &str) -> LuaResult<Option<ItemRef>> {
        let Some(gun) = self.make(kind)? else { return Ok(None) };
        as_loot::load(&gun);
        Ok(Some(gun))
    }

    /// Fills a flask, a cup or a bottle with one liquid.
    pub fn fill(&mut self, item: &ItemRef, liquid: &str) -> LuaResult<()> {
        let held = self.call(&item_value(item), "getFluidContainer", &[])?;
        let room = self.call(&held, "getCapacity", &[])?;
        self.call(&held, "Empty", &[])?;
        self.call(&held, "addFluid", &[Value::str(liquid), room]).map(|_| ())
    }

    /// Its picture shows what there is in it now.
    pub fn shows_contents(&mut self, thing: &Thing) -> LuaResult<()> {
        let value = thing.value()?;
        self.statics("ItemPickerJava", "updateOverlaySprite", &[value]).map(|_| ())
    }

    /// `chance` of a hundred of the containers of a building get what there
    /// is in another kind of place (`spawnItemsInContainers`).
    pub fn refill(&mut self, house: &House, place: &str, chance: i32) -> LuaResult<()> {
        for at in house.squares() {
            if house.room_at(at).is_none() {
                continue;
            }
            for thing in things(at)? {
                if roll(100) > chance {
                    continue;
                }
                let Some(inside) = thing.inside()? else { continue };
                if crate::bind_item_picker::refill(self.t, &inside, place)? {
                    self.shows_contents(&thing)?;
                }
            }
        }
        Ok(())
    }

    pub fn into(&mut self, c: &ContainerRef, item: &ItemRef) -> LuaResult<()> {
        crate::bind_item_container::add_item(self.t, c, Some(item.clone())).map(|_| ())
    }

    // ---- the living and the dead ----

    /// `n` of them on a square.
    pub fn zombies_at(&mut self, at: At, n: i32, outfit: Option<&str>, female: Option<i32>) -> LuaResult<Vec<LuaGameCharacterRef>> {
        let mut all = Vec::new();
        if nobody() || !there(at) || self.square_is(at, "isWaterSquare")? {
            return Ok(all);
        }
        for _ in 0..n {
            all.extend(self.zombie(at, outfit, female)?);
        }
        Ok(all)
    }

    fn zombie(&mut self, at: At, outfit: Option<&str>, female: Option<i32>) -> LuaResult<Option<LuaGameCharacterRef>> {
        let (x, y, z) = (at.0 as f32 + 0.5, at.1 as f32 + 0.5, at.2 as f32);
        let female = female.map(percent);
        let made = lua_zombies::make(self.t, Order { x, y, z, dir: Some(any_way()), female, outfit, ..Default::default() })?;
        if let Some(z) = made.as_ref().filter(|_| outfit.is_none()) {
            lua_zombies::dress(self.t, z, Dress::Random);
            z.borrow_mut().zombie.dress_in_random_outfit = false;
        }
        Ok(made)
    }

    /// Some of them in a room, or each in any (`addZombies`): as many as fit
    /// when `n` is 0.
    pub fn zombies_in(
        &mut self,
        house: &House,
        n: i32,
        outfit: Option<&str>,
        female: Option<i32>,
        room: Option<&Room>,
    ) -> LuaResult<Vec<LuaGameCharacterRef>> {
        let mut all = Vec::new();
        if nobody() {
            return Ok(all);
        }
        let Some(mut on) = room.or_else(|| self.any_room(house, 6, false)) else { return Ok(all) };
        let n = if n > 0 { n } else { between(2, crowd(on.area, population())) };
        for _ in 0..n {
            let Some(at) = self.standing_in(on)? else { break };
            all.extend(self.zombie(at, outfit, female)?);
            if room.is_none() {
                on = self.any_room(house, 6, false).unwrap_or(on);
            }
        }
        Ok(all)
    }

    /// Hangs something on somebody; `also` is in their pockets.
    pub fn wears(&mut self, who: &LuaGameCharacterRef, place: &str, kind: &str, also: Option<&str>) -> LuaResult<()> {
        let Some(item) = self.make(kind)? else { return Ok(()) };
        let max = item.borrow().condition_max;
        crate::bind_items::outcomes::set_condition(self.t, &item, between(2.max(max - 5), max.max(3)).min(max))?;
        if as_loot::is_weapon(&item) {
            as_loot::bullets(&item);
        }
        let value = character_value(who);
        self.call(&value, "setAttachedItem", &[Value::str(place), item_value(&item)])?;
        if let Some(also) = also {
            if let Some(also) = self.make(also)? {
                carries(who, &also);
            }
        }
        Ok(())
    }

    /// Somebody dead on a square (`createRandomDeadBody`).
    pub fn body(&mut self, at: At, body: &Body<'_>) -> LuaResult<Option<DeadBodyRef>> {
        if !there(at) {
            return Ok(None);
        }
        let within = |c: i32| c as f32 + float(0.05, 0.95);
        let spot = (within(at.0), within(at.1), body.dir.map_or_else(|| angle(any_way()), angle));
        self.body_at(at, spot, body.dir.is_none(), body)
    }

    /// Somebody dead at a place, lying one way, or as the walls allow
    /// (`fitted`).
    pub fn body_at(&mut self, at: At, (x, y, way): (f32, f32, f32), fitted: bool, body: &Body<'_>) -> LuaResult<Option<DeadBodyRef>> {
        if nobody() || !there(at) {
            return Ok(None);
        }
        let z = at.2 as f32;
        let female = body.female.map(percent);
        let who = lua_zombies::body(&Order { x, y, z, female, outfit: body.outfit, dir: Some(any_way()), ..Default::default() })?;
        lua_zombies::dress(self.t, &who, body.outfit.map_or(Dress::Random, Dress::Persistent));
        let value = character_value(&who);
        if percent(body.crawler) {
            self.call(&value, "setFakeDead", &[Value::Bool(true)])?;
            self.call(&value, "setCrawler", &[Value::Bool(true)])?;
            self.call(&value, "setCanWalk", &[Value::Bool(false)])?;
            self.call(&value, "setCrawlerType", &[Value::from(1)])?;
        } else {
            who.borrow_mut().health = 0.0;
        }
        rots(&who, rot_stage(roll(100) as f32, days()));
        for _ in 0..body.blood {
            self.call(&value, "addBlood", &[Value::Nil, Value::Bool(false), Value::Bool(true), Value::Bool(true)])?;
        }
        self.call(&value, "DoCorpseInventory", &[])?;
        who.borrow_mut().set_forward_direction(way.cos(), way.sin());
        if fitted {
            self.fit(&who, at)?;
        }
        let made = lua_zombies::dead_body(self.t, &who, true, true)?;
        if let Some(b) = made.as_ref().filter(|b| !b.borrow().fake_dead && one_in(20)) {
            let mut b = b.borrow_mut();
            b.fake_dead = true;
            b.crawling = one_in(5);
        }
        Ok(made)
    }

    /// Lays a body so that it is not inside a wall (`alignCorpseToSquare`).
    fn fit(&mut self, who: &LuaGameCharacterRef, at: At) -> LuaResult<()> {
        let mut tall = self.clear_to(at, &[N])?;
        let mut wide = self.clear_to(at, &[W])?;
        if tall && wide {
            tall = one_in(2);
            wide = !tall;
        }
        // Where its middle goes, and along which way it lies.
        let (dx, dy, ways) = if self.clear_to(at, &[N, W, NW])? {
            (0.0, 0.0, None)
        } else if tall {
            (0.5, 0.0, Some([N, S]))
        } else if wide {
            (0.0, 0.5, Some([W, E]))
        } else if self.clear_to(beside(at, S), &[N])? {
            (0.5, 0.99, Some([N, S]))
        } else if self.clear_to(beside(at, E), &[W])? {
            (0.99, 0.5, Some([W, E]))
        } else {
            return Ok(());
        };
        let mut who = who.borrow_mut();
        who.pop_set_position(at.0 as f32 + dx, at.1 as f32 + dy);
        who.set_forward_iso_direction(ways.map_or_else(any_way, |w| pick(&w)));
        Ok(())
    }

    /// Somebody dead in a room (`createRandomDeadBody(room, blood)`).
    pub fn body_in(&mut self, room: &Room, blood: i32) -> LuaResult<Option<DeadBodyRef>> {
        match self.lying_in(room)? {
            Some(at) => self.body(at, &Body { blood, ..Default::default() }),
            None => Ok(None),
        }
    }

    /// Somebody that was alive when it all began, in a pool of blood
    /// (`createRandomZombieForCorpse`, `createBodyFromZombie`): their things
    /// can be changed first.
    pub fn somebody(&mut self, room: &Room, outfit: Option<&str>) -> LuaResult<Option<LuaGameCharacterRef>> {
        if nobody() {
            return Ok(None);
        }
        let Some(at) = self.lying_in(room)? else { return Ok(None) };
        let (x, y, z) = (at.0 as f32 + 0.5, at.1 as f32 + 0.5, at.2 as f32);
        let who = lua_zombies::body(&Order { x, y, z, outfit, dir: Some(any_way()), ..Default::default() })?;
        lua_zombies::dress(self.t, &who, outfit.map_or(Dress::Random, Dress::Persistent));
        rots(&who, -1);
        self.fit(&who, at)?;
        Ok(Some(who))
    }

    pub fn falls(&mut self, who: &LuaGameCharacterRef) -> LuaResult<Option<DeadBodyRef>> {
        let (x, y, z) = {
            let mut w = who.borrow_mut();
            w.health = 0.0;
            (w.vars.x, w.vars.y, w.vars.z)
        };
        let around = |c: f32| c + float(-0.3, 0.3);
        let drops: Vec<_> = (0..6 * between(1, 4)).map(|_| (around(x), around(y), z, roll(20))).collect();
        crate::new_chunk::splat(&drops)?;
        let value = character_value(who);
        self.call(&value, "DoCorpseInventory", &[])?;
        lua_zombies::dead_body(self.t, who, true, true)
    }

    /// Somebody who was in a car that rolled over: dead, or that is what it
    /// looks like. `burnt`, only the bones.
    pub fn thrown_out(&mut self, who: &LuaGameCharacterRef, burnt: bool) -> LuaResult<()> {
        let at = {
            let w = who.borrow();
            (w.vars.x.floor() as i32, w.vars.y.floor() as i32, w.vars.z.floor() as i32)
        };
        self.blood(at, between(10, 20))?;
        let value = character_value(who);
        if burnt {
            self.call(&value, "setSkeleton", &[Value::Bool(true)])?;
            let skin = self.call(&value, "getHumanVisual", &[])?;
            self.call(&skin, "setSkinTextureIndex", &[Value::from(0)])?;
        } else {
            self.call(&value, "DoCorpseInventory", &[])?;
            if one_in(10) {
                self.call(&value, "setFakeDead", &[Value::Bool(true)])?;
                self.call(&value, "setCrawler", &[Value::Bool(true)])?;
                self.call(&value, "setCanWalk", &[Value::Bool(false)])?;
                self.call(&value, "setCrawlerType", &[Value::from(1)])?;
            }
        }
        lua_zombies::dead_body(self.t, who, false, true).map(|_| ())
    }

    /// A body of long ago, or its bones.
    pub fn remains(&mut self, at: At, bones: bool) -> LuaResult<Option<DeadBodyRef>> {
        if nobody() || !there(at) {
            return Ok(None);
        }
        let (x, y, z) = (at.0 as f32 + 0.5, at.1 as f32 + 0.5, at.2 as f32);
        let who = lua_zombies::body(&Order { x, y, z, dir: Some(any_way()), ..Default::default() })?;
        let value = character_value(&who);
        self.fit(&who, at)?;
        who.borrow_mut().health = 0.0;
        if bones {
            self.call(&value, "setSkeleton", &[Value::Bool(true)])?;
            let skin = self.call(&value, "getHumanVisual", &[])?;
            self.call(&skin, "setSkinTextureIndex", &[Value::from(between(1, 3))])?;
        }
        lua_zombies::dead_body(self.t, &who, true, true)
    }

    pub fn remains_in(&mut self, room: &Room, bones: bool) -> LuaResult<Option<DeadBodyRef>> {
        match self.square_in(room, |s, at| s.lying(at))? {
            Some(at) => self.remains(at, bones),
            None => Ok(None),
        }
    }

    // ---- blood ----

    /// `n` splats on a square.
    pub fn blood(&mut self, at: At, n: i32) -> LuaResult<()> {
        let around = |c: i32| c as f32 + float(-0.5, 0.5);
        let drops: Vec<_> = (0..n).map(|_| (around(at.0), around(at.1), at.2 as f32, roll(8))).collect();
        crate::new_chunk::splat(&drops)
    }

    /// Bits of somebody thrown along a line, most of them ahead.
    pub fn trail(&mut self, (x, y, z): (f32, f32, f32), way: f32, n: i32) {
        for _ in 0..n {
            let speed = float(-0.5, 2.0);
            super::bit_flies(Bit { at: [x, y, z + 0.2], speed: (way.cos() * speed, way.sin() * speed), unseen: roll(3) != 0 });
        }
    }
}

/// Buildings with more rooms than this have no story of their own.
pub(crate) const MANY_ROOMS: usize = 500;

fn is_for_kids(sprite: &str) -> bool {
    let Some((sheet, n)) = sprite.rsplit_once('_') else { return false };
    let Ok(n) = n.parse::<i32>() else { return false };
    match sheet {
        "furniture_bedding_01" => n == 36 || n == 38,
        "furniture_seating_indoor_02" => (12..=15).contains(&n),
        "walls_decoration_01" => (50..=51).contains(&n),
        "location_community_school_01" => (62..=63).contains(&n),
        "floors_rugs_01" => (63..=71).contains(&n),
        _ => false,
    }
}

/// Nobody comes back from the dead in this game.
pub(crate) fn nobody() -> bool {
    population() == 6 || crate::bind_core::shared_core().borrow().tutorial
}

/// `Zombies` of the sandbox: 1 is the most.
pub(crate) fn population() -> i32 {
    crate::bind_sandbox::current_int("Zombies").unwrap_or(4)
}

/// One more than the most zombies that are put in a room.
fn crowd(area: i32, population: i32) -> i32 {
    let more = match population {
        1 => 4,
        2 => 3,
        3 => 2,
        5 => -4,
        _ => 0,
    };
    let most = (area / 2 + more).min(8);
    if most < 2 { 3 } else { most }
}

/// Days since it all began.
pub(crate) fn days() -> f32 {
    crate::bind_climate::world_age_days_since_begin() as f32
}

/// How far gone a body is, of 1 to 3 (`pickRandomZombieRotStage`).
fn rot_stage(roll: f32, days: f32) -> i8 {
    let days = days.max(0.0).floor();
    let t = ((days - 20.0) / 70.0).clamp(0.0, 1.0);
    let (first, second) = if days >= 180.0 { (0.0, 10.0) } else { (20.0, 30.0) };
    let (first, second) = (100.0 + (first - 100.0) * t, 10.0 + (second - 10.0) * t);
    if roll < first {
        1
    } else if roll < first + second {
        2
    } else {
        3
    }
}

fn rots(who: &LuaGameCharacterRef, stage: i8) {
    if let Some(look) = &mut who.borrow_mut().human_visual {
        look.zombie_rot_stage = stage;
    }
}

/// In their pockets when they are found dead.
pub(crate) fn carries(who: &LuaGameCharacterRef, item: &ItemRef) {
    who.borrow_mut().zombie.items_to_spawn_at_death.push(item.clone());
}

/// Where a hand leaves something on furniture that faces a way: towards the
/// back.
fn hand_place(facing: Option<IsoDirections>) -> (f32, f32) {
    match facing {
        Some(E) => (float(0.4, 0.42), float(0.2, 0.34)),
        Some(W) => (float(0.6, 0.64), float(0.2, 0.34)),
        Some(N) => (float(0.44, 0.64), 0.67),
        Some(S) => (float(0.44, 0.64), 0.42),
        _ => (float(0.4, 0.8), float(0.4, 0.8)),
    }
}

/// How many objects a square has, its floor among them.
pub(crate) fn objects_on(at: At) -> usize {
    look_at_world(|w| {
        let square = w.cell.as_ref()?.get_grid_square(at.0, at.1, at.2)?;
        let n = square.borrow().objects.len();
        Some(n)
    })
    .unwrap_or(0)
}

pub(crate) fn sprites_on(at: At) -> Vec<String> {
    crate::bind_climb::with_query_world(|w| {
        let Some(square) = w.cell.get_grid_square(at.0, at.1, at.2) else { return Ok(Vec::new()) };
        let square = square.borrow();
        Ok(square.objects.iter().filter_map(|o| w.env().sprite_name(&o.borrow())).collect())
    })
    .unwrap_or_default()
}

/// The containers of the furniture of a square.
pub(crate) fn containers_on(at: At) -> Vec<(At, ContainerRef)> {
    look_at_world(|w| {
        let Some(square) = w.cell.as_ref().and_then(|c| c.get_grid_square(at.0, at.1, at.2)) else { return Vec::new() };
        let square = square.borrow();
        let mut all = Vec::new();
        for o in square.objects.iter() {
            let o = o.borrow();
            if let Some(live) = &o.runtime_containers {
                all.extend(live.iter().map(|c| (at, c.clone())));
            }
        }
        all
    })
}

/// The number of the building of a square.
pub(crate) fn house_at(at: At) -> Option<usize> {
    crate::bind_world::building_at(at.0, at.1, at.2)
}

/// The dead one as a Lua value.
pub(crate) fn dead_value(body: &DeadBodyRef) -> Value {
    crate::bind_dead_body::dead_body_value(body)
}

/// What a dead one has on them.
pub(crate) fn pockets(body: &DeadBodyRef) -> Option<ContainerRef> {
    body.borrow_mut().runtime_container()
}

