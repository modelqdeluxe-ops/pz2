//! Things in the way of a vehicle: `IsoObject.Collision(vehicle)`,
//! `Hit`, `HitByVehicle` and `GetVehicleSlowFactor`.
//!
//! A tile says what a vehicle does to it: `CarSlowFactor` (0-10, bushes
//! and the like that the vehicle goes through and that slow it down),
//! `HitByCar` (it breaks) from `MinimumCarSpeedDmg` km/h on, and
//! `DamagedSprite` (what is left of it).

use pz_pathfind::mover::ObjectRef;
use pz_world::objects::{IsoObject, ObjectKind};

use crate::collide::{NewRenderEffect, RenderEffectType};
use pz_characters::character::context::WorldSoundRequest;
use crate::StatesWorldAdapter;

/// What grows in the way of a vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plant {
    /// The smallest tree.
    Sapling,
    Tree,
    Bush,
    /// Not even felt.
    Small,
}

/// An object a vehicle can run into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleObstacle {
    pub object: ObjectRef,
    /// Its middle.
    pub at: (f32, f32),
    /// `CarSlowFactor`.
    pub slow: Option<i32>,
    /// `HitByCar`: the speed it breaks from.
    pub breaks_from_kmh: Option<f32>,
    /// While it does not break it stops the vehicle: there is no wall or
    /// fence on its square that already does.
    pub stops: bool,
    pub plant: Option<Plant>,
}

impl VehicleObstacle {
    /// `GetVehicleSlowFactor(vehicle)`: how many squares a second the
    /// vehicle's top speed loses while it is on the object.
    pub fn slow_factor(&self) -> f32 {
        self.slow.map_or(0.0, |f| 33.0 - (10 - f) as f32)
    }
}

/// How a vehicle got at an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleBlow {
    /// It runs into it (`Collision`).
    Contact,
    /// It crashed next to it (`Hit`).
    Crash,
}

/// `short` arithmetic of `IsoObject.damage`.
fn less(damage: i32, amount: f32) -> i32 {
    i32::from((damage as i16).wrapping_sub((f64::from(amount) * 0.1) as i32 as i16))
}

impl StatesWorldAdapter<'_> {
    fn plant(&self, o: &IsoObject) -> Option<Plant> {
        if let ObjectKind::Tree(t) = &o.kind {
            return Some(if t.size == 1 { Plant::Sapling } else { Plant::Tree });
        }
        let sprite = &self.sprites.sprites[o.sprite.tile_projection()?];
        let sheet = sprite.tileset_name.as_deref().unwrap_or("");
        if sheet == "f_bushes_1" || self.env().obj_has_prop(o, "Bush") {
            return Some(Plant::Bush);
        }
        ["d_generic_1", "d_plants_1"].iter().any(|s| s.eq_ignore_ascii_case(sheet)).then_some(Plant::Small)
    }

    /// The objects on a square that a vehicle breaks, is slowed by or
    /// rustles through, into `out`.
    pub fn vehicle_obstacles_on(&self, p: (i32, i32, i32), out: &mut Vec<VehicleObstacle>) {
        let Some(sq) = self.cell.get_grid_square(p.0, p.1, p.2) else { return };
        let sq = sq.borrow();
        let env = self.env();
        let f = &self.sprites.tables.flag;
        let stops = !sq.has(f.collideN) && !sq.has(f.collideW);
        for o in &sq.objects {
            let o = o.borrow();
            if matches!(o.kind, ObjectKind::WorldInventory(_)) {
                continue;
            }
            let slow = env.obj_prop(&o, "CarSlowFactor").and_then(|v| v.trim().parse().ok());
            let breaks_from_kmh = env.obj_has_prop(&o, "HitByCar").then(|| {
                env.obj_prop(&o, "MinimumCarSpeedDmg").and_then(|v| v.trim().parse().ok()).unwrap_or(150.0)
            });
            let plant = self.plant(&o);
            if slow.is_none() && breaks_from_kmh.is_none() && plant.is_none() {
                continue;
            }
            out.push(VehicleObstacle {
                object: ObjectRef { x: p.0, y: p.1, z: p.2, id: o.id },
                at: (p.0 as f32 + 0.5, p.1 as f32 + 0.5),
                slow,
                breaks_from_kmh,
                stops,
                plant,
            });
        }
    }

    /// The things of a square that a crash next to them is felt by, and
    /// from how far (`damageObjects`).
    pub fn crash_targets_on(&self, p: (i32, i32, i32)) -> Vec<(ObjectRef, f32)> {
        let Some(sq) = self.cell.get_grid_square(p.0, p.1, p.2) else { return Vec::new() };
        let sq = sq.borrow();
        let env = self.env();
        let reach = |o: &IsoObject| match o.kind {
            ObjectKind::Tree(_) => Some(2.0),
            ObjectKind::Window(_) => Some(1.0),
            _ => (env.obj_has_prop(o, "HitByCar") || env.obj_has_prop(o, "CarSlowFactor")).then_some(1.0),
        };
        sq.objects
            .iter()
            .filter_map(|o| {
                let o = o.borrow();
                Some((ObjectRef { x: p.0, y: p.1, z: p.2, id: o.id }, reach(&o)?))
            })
            .collect()
    }

    /// The tree a vehicle crashed into shakes (`Hit_Tree_Shudder`).
    pub fn shake_tree(&mut self, r: ObjectRef) {
        if self.object_ref(r).is_some_and(|o| matches!(o.borrow().kind, ObjectKind::Tree(_))) {
            let total_max_time = 45.0 + 15.0 * (self.engine.rand().next(1000) as f32 / 1000.0);
            let kind = RenderEffectType::HitTreeShudder;
            self.engine.set_render_effect(r, NewRenderEffect { kind, total_max_time, is_tree: false, is_big: false });
        }
    }

    /// `HitByVehicle(vehicle, amount)` of a vehicle at `from`, and what
    /// comes after it: the sound it makes, none when it is not there.
    pub fn hit_by_vehicle(&mut self, r: ObjectRef, amount: f32, from: (f32, f32), blow: VehicleBlow) -> Option<&'static str> {
        let owner = self.object_ref(r)?;
        self.engine.add_world_sound(WorldSoundRequest {
            source: None,
            x: r.x,
            y: r.y,
            z: r.z,
            radius: 20,
            volume: 20,
            stress_humans: true,
            zombie_ignore_dist: 4.0,
            stress_mod: 15.0,
        });
        let tree = self.with_object_mut(r, |o| match &mut o.kind {
            // As much as it still stands, whatever hits it.
            ObjectKind::Tree(t) => {
                t.damage = (t.damage as f32 - t.damage as f32 * 0.05) as i32;
                Some(t.damage)
            }
            _ => None,
        });
        if let Some(left) = tree.flatten() {
            if left <= 0 {
                self.fell_tree(r, false);
            }
            return Some("VehicleHitTree");
        }
        let (breaks, broken_look) = {
            let o = owner.borrow();
            (self.env().obj_has_prop(&o, "HitByCar"), self.env().obj_prop(&o, "DamagedSprite").filter(|s| !s.is_empty()))
        };
        let before = self.object_damage(r);
        let mut left = less(before, amount);
        if breaks && left <= 90 && before > 90 {
            if let Some(sprite) = broken_look.and_then(|name| self.sprites.named_map.get(&name).copied()) {
                self.replace_object_sprite_tile(&owner, Some(sprite));
                self.with_object_mut(r, |o| {
                    if let ObjectKind::Thumpable(t) = &mut o.kind {
                        t.block_all_the_square = false;
                    }
                });
                self.cell.recalc_all_with_neighbours(r.x, r.y, r.z, self.meta, self.sprites);
                self.engine.geometry_changed(self.cell, self.meta, self.sprites, (r.x, r.y, r.z));
                left = 50;
            }
        }
        self.runtime.object_damage.insert(r, left);
        let fence = self.breakable(&owner.borrow());
        let bend = self.fence_bend(r);
        let bends = bend.is_some_and(|(stage, more)| stage > 0 || more);
        // A crash bends what can still be bent, a contact what is bent too.
        let bent = match blow {
            VehicleBlow::Contact => bends && fence,
            VehicleBlow::Crash => bend.is_some_and(|(_, more)| more),
        };
        if left <= 40 && self.env().obj_has_prop(&owner.borrow(), "HitByCar") && !fence && !bends {
            self.remove_object(r, false);
        } else if left <= 0 && (fence || bent) {
            let dir = self.break_dir(r, from);
            match bend {
                Some((0, _)) if bent => {
                    self.runtime.object_damage.insert(r, 50);
                    self.bend_fence(r, Some(dir));
                }
                _ if bent => self.smash_fence(r, dir, -1),
                _ => self.destroy_fence(r, dir),
            }
        }
        Some("VehicleHitObject")
    }
}
