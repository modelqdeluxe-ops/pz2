//! What the animals read of the loaded cell and do to it. The things only an
//! animal knows (its feed, its hutch, the zones of the farm) are
//! `pz_animals::AnimalWorld`, which the owner of the animals makes over
//! [`AnimalSurroundings`].

use std::any::Any;

use pz_pathfind::mover::ObjectRef;
use pz_world::objects::ObjectKind;
use pz_world::{IsoCell, IsoMetaGrid, IsoSpriteManager};

use crate::{StatesWorldAdapter, Thumper};

/// The world around an animal while it is updating.
pub struct AnimalSurroundings<'a> {
    pub cell: &'a mut IsoCell,
    pub meta: &'a IsoMetaGrid,
    pub sprites: &'a mut IsoSpriteManager,
    /// The other characters (the owner's `CharacterList<I>`).
    pub characters: Option<&'a mut dyn Any>,
    /// The animal, as it was when its update began.
    pub actor: Option<Thumper>,
}

type Pos = (i32, i32, i32);

impl StatesWorldAdapter<'_> {
    /// `square.isFree(false)`, whoever stands on it.
    pub(crate) fn free_ignoring_characters(&self, sq: Pos) -> bool {
        self.at(sq).is_some_and(|s| self.env().is_free(&s.borrow()))
    }

    pub(crate) fn blocked_between(&self, a: Pos, b: Pos) -> bool {
        let (Some(a), Some(b)) = (self.at(a), self.at(b)) else { return false };
        let (a, b) = (a.borrow(), b.borrow());
        self.env().is_blocked_to(&a, Some(&b))
    }

    pub(crate) fn has_window_to(&self, a: Pos, b: Pos) -> bool {
        let (Some(a), Some(b)) = (self.at(a), self.at(b)) else { return false };
        let (a, b) = (a.borrow(), b.borrow());
        a.is_window_to(Some(&b), self.sprites, self.cell)
    }

    pub(crate) fn wall_between(&self, a: Pos, b: Pos) -> bool {
        let (Some(a), Some(b)) = (self.at(a), self.at(b)) else { return false };
        let (a, b) = (a.borrow(), b.borrow());
        a.is_wall_to(Some(&b), self.sprites, self.cell)
    }

    pub(crate) fn door_shut_between(&self, a: Pos, b: Pos) -> bool {
        let (Some(a), Some(b)) = (self.at(a), self.at(b)) else { return false };
        let (a, b) = (a.borrow(), b.borrow());
        let env = self.env();
        a.is_door_blocked_to(Some(&b), &env, &env.hooks())
    }

    /// `a.getTransparentWallTo(b) != null`: between two corners, through
    /// one of the squares that touch both.
    pub(crate) fn spear_wall_between(&self, a: Pos, b: Pos) -> bool {
        if a == b || !self.wall_between(a, b) {
            return false;
        }
        let tables = &self.sprites.tables;
        let flags = &tables.flag;
        let Some(spear_only) = tables.flag_from_string("SpearOnlyAttackThrough") else { return false };
        // The wall between them belongs to the one further on.
        let through = |sq: Pos, window| {
            self.at(sq).is_some_and(|s| {
                let s = s.borrow();
                s.has(spear_only) && !s.has(window)
            })
        };
        if a.0 != b.0 && through(if b.0 > a.0 { b } else { a }, flags.WindowW)
            || a.1 != b.1 && through(if b.1 > a.1 { b } else { a }, flags.WindowN)
        {
            return true;
        }
        a.0 != b.0
            && a.1 != b.1
            && [a, b].iter().any(|&from| {
                [(b.0, a.1, a.2), (a.0, b.1, a.2)].iter().any(|&corner| self.spear_wall_between(from, corner))
            })
    }

    pub(crate) fn has_roof(&self, sq: Pos) -> bool {
        self.at(sq).is_some_and(|s| s.borrow().have_roof)
    }

    pub(crate) fn has_solid_trans(&self, sq: Pos) -> bool {
        let flag = self.sprites.tables.flag.solidtrans;
        self.at(sq).is_some_and(|s| s.borrow().has(flag))
    }

    /// An animal that follows a trail walks off the loaded map: true when
    /// the owner took it out of the world.
    pub(crate) fn animal_leaves_map(&mut self, chr: i32, x: i32, y: i32) -> bool {
        !self.cell.chunks.contains_key(&(x.div_euclid(8), y.div_euclid(8))) && self.engine.animal_left_map(chr)
    }

    /// `IsoThumpable.animalHit(animal)`: the thing loses what the animal's
    /// strength takes from it. Whether it gave way, and whether it is a
    /// door that stands open.
    pub(crate) fn animal_hits_thumpable(&mut self, r: ObjectRef, animal: i32) -> (bool, bool) {
        let Some(object) = self.object_ref(r) else { return (false, false) };
        let (health, open) = {
            let mut object = object.borrow_mut();
            let ObjectKind::Thumpable(t) = &mut object.kind else { return (false, false) };
            t.health -= self.engine.animal_thump_strength(animal);
            (t.health, t.is_door && t.open)
        };
        self.engine.play_sound(animal, "ZombieThumpGeneric", Some(r));
        if health <= 0 {
            self.destroy_from_outside(r);
            return (true, false);
        }
        (false, open)
    }

    /// `obj.Damage(damage)` of what an animal throws itself at.
    pub(crate) fn animal_damages(&mut self, r: ObjectRef, damage: f32) {
        let damage = damage as i32;
        let Some(object) = self.object_ref(r) else { return };
        let health = {
            let mut object = object.borrow_mut();
            match &mut object.kind {
                ObjectKind::Door(d) => {
                    d.health -= damage;
                    d.health
                }
                ObjectKind::Thumpable(t) => {
                    t.health -= damage;
                    t.health
                }
                _ => {
                    let left = self.runtime.object_damage.entry(r).or_insert(100);
                    *left -= damage;
                    (*left).max(1)
                }
            }
        };
        if health <= 0 {
            self.destroy_from_outside(r);
        }
    }

    /// The vehicle runs into the animal: whether it touches it, and the blow
    /// (one that is falling gets no other).
    pub(crate) fn vehicle_hits<I: 'static>(
        &self,
        vehicle: i16,
        animal: &pz_characters::character::GameCharacter<I>,
        falling: bool,
    ) -> Option<(bool, Option<pz_vehicles::contact::CharacterHit>)> {
        let v = pz_vehicles::manager::vehicle_by_id(vehicle)?;
        if !v.should_collide_with_characters() {
            return None;
        }
        let c = &animal.vars;
        let dist = ((c.x - v.x()).powi(2) + (c.y - v.y()).powi(2)).sqrt();
        v.test_collision_with_character(c.next_x, c.next_y, dist, 0.3)?;
        if falling {
            return Some((true, None));
        }
        let weight = animal.animal_fields().map_or(50.0, |f| f.animal.data.weight);
        Some((true, v.hit_animal(animal.id, (c.x, c.y), weight)))
    }
}
