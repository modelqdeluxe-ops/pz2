//! What the interact key finds on the squares around a player
//! (`IsoPlayer.getContextDoorOrWindowOrWindowFrame`,
//! `doContextDoorOrWindowOrWindowFrame` and the helpers it calls), and the
//! square checks of `doContextHutch`, `doContextButcherHook`,
//! `doContextAnimalInteraction`, `doContextRestOnFurniture` and
//! `doContextHopOverFence`.
//!
//! The order of the branches is the character's
//! (`pz_characters::character::player::context`); this module answers what
//! each branch sees of the cell.
//!
//! The ladders of a square are here too (`getLadder`, `getLadderUnder`),
//! and what a crowbar can force.

use pz_characters::character::player::context::{ContextQuery, ContextSpecial};
use pz_characters::character::player::{ContextualAction, ContextualActionKind};
use pz_characters::character::state::{Forceable, Ladder};
use pz_inventory::floor_drop::HostResult;
use pz_pathfind::mover::ObjectRef;
use pz_world::object_slot::IsoObjectRef;
use pz_world::objects::{IsoObject, ObjectKind};
use pz_world::{EdgeFacing, IsoDirections, IsoGridSquare, SquareRef};

use crate::{StatesWorldAdapter, Thumper};

fn oref(sq: &IsoGridSquare, o: &IsoObject) -> ObjectRef {
    ObjectRef { x: sq.x, y: sq.y, z: sq.z, id: o.id }
}

fn action(kind: ContextualActionKind, dir: IsoDirections, obj: ObjectRef) -> ContextualAction {
    ContextualAction::new(kind, Some(dir), Some((obj.x, obj.y, obj.z)), Some(obj.id as i64))
}

impl StatesWorldAdapter<'_> {
    fn adjacent_of(&self, p: (i32, i32, i32), dir: IsoDirections) -> Option<SquareRef> {
        let (dx, dy) = dir.delta();
        self.cell.get_grid_square(p.0 + dx, p.1 + dy, p.2)
    }

    /// `IsoDoor.getSpriteEdge(ignoreOpen)` / `IsoThumpable.getSpriteEdge`:
    /// the edge the object is on (an open door stands on the edge its
    /// open sprite is attached to).
    pub(crate) fn sprite_edge(&self, o: &IsoObject, ignore_open: bool) -> Option<IsoDirections> {
        let edge = |north: bool| if north { IsoDirections::N } else { IsoDirections::W };
        let (north, open, door) = match &o.kind {
            ObjectKind::Door(d) => (d.north, d.open, true),
            ObjectKind::Thumpable(t) if t.is_door || self.env().is_window(o) => (t.north, t.open, false),
            _ => return None,
        };
        if !open || ignore_open {
            return Some(edge(north));
        }
        let env = self.env();
        if door && env.obj_has_prop(o, "GarageDoor") {
            return Some(edge(north));
        }
        if env.obj_has_flag(o, "attachedE") {
            return Some(IsoDirections::E);
        }
        if env.obj_has_flag(o, "attachedS") {
            return Some(IsoDirections::S);
        }
        Some(if north { IsoDirections::W } else { IsoDirections::N })
    }

    /// `IsoGridSquare.getOpenDoor(dir)`: an open door or thumpable in the
    /// special objects whose open edge is `dir`.
    fn get_open_door(&self, sq: &IsoGridSquare, dir: IsoDirections) -> Option<IsoObjectRef> {
        sq.get_special_objects().find(|o| {
            let o = o.borrow();
            let open = match &o.kind {
                ObjectKind::Door(d) => d.open,
                ObjectKind::Thumpable(t) => t.open,
                _ => false,
            };
            open && self.sprite_edge(&o, false) == Some(dir)
        })
    }

    /// `IsoGridSquare.getDoorOrWindowOrWindowFrame(dir, ignoreOpen)`, the
    /// last object first.
    fn get_door_or_window_or_frame(&self, sq: &IsoGridSquare, dir: IsoDirections, ignore_open: bool) -> Option<IsoObjectRef> {
        let edge = |north: bool| if north { IsoDirections::N } else { IsoDirections::W };
        sq.objects.iter().rev().find(|slot| {
            let o = slot.borrow();
            match &o.kind {
                ObjectKind::Door(_) | ObjectKind::Thumpable(_) => self.sprite_edge(&o, ignore_open) == Some(dir),
                ObjectKind::Window(w) => edge(w.north) == dir,
                ObjectKind::WindowFrame { north } => edge(*north) == dir,
                _ => false,
            }
        }).map(|slot| slot.ref_handle())
    }

    /// `getContextDoorOrWindowOrWindowFrame(dir)`.
    pub fn context_door_or_window_object_at(&self, q: &ContextQuery, dir: IsoDirections) -> Option<ObjectRef> {
        let cur_owner = self.at(q.square)?;
        let cur = cur_owner.borrow();
        let adj_owner = self.adjacent_of(q.square, dir);
        let hooks = self.env().hooks();
        let found = |sq: &IsoGridSquare, o: IsoObjectRef| Some(oref(sq, &o.borrow()));
        let blocked = |adj: &IsoGridSquare| self.env().is_blocked_to(&cur, Some(adj));
        use IsoDirections as D;
        match dir {
            D::N => {
                if let Some(o) = self.get_open_door(&cur, dir) {
                    return found(&cur, o);
                }
                if let Some(o) = self.get_door_or_window_or_frame(&cur, dir, true) {
                    return found(&cur, o);
                }
                if let Some(o) = cur.get_door_facing(EdgeFacing::NorthSouth, &hooks) {
                    return found(&cur, o);
                }
                let adj_owner = adj_owner?;
                let adj = adj_owner.borrow();
                if blocked(&adj) {
                    return None;
                }
                self.get_open_door(&adj, D::S).and_then(|o| found(&adj, o))
            }
            D::S => {
                if let Some(o) = self.get_open_door(&cur, dir) {
                    return found(&cur, o);
                }
                let adj_owner = adj_owner?;
                let adj = adj_owner.borrow();
                let b = blocked(&adj);
                if let Some(o) = self.get_door_or_window_or_frame(&adj, D::N, b) {
                    return found(&adj, o);
                }
                adj.get_door_facing(EdgeFacing::NorthSouth, &hooks).and_then(|o| found(&adj, o))
            }
            D::W => {
                if let Some(o) = self.get_open_door(&cur, dir) {
                    return found(&cur, o);
                }
                if let Some(o) = self.get_door_or_window_or_frame(&cur, dir, true) {
                    return found(&cur, o);
                }
                if let Some(o) = cur.get_door_facing(EdgeFacing::EastWest, &hooks) {
                    return found(&cur, o);
                }
                let adj_owner = adj_owner?;
                let adj = adj_owner.borrow();
                if blocked(&adj) {
                    return None;
                }
                self.get_open_door(&adj, D::E).and_then(|o| found(&adj, o))
            }
            D::E => {
                if let Some(o) = self.get_open_door(&cur, dir) {
                    return found(&cur, o);
                }
                let adj_owner = adj_owner?;
                let adj = adj_owner.borrow();
                let b = blocked(&adj);
                if let Some(o) = self.get_door_or_window_or_frame(&adj, D::W, b) {
                    return found(&adj, o);
                }
                adj.get_door_facing(EdgeFacing::EastWest, &hooks).and_then(|o| found(&adj, o))
            }
            _ => None,
        }
    }

    fn context_thumper(q: &ContextQuery) -> Thumper {
        Thumper {
            id: q.chr,
            x: q.x,
            y: q.y,
            z: q.square.2 as f32,
            current_square: Some(q.square),
            zombie: false,
            animal: false,
            crawling: false,
            strength: 0,
            cognition: 0,
            vehicle: None,
            hunting: false,
        }
    }

    /// With shift, the curtain of a window or a window frame the player
    /// reaches, if it has one.
    fn context_curtain(&self, q: &ContextQuery, dir: IsoDirections, opening: ObjectRef) -> Vec<ContextualAction> {
        self.curtains_of(opening)
            .filter(|c| self.can_reach_curtain(*c, q.square))
            .map(|c| action(ContextualActionKind::ToggleCurtain, dir, c))
            .into_iter()
            .collect()
    }

    /// `doContextDoorOrWindowOrWindowFrame(dir, obj)`.
    pub fn context_do_door_or_window_at(
        &self,
        q: &ContextQuery,
        dir: IsoDirections,
        obj: ObjectRef,
    ) -> HostResult<Vec<ContextualAction>> {
        use ContextualActionKind as K;
        let Some((sq_owner, o_owner)) = self.find(obj) else { return Ok(Vec::new()) };
        let sq = sq_owner.borrow();
        let o = o_owner.borrow();
        let env = self.env();
        let adj = self.adjacent_of(q.square, dir);
        // `IsoWindow.isTopOfSheetRopeHere(adj)` and `canClimbDownSheetRope`.
        let rope_top = adj.as_ref().is_some_and(|a| {
            let a = a.borrow();
            ["climbSheetTopN", "climbSheetTopS", "climbSheetTopW", "climbSheetTopE"].into_iter().any(|n| env.sq_has(&a, n))
                && env.can_climb_down_sheet_rope(Some(&a))
        });
        let thumper = Self::context_thumper(q);
        let invincible = env.sq_has(&sq, "makeWindowInvincible");
        let safe = |dir| self.is_safe_to_climb_over(q.square, dir);
        let one = |kind| Ok(vec![action(kind, dir, obj)]);
        let long_press = q.time_pressed_context >= 0.5;
        // A body in the hands goes out instead of the player.
        let through = if q.grappling { K::ThrowGrappledTargetOutWindow } else { K::ClimbThroughWindow };
        match &o.kind {
            ObjectKind::Door(_) | ObjectKind::Thumpable(_) if matches!(&o.kind, ObjectKind::Door(_)) || matches!(&o.kind, ObjectKind::Thumpable(t) if t.is_door) => {
                // doContextDoor / doContextThumpableDoor
                if let ObjectKind::Door(d) = &o.kind {
                    if q.shift
                        && d.has_curtain
                        && q.ticks_since_pressed_movement > 15.0
                        && self.is_facing_sheet(obj, Some(q.square), q.facing)
                    {
                        return one(K::ToggleCurtain);
                    }
                }
                if long_press && o.is_hoppable(self.sprites) && !q.ignore_auto_vault {
                    if q.grappling {
                        return Ok(vec![action(K::ThrowGrappledOverFence, dir.rot180(), obj)]);
                    }
                    return one(K::ClimbOverFence);
                }
                one(K::ToggleDoor)
            }
            ObjectKind::Window(w) if !invincible => {
                // doContextWindow
                if q.shift {
                    return Ok(self.context_curtain(q, dir, obj));
                }
                let barricaded = env.hooks().object_barricaded(&sq, &o);
                if long_press {
                    if self.window_can_climb_through(&sq, &o, Some(&thumper)) {
                        return one(through);
                    }
                    if !w.perma_locked && !barricaded && !w.open && !w.destroyed {
                        return one(K::ToggleWindow);
                    }
                    return Ok(Vec::new());
                }
                if w.health > 0 && !w.destroyed {
                    if self.barricade_for_character(&sq, w.north, Some(&thumper)).is_none() {
                        if q.grappling && self.window_can_climb_through(&sq, &o, Some(&thumper)) {
                            return one(through);
                        }
                        return one(K::ToggleWindow);
                    }
                } else if w.glass_removed && !barricaded {
                    if q.grappling || safe(dir) || sq.have_sheet_rope || rope_top {
                        return one(through);
                    }
                }
                Ok(Vec::new())
            }
            ObjectKind::Thumpable(_) if !invincible => {
                // doContextThumpableWindow
                if q.shift {
                    return Ok(self.context_curtain(q, dir, obj));
                }
                if !self.thumpable_can_climb_through(&sq, &o, Some(&thumper)) {
                    return Ok(Vec::new());
                }
                if q.grappling || long_press || safe(dir) || sq.have_sheet_rope || rope_top {
                    return one(through);
                }
                Ok(Vec::new())
            }
            ObjectKind::WindowFrame { north } => {
                // doContextWindowFrame
                if q.shift {
                    return Ok(self.context_curtain(q, dir, obj));
                }
                if (q.grappling || long_press || safe(dir) || rope_top)
                    && self.frame_can_climb_through(&sq, *north, Some(&thumper))
                {
                    return one(through);
                }
                Ok(Vec::new())
            }
            _ => Ok(Vec::new()),
        }
    }

    /// The square checks of the hutch, butcher hook, animal and furniture
    /// branches: the neighbour's first, then the player's own square.
    pub fn context_special_at(
        &self,
        q: &ContextQuery,
        dir: IsoDirections,
        which: ContextSpecial,
    ) -> HostResult<Option<ContextualAction>> {
        use ContextualActionKind as K;
        if q.grappling {
            return Ok(None);
        }
        let squares = [self.adjacent_of(q.square, dir), self.at(q.square)];
        match which {
            ContextSpecial::Hutch => {
                for sq in squares.iter().flatten() {
                    let sq = sq.borrow();
                    let hutch = sq.get_special_objects().find(|o| matches!(o.borrow().kind, ObjectKind::Hutch(_)));
                    if let Some(h) = hutch {
                        return Ok(Some(action(K::OpenHutch, dir, oref(&sq, &h.borrow()))));
                    }
                }
            }
            ContextSpecial::ButcherHook => {
                for sq in squares.iter().flatten() {
                    let sq = sq.borrow();
                    let hook = sq.objects.iter().find(|o| matches!(o.borrow().kind, ObjectKind::ButcherHook));
                    if let Some(h) = hook {
                        return Ok(Some(action(K::OpenButcherHook, dir, oref(&sq, &h.borrow()))));
                    }
                }
            }
            ContextSpecial::AnimalInteraction => {
                for sq in squares.iter().flatten() {
                    let sq = sq.borrow();
                    let here = (sq.x, sq.y, sq.z);
                    let animal = self
                        .thumpers_near(q.x, q.y, 3.0)
                        .into_iter()
                        .find(|c| c.animal && c.current_square == Some(here));
                    if let Some(animal) = animal {
                        let found = ContextualAction::new(K::AnimalInteraction, Some(dir), Some(here), Some(i64::from(animal.id)));
                        return Ok(Some(found));
                    }
                }
            }
            ContextSpecial::RestOnFurniture => {
                for sq in squares.iter().flatten() {
                    let sq = sq.borrow();
                    let env = self.env();
                    let bed = sq.objects.iter().find(|o| env.obj_has_flag(&o.borrow(), "bed"));
                    if let Some(b) = bed {
                        return Ok(Some(action(K::RestOnFurniture, dir, oref(&sq, &b.borrow()))));
                    }
                }
            }
            ContextSpecial::DoorCurtain => {
                let hooks = self.env().hooks();
                let here = [(1, EdgeFacing::NorthSouth), (1, EdgeFacing::EastWest)];
                let beyond = match dir {
                    IsoDirections::E => Some((0, EdgeFacing::NorthSouth)),
                    IsoDirections::S => Some((0, EdgeFacing::EastWest)),
                    _ => None,
                };
                for (which, facing) in here.into_iter().chain(beyond) {
                    let Some(sq) = &squares[which] else { continue };
                    let sq = sq.borrow();
                    let Some(door) = sq.get_door_facing(facing, &hooks) else { continue };
                    let door = oref(&sq, &door.borrow());
                    if self.is_facing_sheet(door, Some(q.square), q.facing) {
                        return Ok(Some(action(K::ToggleCurtain, dir, door)));
                    }
                }
            }
        }
        Ok(None)
    }

    /// The `HoppableN/W` square of `doContextHopOverFence(dir)` and its
    /// object (`getHoppable(north)`).
    pub fn context_hoppable_at(&self, q: &ContextQuery, dir: IsoDirections) -> Option<((i32, i32, i32), Option<i64>)> {
        let (owner, flag, north) = match dir {
            IsoDirections::N => (self.at(q.square)?, "HoppableN", true),
            IsoDirections::W => (self.at(q.square)?, "HoppableW", false),
            IsoDirections::S => (self.adjacent_of(q.square, dir)?, "HoppableN", true),
            IsoDirections::E => (self.adjacent_of(q.square, dir)?, "HoppableW", false),
            _ => return None,
        };
        let sq = owner.borrow();
        if !self.env().sq_has(&sq, flag) {
            return None;
        }
        let object = self.env().collide().get_hoppable(&sq, north).map(|id| id as i64);
        Some(((sq.x, sq.y, sq.z), object))
    }

    /// `current.has(IsoFlagType.climbSheetN/S/W/E)` for `dir`.
    pub fn context_sheet_rope_side_at(&self, q: &ContextQuery, dir: IsoDirections) -> bool {
        let flag = match dir {
            IsoDirections::N => "climbSheetN",
            IsoDirections::S => "climbSheetS",
            IsoDirections::W => "climbSheetW",
            IsoDirections::E => "climbSheetE",
            _ => return false,
        };
        self.at(q.square).is_some_and(|sq| self.env().sq_has(&sq.borrow(), flag))
    }

    /// `square.getLadder()`.
    pub fn ladder_at(&self, p: (i32, i32, i32)) -> Option<Ladder> {
        let owner = self.at(p)?;
        let sq = owner.borrow();
        let env = self.env();
        let sides = [("ladderN", IsoDirections::N), ("ladderW", IsoDirections::W), ("ladderS", IsoDirections::S), ("ladderE", IsoDirections::E)];
        sq.objects.iter().find_map(|slot| {
            let o = slot.borrow();
            let (_, side) = sides.into_iter().find(|(name, _)| env.obj_has_prop(&o, name))?;
            let wood = env.obj_prop(&o, "Material").is_some_and(|m| m.eq_ignore_ascii_case("Wood"));
            Some(Ladder { object: oref(&sq, &o), side, wood })
        })
    }

    /// `square.getLadderUnder()`: the ladder on the level below, on the side
    /// it leans on.
    pub fn ladder_under_at(&self, p: (i32, i32, i32)) -> Option<Ladder> {
        [IsoDirections::N, IsoDirections::W, IsoDirections::S, IsoDirections::E].into_iter().find_map(|dir| {
            self.adjacent_of(p, dir)?;
            let (dx, dy) = dir.delta();
            self.ladder_at((p.0 + dx, p.1 + dy, p.2 - 1)).filter(|l| l.side == dir.rot180())
        })
    }

    /// `square.isSolidFloor()`.
    pub fn solid_floor_at(&self, p: (i32, i32, i32)) -> bool {
        self.at(p).is_some_and(|sq| sq.borrow().has(self.sprites.tables.flag.solidfloor))
    }

    /// The ladder's part of `calculateClimbOutcome`: past the top there is a
    /// floor, or another ladder, and nothing closes the way.
    pub fn can_leave_ladder_at(&self, top: (i32, i32, i32), dir: IsoDirections) -> bool {
        let (Some(from), Some(to)) = (self.at(top), self.adjacent_of(top, dir)) else { return false };
        let (from, exit) = (from.borrow(), to.borrow());
        let landing = exit.treat_as_solid_floor(self.sprites) || self.ladder_at((exit.x, exit.y, exit.z)).is_some();
        landing
            && !exit.has(self.sprites.tables.flag.solidtrans)
            && (!from.is_wall_to(Some(&exit), self.sprites, self.cell) || self.env().collide().is_hoppable_to(&from, Some(&exit)))
    }

    /// What a crowbar finds of a door or a window (`isLocked()`,
    /// `isNotValidForForcing()`).
    pub fn forceable_at(&self, r: ObjectRef) -> Option<Forceable> {
        let (sq_owner, o_owner) = self.find(r)?;
        let (sq, o) = (sq_owner.borrow(), o_owner.borrow());
        let env = self.env();
        let barricaded = env.hooks().object_barricaded(&sq, &o);
        let door = |open: bool| open || barricaded || env.obj_has_prop(&o, "forceLocked");
        let (locked, north, spoilt) = match &o.kind {
            ObjectKind::Door(d) => (d.locked, d.north, door(d.open)),
            ObjectKind::Thumpable(t) if t.is_door => (t.locked, t.north, door(t.open)),
            ObjectKind::Window(w) => {
                let opens = !barricaded && !w.destroyed && w.open_sprite.is_some();
                (w.locked, w.north, w.open || !opens || self.window_invincible(&sq, &o, w.north))
            }
            _ => return None,
        };
        Some(Forceable { locked, spoilt, square: (r.x, r.y, r.z), north })
    }

    /// Whether a body can be thrown from `square` over what is on its side
    /// `dir` (`IsoWindow.canClimbThroughHelper`).
    pub fn can_throw_over(&self, t: &Thumper, square: (i32, i32, i32), dir: IsoDirections) -> bool {
        let (Some(from), to) = (self.at(square), self.adjacent_of(square, dir)) else { return false };
        let north = matches!(dir, IsoDirections::N | IsoDirections::S);
        let (from, to) = (from.borrow(), to.as_ref().map(|s| s.borrow()));
        self.can_climb_through_helper(t, &from, to.as_deref(), north)
    }
}
