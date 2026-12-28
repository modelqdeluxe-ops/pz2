//! A melee weapon swung at what is not a character: the door, the window,
//! the barricade, the wall somebody built, the compost bin or the tree in
//! front.
//!
//! What one swing reaches is what the original's `CheckObjectHit` looks at:
//! the square ahead and then the edges it crosses, one thing in each.

use pz_characters::character::context::WorldSoundRequest;
use pz_characters::character::state::cx::{BlowLanded, ObjectBlow, WindowAhead, WindowInReach};
use pz_pathfind::mover::ObjectRef;
use pz_world::los::TestResults;
use pz_world::objects::ObjectKind;
use pz_world::IsoObject;

use super::{StatesWorldAdapter, Thumper};

/// Under this share of the way a swing does not lean to that side.
const LEAN: f32 = 0.382_683_43;

/// `ParameterMeleeHitSurface.Material`.
mod surface {
    pub const DEFAULT: f32 = 0.0;
    pub const GLASS: f32 = 3.0;
    pub const METAL: f32 = 5.0;
    pub const WOOD: f32 = 8.0;
    pub const GARAGE_DOOR: f32 = 9.0;
    pub const METAL_DOOR: f32 = 10.0;
    pub const METAL_GATE: f32 = 11.0;
    pub const TREE: f32 = 16.0;

    /// `getMaterialFromString(material)`, of a door's `DoorSound`.
    pub fn of_door(prefix: &str) -> f32 {
        const NAMES: [(&str, f32); 22] = [
            ("FarmGate", METAL_DOOR),
            ("MetalPoleGateDouble", METAL_GATE),
            ("MetalPoleGateSmall", METAL_GATE),
            ("WoodGateSmall", 14.0),
            ("WoodShackDoor", 14.0),
            ("WoodLogGate", 15.0),
            ("Body", 1.0),
            ("Fabric", 2.0),
            ("Glass", GLASS),
            ("Head", 4.0),
            ("Metal", METAL),
            ("Plastic", 6.0),
            ("Stone", 7.0),
            ("Wood", WOOD),
            ("GarageDoor", GARAGE_DOOR),
            ("MetalDoor", METAL_DOOR),
            ("MetalGate", METAL_GATE),
            ("PrisonMetalDoor", 12.0),
            ("SlidingGlassDoor", 13.0),
            ("WoodDoor", 14.0),
            ("WoodGate", 15.0),
            ("Tree", TREE),
        ];
        NAMES.iter().find(|(name, _)| name.eq_ignore_ascii_case(prefix)).map_or(DEFAULT, |(_, value)| *value)
    }

    /// `IsoThumpable.getMeleeHitSurface()`, of a tile's `ThumpSound`.
    pub fn of_thump(sound: &str) -> f32 {
        match sound {
            "ZombieThumpGarageDoor" => GARAGE_DOOR,
            "ZombieThumpMetalPoleGate" | "ZombieThumpChainlinkFence" => METAL_GATE,
            "ZombieThumpMetal" => METAL,
            "ZombieThumpWindow" | "ZombieThumpWindowExtra" => GLASS,
            "ZombieThumpWood" => WOOD,
            _ => DEFAULT,
        }
    }
}

impl StatesWorldAdapter<'_> {
    /// The blow of `t`, who looks along `(fx, fy)`
    /// (`CombatManager.CheckObjectHit(owner, weapon)` and the tree's part of
    /// `processTreeHit`).
    pub fn blow_ahead(&mut self, t: &Thumper, (fx, fy): (f32, f32), player: bool, blow: &ObjectBlow) -> BlowLanded {
        let mut landed = BlowLanded::default();
        let Some(here @ (x, y, z)) = t.current_square else { return landed };
        let len = (fx * fx + fy * fy).sqrt().max(1e-6);
        let side = |v: f32| if v.abs() / len > LEAN { v.signum() as i32 } else { 0 };
        let (dx, dy) = (side(fx), side(fy));
        let ahead = (x + dx, y + dy, z);
        self.blow_on_square(ahead, None, here, t, player, blow, &mut landed);
        let tree = if self.blocked_between(ahead, here) {
            None
        } else {
            // The original keeps the last one placed.
            self.objects_where(ahead, |o| matches!(o.kind, ObjectKind::Tree(_))).first().copied()
        };
        let edges = [
            (dy < 0, here, true),
            (dy > 0, (x, y + 1, z), true),
            (dx > 0, (x + 1, y, z), false),
            (dx < 0, here, false),
        ];
        for (_, sq, north) in edges.into_iter().filter(|e| e.0) {
            self.blow_on_square(sq, Some(north), here, t, player, blow, &mut landed);
        }
        if let Some(tree) = tree {
            landed.tree = self.blow_on_tree(tree, t, player, blow, &mut landed);
        }
        landed
    }

    /// `checkObjectHit(owner, weapon, square, north, west)`: the last thing
    /// placed on that edge of the square, or on all of it, that a blow from
    /// `here` gets at.
    #[allow(clippy::too_many_arguments)]
    fn blow_on_square(
        &mut self,
        sq: (i32, i32, i32),
        edge: Option<bool>,
        here: (i32, i32, i32),
        t: &Thumper,
        player: bool,
        blow: &ObjectBlow,
        landed: &mut BlowLanded,
    ) {
        if self.cell.get_grid_square(sq.0, sq.1, sq.2).is_none() {
            return;
        }
        let line = self.vision_line(sq, here, false);
        let clear = line == TestResults::Clear;
        let past_door = clear || line == TestResults::ClearThroughClosedDoor;
        let past_glass = clear || line == TestResults::ClearThroughWindow;
        let beside = (sq.0 - here.0).abs() <= 1 && (sq.1 - here.1).abs() <= 1 && sq.2 == here.2;
        let behind_wall = line == TestResults::Blocked && beside;
        for r in self.objects_where(sq, |_| true) {
            let Some(object) = self.object_ref(r) else { continue };
            let reached = {
                let o = object.borrow();
                let across = |north: bool| if north { (sq.0, sq.1 - 1, sq.2) } else { (sq.0 - 1, sq.1, sq.2) };
                match &o.kind {
                    ObjectKind::Door(d) => edge == Some(d.north) && (past_door || here == across(d.north)),
                    ObjectKind::Window(w) => edge == Some(w.north) && past_glass,
                    ObjectKind::Compost(_) => clear,
                    ObjectKind::Thumpable(b) => {
                        let wall = self.is_built_wall(&o);
                        if !b.is_door && !self.env().is_window(&o) && !wall && b.block_all_the_square {
                            clear
                        } else {
                            edge == Some(b.north) && (past_door || past_glass || here == across(b.north) || wall && behind_wall)
                        }
                    }
                    _ => false,
                }
            };
            let Some(target) = Some(r).filter(|_| reached).and_then(|r| self.struck_part(r, t, blow.pierces)) else { continue };
            if self.blow_on_target(target, t, player, blow, landed) {
                landed.object = true;
                return;
            }
        }
    }

    /// `IsoObject.isWall()`.
    fn is_built_wall(&self, o: &IsoObject) -> bool {
        self.env().props(o).is_some_and(|p| {
            ["WallN", "WallNTrans", "WallW", "WallWTrans", "WallNW"].into_iter().any(|n| self.env().flag(n).is_some_and(|f| p.has(f)))
        })
    }

    /// `getThumpableFor(owner, weapon)`: the boards in the way, or the thing
    /// itself.
    fn struck_part(&self, r: ObjectRef, t: &Thumper, pierces: bool) -> Option<ObjectRef> {
        let object = self.object_ref(r)?;
        let window = {
            let o = object.borrow();
            match &o.kind {
                ObjectKind::Window(w) => Some((w.north, (!w.destroyed && !w.open).then_some(r))),
                ObjectKind::Thumpable(b) if self.env().is_window(&o) => Some((b.north, None)),
                _ => None,
            }
        };
        let Some((north, itself)) = window else { return self.thumpable_for(r, Some(t)) };
        let (near, beyond) = self.boards_of(r, north, t);
        let stops = |board: Option<ObjectRef>| board.filter(|b| self.boards_stop(*b, pierces));
        stops(near).or(itself).or_else(|| stops(beyond))
    }

    /// The barricades of an opening: on the side of `t` and beyond it.
    fn boards_of(&self, r: ObjectRef, north: bool, t: &Thumper) -> (Option<ObjectRef>, Option<ObjectRef>) {
        let Some(square) = self.cell.get_grid_square(r.x, r.y, r.z) else { return (None, None) };
        let square = square.borrow();
        (self.barricade_for_character(&square, north, Some(t)), self.barricade_opposite_character(&square, north, Some(t)))
    }

    /// `!barricade.canAttackBypassIsoBarricade(owner, weapon)`.
    fn boards_stop(&self, board: ObjectRef, pierces: bool) -> bool {
        let Some(o) = self.object_ref(board) else { return false };
        let stops = matches!(&o.borrow().kind, ObjectKind::Barricade(b) if !b.is_destroyed() && (b.is_block_vision() || !pierces));
        stops
    }

    /// `CalcHitListWindow`: the nearest window of the level that the way
    /// `reach` crosses, whole or with boards that would stop the weapon.
    pub fn window_to_strike(&self, t: &Thumper, reach: (f32, f32), pierces: bool) -> Option<WindowInReach> {
        let here = t.current_square?;
        let (x0, y0) = (t.x, t.y);
        let (x1, y1) = (x0 + reach.0, y0 + reach.1);
        let span = |a: f32, b: f32| (a.min(b).floor() as i32)..=(a.max(b).floor() as i32 + 1);
        let mut best: Option<WindowInReach> = None;
        for x in span(x0, x1) {
            for y in span(y0, y1) {
                for r in self.objects_where((x, y, here.2), |o| matches!(o.kind, ObjectKind::Window(_))) {
                    let Some(object) = self.object_ref(r) else { continue };
                    let ObjectKind::Window(w) = &object.borrow().kind else { continue };
                    let north = w.north;
                    let (near, beyond) = self.boards_of(r, north, t);
                    let whole = !w.destroyed && !w.open;
                    if !whole && ![near, beyond].into_iter().flatten().any(|b| self.boards_stop(b, pierces)) {
                        continue;
                    }
                    let (wx, wy) = (x as f32, y as f32);
                    let (wx1, wy1) = if north { (wx + 1.0, wy) } else { (wx, wy + 1.0) };
                    if !segments_meet((x0, y0), (x1, y1), (wx, wy), (wx1, wy1)) {
                        continue;
                    }
                    let side = match north {
                        true if y0 < wy => (x, y - 1, here.2),
                        false if x0 < wx => (x - 1, y, here.2),
                        _ => (x, y, here.2),
                    };
                    if self.cell.get_grid_square(side.0, side.1, side.2).is_none() || self.line_clear_collide_squares(here, side, false) {
                        continue;
                    }
                    let (mx, my) = ((wx + wx1) / 2.0, (wy + wy1) / 2.0);
                    let dist_sq = (x0 - mx).powi(2) + (y0 - my).powi(2);
                    if best.is_none_or(|b| dist_sq <= b.dist_sq) {
                        best = Some(WindowInReach { window: r, at: [mx, my, here.2 as f32], dist_sq });
                    }
                }
            }
        }
        best
    }

    /// `processIsoBarricade`, `processIsoWindow` and
    /// `processIsoBarricadeOpposite`.
    pub fn blow_on_window(&mut self, r: ObjectRef, t: &Thumper, blow: &ObjectBlow) -> BlowLanded {
        let mut landed = BlowLanded::default();
        let north = {
            let Some(o) = self.object_ref(r) else { return landed };
            let ObjectKind::Window(w) = &o.borrow().kind else { return landed };
            w.north
        };
        let (near, beyond) = self.boards_of(r, north, t);
        if let Some(near) = near.filter(|b| self.boards_stop(*b, blow.pierces)) {
            self.blow_on_target(near, t, true, blow, &mut landed);
            return landed;
        }
        let whole = self.object_ref(r).is_some_and(|o| matches!(&o.borrow().kind, ObjectKind::Window(w) if !w.destroyed));
        if whole {
            self.smash_window(r, true);
            self.add_broken_glass(r, t);
        }
        if let Some(beyond) = beyond.filter(|b| self.boards_stop(*b, blow.pierces)) {
            self.blow_on_target(beyond, t, true, blow, &mut landed);
        }
        landed
    }

    /// `getWindowBetween(owner, weapon, from, to)` and whether the weapon
    /// gets past its barricades: the first one met on the straight way.
    pub fn window_in_the_way(&self, from: (i32, i32, i32), to: (i32, i32, i32), pierces: bool) -> WindowAhead {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let steps = dx.abs().max(dy.abs());
        let along = |from: i32, d: i32, i: i32| ((from as f32 + 0.5) + d as f32 * i as f32 / steps as f32).floor() as i32;
        let mut last = from;
        for i in 1..=steps {
            let next = (along(from.0, dx, i), along(from.1, dy, i), from.2);
            let found = self.window_edge(last, next);
            if let Some(r) = found {
                match self.window_against(r, pierces) {
                    WindowAhead::Nothing => {}
                    met => return met,
                }
            }
            last = next;
        }
        WindowAhead::Nothing
    }

    /// The window on an edge between two squares side by side.
    fn window_edge(&self, a: (i32, i32, i32), b: (i32, i32, i32)) -> Option<ObjectRef> {
        let mut edges = Vec::new();
        if a.0 != b.0 {
            edges.extend([((a.0.max(b.0), a.1, a.2), false), ((a.0.max(b.0), b.1, a.2), false)]);
        }
        if a.1 != b.1 {
            edges.extend([((a.0, a.1.max(b.1), a.2), true), ((b.0, a.1.max(b.1), a.2), true)]);
        }
        let on = |(sq, north)| self.objects_where(sq, |o| matches!(&o.kind, ObjectKind::Window(w) if w.north == north)).first().copied();
        edges.into_iter().find_map(on)
    }

    fn window_against(&self, r: ObjectRef, pierces: bool) -> WindowAhead {
        if [false, true].into_iter().filter_map(|side| self.barricade_of(r, side)).any(|board| self.boards_stop(board, pierces)) {
            return WindowAhead::Boarded;
        }
        let Some(o) = self.object_ref(r) else { return WindowAhead::Nothing };
        let shut = matches!(&o.borrow().kind, ObjectKind::Window(w) if !w.destroyed && !w.open);
        if shut { WindowAhead::Shut(r) } else { WindowAhead::Nothing }
    }

    /// The last placed first.
    fn objects_where(&self, sq: (i32, i32, i32), keep: impl Fn(&IsoObject) -> bool) -> Vec<ObjectRef> {
        let Some(square) = self.cell.get_grid_square(sq.0, sq.1, sq.2) else { return Vec::new() };
        let square = square.borrow();
        let list = square.objects.iter().rev().map(|o| o.borrow());
        list.filter(|o| keep(o)).map(|o| ObjectRef { x: sq.0, y: sq.1, z: sq.2, id: o.id }).collect()
    }

    /// `object.WeaponHit(owner, weapon)` of a door, a window, a barricade or
    /// something built. Nothing lands when none of it can be hit.
    pub fn blow_on(&mut self, r: ObjectRef, t: &Thumper, player: bool, blow: &ObjectBlow) -> BlowLanded {
        let mut landed = BlowLanded::default();
        if let Some(target) = self.struck_part(r, t, blow.pierces) {
            landed.object = self.blow_on_target(target, t, player, blow, &mut landed);
        }
        landed
    }

    fn blow_on_target(&mut self, target: ObjectRef, t: &Thumper, player: bool, blow: &ObjectBlow, landed: &mut BlowLanded) -> bool {
        let Some(object) = self.object_ref(target) else { return false };
        enum What {
            Barricade { metal: bool },
            Window,
            Door { surface: f32 },
            Built { door: bool, surface: f32 },
            Compost,
        }
        let what = {
            let o = object.borrow();
            match &o.kind {
                ObjectKind::Barricade(b) if b.is_destroyed() => return false,
                ObjectKind::Barricade(b) => What::Barricade { metal: b.metal_health > 0 || b.metal_bar_health > 0 },
                ObjectKind::Window(_) => What::Window,
                ObjectKind::Door(_) => What::Door { surface: surface::of_door(&self.sound_prefix(&o)) },
                ObjectKind::Compost(c) if c.health <= 0 => return false,
                ObjectKind::Compost(_) => What::Compost,
                ObjectKind::Thumpable(b) => {
                    let own = if b.is_door { None } else { self.env().obj_prop(&o, "ThumpSound").filter(|s| !s.trim().is_empty()) };
                    let surface = own.map_or_else(|| surface::of_door(&self.sound_prefix(&o)), |s| surface::of_thump(&s));
                    What::Built { door: b.is_door, surface }
                }
                _ => return false,
            }
        };
        self.engine.weapon_hit_thumpable(t.id, target);
        let mut heard = |surface: f32| landed.sounds.extend(blow.door_sound.clone().map(|name| (name, surface)));
        match what {
            What::Barricade { metal } => self.barricade_blow(target, t, metal, (blow.door_damage * 5) as f32),
            What::Window => {
                heard(surface::GLASS);
                if !blow.bare_hands {
                    self.damage_hit_window(target, t, player);
                }
            }
            What::Door { surface } => {
                heard(surface);
                landed.doors += 1;
                let mut damage = (blow.door_damage as f32 * 2.0 * blow.on_doors) as i32;
                if self.engine.rand().next(10) == 0 {
                    damage += (blow.door_damage as f32 * 6.0 * blow.on_doors) as i32;
                }
                self.with_object_mut(target, |o| {
                    if let ObjectKind::Door(d) = &mut o.kind {
                        d.health -= damage;
                    }
                });
                self.weapon_hit_sound(t.id, target);
                self.hit_door_effect(target);
                self.falls_if_broken(target, t);
            }
            What::Built { door, surface } => {
                heard(surface);
                self.with_object_mut(target, |o| {
                    if let ObjectKind::Thumpable(b) = &mut o.kind {
                        b.health -= blow.door_damage;
                    }
                });
                self.weapon_hit_sound(t.id, target);
                if door {
                    self.hit_door_effect(target);
                }
                self.falls_if_broken(target, t);
            }
            What::Compost => {
                heard(surface::WOOD);
                let left = self.with_object_mut(target, |o| match &mut o.kind {
                    ObjectKind::Compost(c) => {
                        c.health -= blow.door_damage;
                        c.health
                    }
                    _ => 1,
                });
                self.weapon_hit_sound(t.id, target);
                if left.is_some_and(|left| left <= 0) {
                    self.engine.play_sound(t.id, "BreakObject", Some(target));
                    self.destroy_any(target);
                }
            }
        }
        true
    }

    /// `IsoTree.WeaponHit(owner, weapon)`: any weapon shakes it, and those
    /// with an edge for it bring it down.
    pub fn blow_on_tree(&mut self, r: ObjectRef, t: &Thumper, player: bool, blow: &ObjectBlow, landed: &mut BlowLanded) -> bool {
        let left = self.with_object_mut(r, |o| match &mut o.kind {
            ObjectKind::Tree(tree) => {
                tree.damage -= blow.tree_damage;
                Some(tree.damage)
            }
            _ => None,
        });
        let Some(Some(damage)) = left else { return false };
        if player {
            landed.sounds.extend(blow.tree_sound.clone().map(|name| (name, surface::TREE)));
        } else {
            self.engine.play_sound(t.id, "ChopTree", Some(r));
        }
        self.engine.add_world_sound(WorldSoundRequest {
            source: None,
            x: r.x,
            y: r.y,
            z: r.z,
            radius: 20,
            volume: 20,
            stress_humans: false,
            zombie_ignore_dist: 4.0,
            stress_mod: 15.0,
        });
        self.shake_tree(r);
        if damage <= 0 {
            self.fell_tree(r, true);
        }
        true
    }
}

/// Whether two straight ways cross or touch.
fn segments_meet(a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)) -> bool {
    let turn = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let apart = |u: f32, v: f32| u > 0.0 && v > 0.0 || u < 0.0 && v < 0.0;
    !apart(turn(a, b, c), turn(a, b, d)) && !apart(turn(c, d, a), turn(c, d, b))
}
