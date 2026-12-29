//! The things of a shared world. Whoever opens a door, empties a drawer or
//! puts up a wall does so in their own copy; each copy looks over the
//! squares that others have too ([`Watch`]) and tells of those that have
//! changed ([`SquareNow`]), and the others make theirs the same.
//!
//! What can be taken goes by its number: a square tells what is no longer
//! there and what is new since both copies agreed, so that two who take
//! things from the same drawer at once do not undo each other.

use pz_inventory::io::{Reader, Writer};
use pz_inventory::shared::{self, ContainerRef, ItemRef, SharedContainer};
use pz_kahlua::{LuaError, LuaResult, Thread, Value};
use pz_lua_api::bind_map_objects::{apply_tile, PlacedTile};
use pz_lua_api::{bind_item_container, bind_players, carrying, LuaManager};
use pz_world::chunk::{IsoCell, IsoGridSquare, CHUNK_WIDTH};
use pz_world::objects::ObjectKind;
use pz_world::save::chunk_file::{load_square, save_square_ref};
use pz_world::save::{SaveCtx, WORLD_VERSION};
use pz_world::sprite::IsoSpriteManager;
use pz_world::{IsoObjectRef, ObjectSlot};
use rustc_hash::{FxHashMap, FxHashSet};

use super::marks::{self, Ids};
use super::wire::{wire_struct, Bytes};
use crate::iso_world::IsoWorld;

type At = (i32, i32, i32);
type Chunk = (i32, i32);

wire_struct! {
    /// A square as it is now in the copy that tells of it.
    #[derive(Clone, Debug, PartialEq)]
    pub struct SquareNow {
        pub at: (i32, i32, i32),
        /// What is no longer there, and what is new.
        pub gone: Vec<i64>,
        pub fresh: Vec<i64>,
        /// `IsoGridSquare.save`.
        pub data: Bytes,
    }
}

impl SquareNow {
    pub(super) fn chunk(&self) -> (i32, i32) {
        chunk_of(self.at)
    }
}

fn chunk_of(at: At) -> Chunk {
    (at.0.div_euclid(CHUNK_WIDTH), at.1.div_euclid(CHUNK_WIDTH))
}

fn place_in(at: At) -> usize {
    (at.1.rem_euclid(CHUNK_WIDTH) * CHUNK_WIDTH + at.0.rem_euclid(CHUNK_WIDTH)) as usize
}

/// A chunk as all copies had it when they last agreed.
#[derive(Default)]
struct Agreed {
    levels: FxHashMap<i32, Box<[u64; 64]>>,
    ids: FxHashMap<(i32, usize), Ids>,
}

impl Agreed {
    fn mark(&self, z: i32, place: usize) -> Option<u64> {
        self.levels.get(&z).map(|l| l[place]).filter(|m| *m != 0)
    }

    fn set(&mut self, z: i32, place: usize, (mark, ids): (u64, Ids)) {
        // Nought is for a square that was not there.
        self.levels.entry(z).or_insert_with(|| Box::new([0; 64]))[place] = mark.max(1);
        if ids.is_empty() {
            self.ids.remove(&(z, place));
        } else {
            self.ids.insert((z, place), ids);
        }
    }

    fn ids(&self, z: i32, place: usize) -> &[i64] {
        self.ids.get(&(z, place)).map_or(&[], Vec::as_slice)
    }
}

/// The squares others have too.
#[derive(Default)]
pub(crate) struct Watch {
    chunks: FxHashMap<Chunk, Agreed>,
    turn: usize,
    /// Of chunks that are not here yet.
    later: FxHashMap<Chunk, Vec<SquareNow>>,
}

/// Squares around somebody looked over every [`NEAR_IN`] frames, and further
/// around every [`AROUND_IN`]; and squares of all the rest in a frame.
const NEAR: i32 = 3;
const NEAR_IN: usize = 3;
const AROUND: i32 = 10;
const AROUND_IN: usize = 12;
const REST: usize = 256;

thread_local! {
    /// Squares known to have changed just now.
    static TOUCHED: std::cell::RefCell<Vec<At>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Something has happened at `at` that others should see at once.
pub(crate) fn touched(at: At) {
    if super::is_guest() || super::has_others() {
        TOUCHED.with(|t| t.borrow_mut().push(at));
    }
}

/// A body has come to lie there.
pub(crate) fn touched_by(body: &pz_world::save::visual::DeadBodyRef) {
    if let Ok(b) = body.try_borrow() {
        touched((b.base.x.floor() as i32, b.base.y.floor() as i32, b.base.z.floor() as i32));
    }
}

/// A square that is no longer as agreed, what is gone from it and what new.
pub(super) struct Changed {
    pub at: At,
    gone: Ids,
    fresh: Ids,
}

impl Watch {
    pub(super) fn knows(&self, chunk: Chunk) -> bool {
        self.chunks.contains_key(&chunk)
    }

    /// From now on `chunk` is the same in another copy.
    fn start(&mut self, chunk: Chunk, cell: &IsoCell, sprites: &IsoSpriteManager) {
        let Some(c) = cell.chunks.get(&chunk) else { return };
        let mut agreed = Agreed::default();
        for z in c.min_level..=c.max_level {
            for y in 0..CHUNK_WIDTH {
                for x in 0..CHUNK_WIDTH {
                    let Some(sq) = c.get_grid_square(x, y, z) else { continue };
                    let Ok(sq) = sq.try_borrow() else { continue };
                    if !sq.objects.is_empty() || !sq.static_moving.is_empty() {
                        agreed.set(z, (y * CHUNK_WIDTH + x) as usize, marks::square(&sq, sprites));
                    }
                }
            }
        }
        self.chunks.insert(chunk, agreed);
    }

    fn look(&mut self, at: At, cell: &IsoCell, sprites: &IsoSpriteManager, found: &mut Vec<Changed>) {
        let chunk = chunk_of(at);
        let Some(agreed) = self.chunks.get_mut(&chunk) else { return };
        let Some(sq) = cell.get_grid_square(at.0, at.1, at.2) else { return };
        let Ok(sq) = sq.try_borrow() else { return };
        let place = place_in(at);
        let known = agreed.mark(at.2, place);
        if known.is_none() && sq.objects.is_empty() && sq.static_moving.is_empty() {
            return;
        }
        let now = marks::square(&sq, sprites);
        if known == Some(now.0.max(1)) {
            return;
        }
        let before = agreed.ids(at.2, place);
        let without = |a: &[i64], b: &[i64]| -> Ids {
            if a.is_empty() {
                return Ids::new();
            }
            let b: FxHashSet<i64> = b.iter().copied().collect();
            a.iter().copied().filter(|id| !b.contains(id)).collect()
        };
        found.push(Changed { at, gone: without(before, &now.1), fresh: without(&now.1, before) });
        agreed.set(at.2, place, now);
    }

    /// A frame's share of looking for squares that have changed, most of it
    /// around `people`.
    fn changed(&mut self, people: &[[f32; 3]], cell: &IsoCell, sprites: &IsoSpriteManager) -> Vec<Changed> {
        let mut found = Vec::new();
        for at in TOUCHED.with(|t| std::mem::take(&mut *t.borrow_mut())) {
            self.look(at, cell, sprites, &mut found);
        }
        self.turn = self.turn.wrapping_add(1);
        let turn = self.turn;
        for p in people {
            let (x, y, z) = (p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
            let mut ring = |r: i32, every: usize, level: i32| {
                let side = (2 * r + 1) as usize;
                for n in (turn % every..side * side).step_by(every) {
                    let at = (x - r + (n % side) as i32, y - r + (n / side) as i32, level);
                    self.look(at, cell, sprites, &mut found);
                }
            };
            ring(NEAR, NEAR_IN, z);
            ring(AROUND, AROUND_IN, z);
            ring(AROUND, AROUND_IN * 4, z + 1);
            ring(AROUND, AROUND_IN * 4, z - 1);
        }
        self.rest(turn, cell, sprites, &mut found);
        found
    }

    /// All the squares, a level of a chunk after another.
    fn rest(&mut self, turn: usize, cell: &IsoCell, sprites: &IsoSpriteManager, found: &mut Vec<Changed>) {
        let mut levels: Vec<(Chunk, i32)> = Vec::new();
        for c in self.chunks.keys() {
            if let Some(chunk) = cell.chunks.get(c) {
                levels.extend((chunk.min_level..=chunk.max_level).map(|z| (*c, z)));
            }
        }
        if levels.is_empty() {
            return;
        }
        let each = REST / 64;
        for n in 0..each.min(levels.len()) {
            let ((wx, wy), z) = levels[(turn * each + n) % levels.len()];
            for i in 0..64 {
                let at = (wx * CHUNK_WIDTH + i % CHUNK_WIDTH, wy * CHUNK_WIDTH + i / CHUNK_WIDTH, z);
                self.look(at, cell, sprites, found);
            }
        }
    }
}

/// `a` and `b` in order, those that are the same side by side.
enum Pair {
    Both(usize, usize),
    Ours(usize),
    Theirs(usize),
}

/// The fewest changes that make `ours` into `theirs`.
fn side_by_side(ours: &[u64], theirs: &[u64]) -> Vec<Pair> {
    let (n, m) = (ours.len(), theirs.len());
    let mut most = vec![0u16; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            most[at(i, j)] = if ours[i] == theirs[j] {
                most[at(i + 1, j + 1)] + 1
            } else {
                most[at(i + 1, j)].max(most[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(n.max(m));
    while i < n || j < m {
        if i < n && j < m && ours[i] == theirs[j] {
            out.push(Pair::Both(i, j));
            (i, j) = (i + 1, j + 1);
        } else if j >= m || i < n && most[at(i + 1, j)] >= most[at(i, j + 1)] {
            out.push(Pair::Ours(i));
            i += 1;
        } else {
            out.push(Pair::Theirs(j));
            j += 1;
        }
    }
    out
}

fn id_of(i: &ItemRef) -> i64 {
    i.try_borrow().map_or(0, |i| i64::from(i.id))
}

/// The containers an object told of comes with.
fn containers_told(o: &IsoObjectRef) -> Vec<ContainerRef> {
    let mut o = o.borrow_mut();
    if let ObjectKind::Mannequin(m) = &mut o.kind {
        return m.runtime_container.clone().or_else(|| m.container.take().map(SharedContainer::from_container)).into_iter().collect();
    }
    o.install_runtime_containers(|_| {}).iter().cloned().collect()
}

/// Those of an object that is here, as Lua has them.
fn containers_here(t: &mut Thread, o: &Value) -> LuaResult<Vec<ContainerRef>> {
    let many = call(t, o, "getContainerCount", &[])?.as_num().unwrap_or(0.0) as i32;
    let mut out = Vec::new();
    for i in 0..many {
        let c = call(t, o, "getContainerByIndex", &[Value::from(i)])?;
        out.extend(bind_item_container::container_of_value(&c));
    }
    Ok(out)
}

fn call(t: &mut Thread, on: &Value, name: &str, args: &[Value]) -> LuaResult<Value> {
    let f = t.table_get(on, &Value::str(name))?;
    let mut all = vec![on.clone()];
    all.extend_from_slice(args);
    t.call1(&f, &all)
}

/// What is told of the things in a square, or in a car, being made true
/// here.
pub(super) struct Merge<'a> {
    pub gone: &'a [i64],
    pub fresh: &'a [i64],
    /// Where each thing told of is.
    pub here: FxHashMap<i64, ContainerRef>,
    pub any: bool,
}

impl Merge<'_> {
    /// `ours` gets what is new in `theirs` and loses what is gone from it.
    pub(super) fn containers(&mut self, t: &mut Thread, ours: &ContainerRef, theirs: &ContainerRef) -> LuaResult<()> {
        let told = std::mem::take(&mut theirs.borrow_mut().items);
        let own = ours.borrow().items.clone();
        let ids: FxHashSet<i64> = told.iter().map(id_of).collect();
        for i in &own {
            let id = id_of(i);
            if !ids.contains(&id) && self.gone.contains(&id) {
                bind_item_container::remove(t, ours, i)?;
                self.any = true;
            }
        }
        for i in told {
            shared::set_container(&i, None);
            let id = id_of(&i);
            if let Some(o) = own.iter().find(|o| id_of(o) == id) {
                let (a, b) = (o.borrow(), i.borrow());
                if marks::item(&a) == marks::item(&b) {
                    let inside = marks::inside(&a).zip(marks::inside(&b));
                    drop((a, b));
                    if let Some((a, b)) = inside {
                        self.containers(t, &a, &b)?;
                    }
                    continue;
                }
                drop((a, b));
                bind_item_container::remove(t, ours, o)?;
            } else if let Some(other) = self.here.get(&id).cloned() {
                // It was in another drawer.
                let old = other.borrow().items.iter().find(|o| id_of(o) == id).cloned();
                if let Some(old) = old {
                    bind_item_container::remove(t, &other, &old)?;
                }
            } else if !self.fresh.contains(&id) {
                // Somebody here has it by now.
                continue;
            }
            bind_item_container::add_item(t, ours, Some(i))?;
            self.any = true;
        }
        Ok(())
    }

    pub(super) fn is_here(&mut self, c: &ContainerRef) {
        for i in &c.borrow().items {
            self.here.insert(id_of(i), c.clone());
        }
    }
}

impl IsoWorld {
    /// `f` with the map and the sprites.
    fn at_the_map<R>(&self, f: impl FnOnce(&IsoCell, &IsoSpriteManager) -> R) -> Option<R> {
        let sprites = self.sprites.as_ref()?.try_borrow().ok()?;
        pz_lua_api::bind_world::look_at_world(|w| w.cell.as_ref().map(|cell| f(cell, &sprites)))
    }

    /// Chunk `at` is going to another copy as it is.
    pub(super) fn chunk_is_shared(&mut self, at: Chunk) {
        let mut watch = std::mem::take(&mut self.watch);
        if !watch.knows(at) {
            self.at_the_map(|cell, sprites| watch.start(at, cell, sprites));
        }
        self.watch = watch;
    }

    /// Only the chunks `keep` says are still another's too.
    pub(super) fn chunks_still_shared(&mut self, keep: impl Fn(Chunk) -> bool) {
        self.watch.chunks.retain(|c, _| keep(*c));
    }

    /// A guest's chunks that have come whole are watched from the start.
    pub(super) fn watch_new_chunks(&mut self, lua: &mut LuaManager) {
        let new: Vec<Chunk> = self.complete.iter().copied().filter(|c| !self.watch.knows(*c)).collect();
        for at in new {
            self.chunk_is_shared(at);
            for now in self.watch.later.remove(&at).unwrap_or_default() {
                self.square_is(lua, &now);
            }
        }
        if self.watch.chunks.len() > self.complete.len() {
            let complete = std::mem::take(&mut self.complete);
            self.chunks_still_shared(|c| complete.contains(&c));
            self.complete = complete;
        }
    }

    /// The squares that have changed here, a frame's share of looking.
    pub(super) fn changed_squares(&mut self, people: &[[f32; 3]]) -> Vec<SquareNow> {
        let mut watch = std::mem::take(&mut self.watch);
        let found = self.at_the_map(|cell, sprites| watch.changed(people, cell, sprites)).unwrap_or_default();
        self.watch = watch;
        let mut out = Vec::new();
        for c in found {
            match self.square_now(c) {
                Ok(now) => out.push(now),
                Err(e) => self.log_update_error(format!("Una casilla no se puede contar: {e}")),
            }
        }
        out
    }

    fn square_now(&mut self, c: Changed) -> Result<SquareNow, String> {
        let done = self.with_stream(|_, cell, ctx| {
            let square = cell.get_grid_square(c.at.0, c.at.1, c.at.2)?;
            let ctx = SaveCtx {
                sprites: ctx.sprites,
                tables: ctx.save_tables,
                settings: ctx.save_settings,
                items: ctx.items,
                hooks: ctx.save_hooks,
                meta: Some(ctx.meta),
            };
            let mut w = Writer::new();
            Some(save_square_ref(&mut w, &ctx, &square).map(|()| w.buf).map_err(|e| e.0))
        });
        let bytes = done.flatten().ok_or("no está")??;
        super::trace(|| format!("casilla {:?} cambia: {} bytes, se van {:?}, llegan {:?}", c.at, bytes.len(), c.gone, c.fresh));
        Ok(SquareNow { at: c.at, gone: c.gone, fresh: c.fresh, data: Bytes::packed(&bytes) })
    }

    /// The square another copy tells of, as an object of its own.
    fn square_told(&mut self, now: &SquareNow) -> Result<IsoGridSquare, String> {
        let bytes = now.data.unpacked(super::messages::MOST).ok_or("no se entiende")?;
        let done = self.with_stream(|_, _, ctx| {
            let mut sq = IsoGridSquare::new(now.at.0, now.at.1, now.at.2);
            let save = SaveCtx {
                sprites: ctx.sprites,
                tables: ctx.save_tables,
                settings: ctx.save_settings,
                items: ctx.items,
                hooks: ctx.save_hooks,
                meta: None,
            };
            load_square(&mut Reader::new(&bytes), &save, WORLD_VERSION, &mut sq).map_err(|e| e.0)?;
            sq.fix_stackable_objects(ctx.sprites);
            Ok(sq)
        });
        done.unwrap_or_else(|| Err("no hay mapa".into()))
    }

    /// Makes a square what another copy says it is. Gives what they took
    /// from it that was no longer here.
    pub(super) fn square_is(&mut self, lua: &mut LuaManager, now: &SquareNow) -> Vec<i32> {
        let chunk = chunk_of(now.at);
        if !self.watch.knows(chunk) {
            if self.watch.later.len() < 4000 {
                self.watch.later.entry(chunk).or_default().push(now.clone());
            }
            return Vec::new();
        }
        let done = crate::guard::part("una casilla que cambia otro", || self.make_square(lua, now));
        match done {
            Some(Ok(missing)) => missing,
            Some(Err(e)) => {
                self.log_update_error(format!("La casilla {:?} de otro: {e}", now.at));
                Vec::new()
            }
            None => Vec::new(),
        }
    }

    fn make_square(&mut self, lua: &mut LuaManager, now: &SquareNow) -> Result<Vec<i32>, String> {
        let at = now.at;
        let fault = |e: LuaError| e.to_string();
        let told = self.square_told(now)?;
        let find = || pz_lua_api::bind_world::look_at_world(|w| w.cell.as_ref()?.get_grid_square(at.0, at.1, at.2));
        let square = match find() {
            Some(sq) => sq,
            None => {
                apply_tile(&mut lua.thread, at, PlacedTile::Square).map_err(fault)?;
                find().ok_or("no hay sitio")?
            }
        };
        // How things stand, and what is said of them.
        let (theirs, before) = {
            let sprites = self.sprites.as_ref().ok_or("sin dibujos")?.borrow();
            (marks::square(&told, &sprites), marks::square(&square.borrow(), &sprites))
        };
        let had: FxHashSet<i64> = before.1.iter().copied().collect();
        let missing = now.gone.iter().filter(|id| !had.contains(id)).filter_map(|id| i32::try_from(*id).ok()).collect();
        let mut merge = Merge { gone: &now.gone, fresh: &now.fresh, here: FxHashMap::default(), any: false };
        let mut built = false;
        if theirs.0 != before.0 {
            built = self.objects_are(lua, now, &told, &square, &mut merge)?;
            self.corpses_are(lua, now, &told, &square, &mut merge).map_err(fault)?;
            self.own_is(&told, &square);
        }
        if merge.any {
            lua.trigger_event("OnContainerUpdate", &[]);
        }
        super::trace(|| format!("casilla {at:?} de otro: obra {built}, cosas {}", merge.any));
        // Agreed on what they say; what differs is ours to tell.
        let sprites = self.sprites.as_ref().ok_or("sin dibujos")?.borrow();
        let after = marks::square(&square.borrow(), &sprites);
        let same = {
            let (mut a, mut b) = (after.1.clone(), theirs.1.clone());
            a.sort_unstable();
            b.sort_unstable();
            a == b
        };
        if let Some(agreed) = self.watch.chunks.get_mut(&chunk_of(at)) {
            agreed.set(at.2, place_in(at), if same { after } else { theirs });
        }
        Ok(missing)
    }

    fn own_is(&self, told: &IsoGridSquare, square: &pz_world::SquareRef) {
        let mut sq = square.borrow_mut();
        if marks::own(told) != marks::own(&sq) {
            sq.burnt_out = told.burnt_out;
            sq.runtime_mod_data = None;
            sq.mod_data = told.mod_data.clone();
        }
    }

    /// The objects of the square, and what they hold. Whether any has come
    /// or gone.
    fn objects_are(
        &mut self,
        lua: &mut LuaManager,
        now: &SquareNow,
        told: &IsoGridSquare,
        square: &pz_world::SquareRef,
        merge: &mut Merge<'_>,
    ) -> Result<bool, String> {
        let at = now.at;
        let fault = |e: LuaError| e.to_string();
        let value = |o: &IsoObjectRef| pz_lua_api::bind_world::square_queries::square_object_value(o, at);
        let here: Vec<IsoObjectRef> = square.borrow().objects.iter().map(ObjectSlot::ref_handle).collect();
        let there: Vec<IsoObjectRef> = told.objects.iter().map(ObjectSlot::ref_handle).collect();
        self.lights_are(lua, &here, &there, at).map_err(fault)?;
        let floor = |o: &IsoObjectRef| marks::on_the_floor(&o.borrow()).map(|i| (id_of(&i), i));
        let look = |list: &[IsoObjectRef], sprites: &IsoSpriteManager| -> Vec<u64> {
            // What lies on the floor goes by its number.
            list.iter().map(|o| floor(o).map_or_else(|| marks::object(&o.borrow(), sprites), |f| f.0 as u64 | 1 << 63)).collect()
        };
        let (ours, theirs) = {
            let sprites = self.sprites.as_ref().ok_or("sin dibujos")?.borrow();
            (look(&here, &sprites), look(&there, &sprites))
        };
        for o in &here {
            let v = value(o).map_err(fault)?;
            for c in containers_here(&mut lua.thread, &v).map_err(fault)? {
                merge.is_here(&c);
            }
        }
        let mut leave = Vec::new();
        // And after which one of ours they come.
        let mut come: Vec<(usize, Option<IsoObjectRef>)> = Vec::new();
        let mut last: Option<IsoObjectRef> = None;
        for pair in side_by_side(&ours, &theirs) {
            match pair {
                Pair::Both(i, j) => {
                    last = Some(here[i].clone());
                    if let (Some((_, a)), Some((_, b))) = (floor(&here[i]), floor(&there[j])) {
                        let same = {
                            let sprites = self.sprites.as_ref().ok_or("sin dibujos")?.borrow();
                            marks::object(&here[i].borrow(), &sprites) == marks::object(&there[j].borrow(), &sprites)
                                && marks::item(&a.borrow()) == marks::item(&b.borrow())
                        };
                        if !same {
                            leave.push(i);
                            come.push((j, last.clone()));
                            continue;
                        }
                        let bags = marks::inside(&a.borrow()).zip(marks::inside(&b.borrow()));
                        if let Some((a, b)) = bags {
                            merge.containers(&mut lua.thread, &a, &b).map_err(fault)?;
                        }
                        continue;
                    }
                    let (a, b) = (marks::contents(&here[i].borrow(), &mut Ids::new()), marks::contents(&there[j].borrow(), &mut Ids::new()));
                    if a != b {
                        let v = value(&here[i]).map_err(fault)?;
                        let ours = containers_here(&mut lua.thread, &v).map_err(fault)?;
                        for (a, b) in ours.iter().zip(containers_told(&there[j])) {
                            merge.containers(&mut lua.thread, a, &b).map_err(fault)?;
                        }
                        looks_full(&mut lua.thread, &v);
                    }
                }
                Pair::Ours(i) => match floor(&here[i]) {
                    Some((id, _)) if !now.gone.contains(&id) => last = Some(here[i].clone()),
                    _ => leave.push(i),
                },
                Pair::Theirs(j) => match floor(&there[j]) {
                    Some((id, _)) if !now.fresh.contains(&id) => {}
                    _ => come.push((j, last.clone())),
                },
            }
        }
        if leave.is_empty() && come.is_empty() {
            return Ok(false);
        }
        // The new first: a wall that changes never leaves a gap.
        let mut new: Vec<IsoObjectRef> = Vec::new();
        for (j, after) in come {
            let slot = ObjectSlot::retain(&there[j]);
            let special = told.special_objects.contains(&there[j].borrow().id);
            let on_floor = matches!(there[j].borrow().kind, ObjectKind::WorldInventory(_));
            merge.any |= on_floor;
            {
                let mut sq = square.borrow_mut();
                let id = sq.new_object_id();
                {
                    let mut o = there[j].borrow_mut();
                    o.id = id;
                    o.replace_square(Some(square), &mut pz_entity::RetiredComponents::new());
                }
                // After ours, and after those that came to the same place.
                let mut index = after.map_or(0, |a| sq.objects.iter().position(|o| o.ptr_eq_ref(&a)).map_or(0, |i| i + 1));
                while sq.objects.get(index).is_some_and(|o| new.iter().any(|n| o.ptr_eq_ref(n))) {
                    index += 1;
                }
                sq.objects.insert(index, slot);
                if special {
                    sq.special_objects.push(id);
                }
                if on_floor {
                    sq.world_objects.borrow_mut().push_object(&there[j]);
                }
            }
            new.push(there[j].clone());
        }
        for i in leave {
            let gone = PlacedTile::Remove { object: here[i].clone(), transmit: false, safe: Some(false) };
            apply_tile(&mut lua.thread, at, gone).map_err(fault)?;
            merge.any |= floor(&here[i]).is_some();
        }
        for o in &new {
            self.activate_object(lua, square, o)?;
        }
        apply_tile(&mut lua.thread, at, PlacedTile::Changed).map_err(fault)?;
        if let Some(sprites) = self.sprites.as_ref() {
            let names = self.items.as_ref().map(|i| &i.dictionary.sprite_names);
            pz_lua_api::bind_map_objects::dispatch_square(&mut lua.thread, square, sprites, names, false).map_err(fault)?;
        }
        Ok(true)
    }

    /// The switches of the square: the whole room goes with them, so they
    /// are flicked and not changed for others.
    fn lights_are(&self, lua: &mut LuaManager, here: &[IsoObjectRef], there: &[IsoObjectRef], at: At) -> LuaResult<()> {
        let on = |o: &IsoObjectRef| match &o.borrow().kind {
            ObjectKind::LightSwitch(s) => Some(s.activated),
            _ => None,
        };
        let switches = |list: &[IsoObjectRef]| -> Vec<(IsoObjectRef, bool)> { list.iter().filter_map(|o| Some((o.clone(), on(o)?))).collect() };
        for ((ours, is), (_, should)) in switches(here).into_iter().zip(switches(there)) {
            if is != should {
                let v = pz_lua_api::bind_world::square_queries::square_object_value(&ours, at)?;
                call(&mut lua.thread, &v, "setActive", &[Value::Bool(should)])?;
            }
        }
        Ok(())
    }

    fn corpses_are(
        &mut self,
        lua: &mut LuaManager,
        now: &SquareNow,
        told: &IsoGridSquare,
        square: &pz_world::SquareRef,
        merge: &mut Merge<'_>,
    ) -> LuaResult<()> {
        let here: Vec<_> = square.borrow().static_moving.iter().cloned().collect();
        let there: Vec<_> = told.static_moving.iter().cloned().collect();
        for ours in &here {
            let id = marks::corpse_id(&ours.borrow());
            let theirs = there.iter().find(|b| marks::corpse_id(&b.borrow()) == id);
            let Some(theirs) = theirs else {
                if now.gone.contains(&id) {
                    carrying::take_up(ours)?;
                    merge.any = true;
                }
                continue;
            };
            if marks::corpse(&ours.borrow()) != marks::corpse(&theirs.borrow()) {
                carrying::take_up(ours)?;
                carrying::lay_on(now.at, theirs)?;
                merge.any = true;
                continue;
            }
            let (a, b) = (marks::corpse_contents(&ours.borrow(), &mut Ids::new()), marks::corpse_contents(&theirs.borrow(), &mut Ids::new()));
            if a != b {
                let get = |t: &mut Thread, b| {
                    let v = pz_lua_api::bind_dead_body::dead_body_value(b);
                    let c = call(t, &v, "getContainer", &[])?;
                    Ok::<_, LuaError>(bind_item_container::container_of_value(&c))
                };
                let ours = get(&mut lua.thread, ours)?;
                let theirs = get(&mut lua.thread, theirs)?;
                if let (Some(a), Some(b)) = (ours, theirs) {
                    merge.containers(&mut lua.thread, &a, &b)?;
                }
            }
        }
        for theirs in &there {
            let id = marks::corpse_id(&theirs.borrow());
            let known = here.iter().any(|b| marks::corpse_id(&b.borrow()) == id);
            if !known && now.fresh.contains(&id) {
                carrying::lay_on(now.at, theirs)?;
                merge.any = true;
            }
        }
        Ok(())
    }

    /// What our player took here had already been taken where the world is.
    pub(super) fn not_ours(&mut self, lua: &mut LuaManager, ids: &[i32]) {
        let Some(player) = bind_players::player(0) else { return };
        let inventory = player.borrow().items.inventory.clone();
        fn find(c: &ContainerRef, id: i32) -> Option<(ContainerRef, ItemRef)> {
            for i in &c.borrow().items {
                let Ok(item) = i.try_borrow() else { continue };
                if item.id == id {
                    return Some((c.clone(), i.clone()));
                }
                if let Some(found) = marks::inside(&item).and_then(|c| find(&c, id)) {
                    return Some(found);
                }
            }
            None
        }
        for id in ids {
            if let Some((c, i)) = find(&inventory, *id) {
                if let Err(e) = bind_item_container::remove(&mut lua.thread, &c, &i) {
                    self.log_update_error(format!("Algo que ya no estaba: {e}"));
                }
            }
        }
    }
}

/// Shelves look full or empty.
fn looks_full(t: &mut Thread, object: &Value) {
    let f = t.globals().get_str("ItemPicker");
    let update = t.table_get(&f, &Value::str("updateOverlaySprite"));
    if let Ok(update) = update {
        if !update.is_nil() {
            if let Err(e) = t.call1(&update, std::slice::from_ref(object)) {
                eprintln!("ItemPicker.updateOverlaySprite: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::wire::Wire;
    use super::*;

    fn told(ours: &[u64], theirs: &[u64]) -> String {
        side_by_side(ours, theirs)
            .iter()
            .map(|p| match p {
                Pair::Both(..) => '=',
                Pair::Ours(_) => '-',
                Pair::Theirs(_) => '+',
            })
            .collect()
    }

    #[test]
    fn only_what_differs_comes_and_goes() {
        assert_eq!(told(&[1, 2, 3], &[1, 2, 3]), "===");
        // A door that opens.
        assert_eq!(told(&[1, 2, 3], &[1, 9, 3]).matches('=').count(), 2);
        assert_eq!(told(&[1, 3], &[1, 2, 3]), "=+=");
        assert_eq!(told(&[1, 2, 3], &[1, 3]), "=-=");
        assert_eq!(told(&[], &[5]), "+");
    }

    #[test]
    fn a_square_travels() {
        let now = SquareNow { at: (10615, 9400, -1), gone: vec![5, 1 << 40], fresh: vec![-7], data: Bytes::packed(&[1, 2, 3]) };
        assert_eq!(SquareNow::from_bytes(&now.to_bytes()), Some(now));
    }

    #[test]
    fn what_is_agreed_is_remembered_by_place() {
        let mut a = Agreed::default();
        assert_eq!(a.mark(0, 5), None);
        a.set(0, 5, (0, vec![3]));
        assert_eq!(a.mark(0, 5), Some(1), "a square that is there is never nought");
        assert_eq!(a.ids(0, 5), [3]);
        a.set(0, 5, (8, vec![]));
        assert_eq!((a.mark(0, 5), a.ids(0, 5).len()), (Some(8), 0));
        assert_eq!((chunk_of((-1, 8, 0)), place_in((-1, 8, 0))), ((-1, 1), 7));
    }
}
