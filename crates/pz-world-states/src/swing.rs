//! A melee weapon swung at what is not a character: the door, the window,
//! the barricade, the wall somebody built or the tree in front.
//!
//! What stands in the way of a swing and what each hit costs follows the
//! weapon's `DoorDamage` and `TreeDamage`; what a felled tree leaves is its
//! `logYield` in logs, with a branch or twigs now and then.

use pz_characters::character::state::cx::{BlowLanded, ObjectBlow, WindowAhead};
use pz_pathfind::mover::ObjectRef;
use pz_world::objects::ObjectKind;
use pz_world::IsoObject;

use super::{StatesWorldAdapter, Thumper};

/// Under this share of the way a swing does not lean to that side.
const LEAN: f32 = 0.38;

impl StatesWorldAdapter<'_> {
    /// The blow of `t`, who looks along `(fx, fy)`.
    pub fn blow_ahead(&mut self, t: &Thumper, (fx, fy): (f32, f32), player: bool, blow: &ObjectBlow) -> BlowLanded {
        let Some((x, y, z)) = t.current_square else { return BlowLanded::Nothing };
        let len = (fx * fx + fy * fy).sqrt().max(1e-6);
        let side = |v: f32| if v.abs() / len > LEAN { v.signum() as i32 } else { 0 };
        let (dx, dy) = (side(fx), side(fy));
        // The edges the swing crosses: the north or west edge of a square.
        let mut edges = Vec::new();
        match dy {
            -1 => edges.push(((x, y, z), true)),
            1 => edges.push(((x, y + 1, z), true)),
            _ => {}
        }
        match dx {
            -1 => edges.push(((x, y, z), false)),
            1 => edges.push(((x + 1, y, z), false)),
            _ => {}
        }
        // The nearer to where one looks, the sooner.
        if fx.abs() > fy.abs() {
            edges.reverse();
        }
        for (sq, north) in edges {
            for r in self.objects_where(sq, |o| edge_of(o) == Some(north)) {
                if self.blow_on(r, t, player, blow) {
                    return BlowLanded::Thumpable;
                }
            }
        }
        let ahead = (x + dx, y + dy, z);
        for sq in [ahead, (x, y, z)] {
            if let Some(&r) = self.objects_where(sq, |o| matches!(o.kind, ObjectKind::Tree(_))).first() {
                return if self.blow_on_tree(r, t, blow) { BlowLanded::Tree } else { BlowLanded::Nothing };
            }
        }
        for r in self.objects_where(ahead, |o| matches!(&o.kind, ObjectKind::Thumpable(b) if b.block_all_the_square)) {
            if self.blow_on(r, t, player, blow) {
                return BlowLanded::Thumpable;
            }
        }
        BlowLanded::Nothing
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
        let boards = [false, true].into_iter().filter_map(|side| self.barricade_of(r, side));
        for board in boards {
            let Some(o) = self.object_ref(board) else { continue };
            let stops = matches!(&o.borrow().kind, ObjectKind::Barricade(b) if !b.is_destroyed() && (b.is_block_vision() || !pierces));
            if stops {
                return WindowAhead::Boarded;
            }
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
    /// something built. `false` when nothing of it can be hit.
    pub fn blow_on(&mut self, r: ObjectRef, t: &Thumper, player: bool, blow: &ObjectBlow) -> bool {
        let Some(target) = self.thumpable_for(r, Some(t)) else { return false };
        let Some(object) = self.object_ref(target) else { return false };
        enum What {
            Barricade { metal: bool },
            Window,
            Solid,
        }
        let what = match &object.borrow().kind {
            ObjectKind::Barricade(b) if b.is_destroyed() => return false,
            ObjectKind::Barricade(b) => What::Barricade { metal: b.metal_health > 0 || b.metal_bar_health > 0 },
            ObjectKind::Window(_) => What::Window,
            ObjectKind::Door(_) | ObjectKind::Thumpable(_) => What::Solid,
            _ => return false,
        };
        self.engine.weapon_hit_thumpable(t.id, target);
        match what {
            What::Barricade { metal } => self.barricade_blow(target, t, metal, (blow.door_damage * 5) as f32),
            What::Window => self.damage_hit_window(target, t, player),
            What::Solid => {
                if let Some(sound) = &blow.door_sound {
                    self.engine.play_sound(t.id, sound, Some(target));
                }
                self.with_object_mut(target, |o| match &mut o.kind {
                    ObjectKind::Door(d) => d.health -= blow.door_damage,
                    ObjectKind::Thumpable(b) => b.health -= blow.door_damage,
                    _ => {}
                });
                self.weapon_hit_sound(t.id, target);
                self.hit_door_effect(target);
                // Broken, it falls as it does under the zombies' blows.
                let mut out = None;
                self.thump_object(target, &Thumper { zombie: false, ..*t }, &mut out);
            }
        }
        true
    }

    /// `IsoTree.WeaponHit(owner, weapon)`.
    pub fn blow_on_tree(&mut self, r: ObjectRef, t: &Thumper, blow: &ObjectBlow) -> bool {
        if blow.tree_damage <= 0 {
            return false;
        }
        let left = self.with_object_mut(r, |o| match &mut o.kind {
            ObjectKind::Tree(tree) => {
                tree.damage -= blow.tree_damage;
                Some((tree.damage, tree.log_yield))
            }
            _ => None,
        });
        let Some(Some((damage, logs))) = left else { return false };
        self.engine.play_sound(t.id, "ChopTree", Some(r));
        self.weapon_hit_sound(t.id, r);
        if damage <= 0 {
            self.engine.play_world_sound("FallingTree", (r.x, r.y, r.z));
            self.remove_object(r, false);
            let square = (r.x, r.y, r.z);
            for _ in 0..logs {
                self.drop_new_item(square, "Base.Log", 0.0, 0.0, None);
                if self.engine.rand().next(4) == 0 {
                    self.drop_new_item(square, "Base.TreeBranch2", 0.0, 0.0, None);
                }
                if self.engine.rand().next(4) == 0 {
                    self.drop_new_item(square, "Base.Twigs", 0.0, 0.0, None);
                }
            }
            self.engine.on_container_update();
        }
        true
    }
}

/// Whether the object stands on the north edge of its square (`Some(true)`)
/// or on the west one.
fn edge_of(o: &IsoObject) -> Option<bool> {
    match &o.kind {
        ObjectKind::Door(d) => Some(d.north),
        ObjectKind::Window(w) => Some(w.north),
        ObjectKind::WindowFrame { north } => Some(*north),
        ObjectKind::Thumpable(b) if !b.block_all_the_square && !b.is_floor && !b.is_stairs => Some(b.north),
        _ => None,
    }
}
