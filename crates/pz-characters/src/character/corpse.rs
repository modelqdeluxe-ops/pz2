//! `new IsoDeadBody(chr)`: the character's side of `becomeCorpse()`.

use pz_inventory::shared::SharedContainer;
use pz_inventory::visual::human::HumanVisualOwner;
use pz_world::save::visual::{CorpseVisual, DeadBodyRef, HumanVisual, IsoDeadBody, MovingBase, SurvivorDesc};
use std::rc::Rc;

use super::items::blood_part;
use super::GameCharacter;
use crate::survivor::CharacterGender;
use pz_scripts::{ScriptError, ScriptResult};

/// `ObjectIDManager.ObjectIDType.DeadBody`'s type index.
pub(super) const DEAD_BODY_ID_TYPE: i8 = 4;

/// What a zombie that is only a body being carried has of it: the corpse
/// itself, which goes back to the ground as it was, and the container it is
/// being thrown into.
#[derive(Clone, Debug, Default)]
pub struct Carried {
    pub body: Option<DeadBodyRef>,
    pub into: Option<pz_inventory::shared::ContainerRef>,
    /// Where the one who threw it was looking.
    pub thrown_from: Option<f32>,
}

impl PartialEq for Carried {
    fn eq(&self, other: &Self) -> bool {
        fn same<T: ?Sized>(a: &Option<Rc<T>>, b: &Option<Rc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        same(&self.body, &other.body) && same(&self.into, &other.into) && self.thrown_from == other.thrown_from
    }
}

impl<I: 'static> GameCharacter<I> {
    /// The corpse gets up, or is picked up: this new zombie takes its place,
    /// its look, its clothes and what it carries. The inventory is the
    /// corpse's own.
    pub fn rise_from_dead_body(&mut self, body: &DeadBodyRef) -> ScriptResult {
        let mut corpse = body.try_borrow_mut().map_err(|_| ScriptError::new("IsoDeadBody is borrowed"))?;
        let corpse = &mut *corpse;
        let inventory = corpse.runtime_container();
        self.set_female_etc(corpse.female);
        self.put_at(corpse.base.x, corpse.base.y, corpse.base.z);
        let (sin, cos) = corpse.angle.sin_cos();
        self.set_forward_direction(cos, sin);
        self.vars.crawling = corpse.crawling;
        self.vars.on_floor = true;
        self.environment.fall_on_front = corpse.fall_on_front;
        if let CorpseVisual::Human(visual) = &corpse.visual {
            self.human_visual = Some((**visual).clone());
        }
        if let (Some(mine), Some(its)) = (&self.descriptor, &corpse.desc) {
            let mut mine = mine.borrow_mut();
            let text = |s: &String| (!s.is_empty()).then(|| s.clone());
            mine.id = its.id;
            mine.forename = text(&its.forename);
            mine.surname = text(&its.surname);
            mine.torso = text(&its.torso);
            mine.extra.clone_from(&its.extra);
            if !its.voice_prefix.is_empty() {
                mine.voice_prefix = Some(its.voice_prefix.clone());
            }
            (mine.voice_pitch, mine.voice_type) = (its.voice_pitch, its.voice_type);
        }
        let z = &mut self.zombie;
        z.persistent_outfit_id = corpse.persistent_outfit_id;
        z.fake_dead = corpse.fake_dead;
        z.reanimated_player = !corpse.was_zombie;
        // It is dressed, and what it carries was settled when it died.
        z.was_fake_dead = true;
        z.dress_in_random_outfit = false;
        z.persistent_outfit_init = true;
        z.do_dirt_blood_etc = false;
        z.outfit_name = self.human_visual.as_ref().and_then(|v| v.outfit.clone());
        z.item_visuals.clear();
        z.attached_items.clear();
        let Some(runtime) = corpse.runtime.as_ref() else { return Ok(()) };
        let items = |list: &[(String, Option<pz_inventory::shared::ItemRef>)]| -> Vec<(String, pz_inventory::shared::ItemRef)> {
            list.iter().filter_map(|(at, item)| Some((at.clone(), item.clone()?))).collect()
        };
        for (location, item) in items(&runtime.worn) {
            let item = item.try_borrow().map_err(|_| ScriptError::new("a worn item is borrowed"))?;
            z.item_visuals.extend(item.visual.clone());
            let Some(worn) = self.items.worn_items.as_mut() else { continue };
            let known = worn.body_location_group().borrow().all_locations().iter().find_map(|l| {
                l.borrow().id.clone().filter(|id| id.location.id() == location)
            });
            if known.is_some() {
                worn.set_item(known, Some(item.id))?;
            }
        }
        for (location, item) in items(&runtime.attached) {
            let item = item.try_borrow().map_err(|_| ScriptError::new("an attached item is borrowed"))?;
            z.attached_items.push((location, item.clone()));
        }
        if let Some(inventory) = inventory {
            self.items.inventory = inventory;
        }
        Ok(())
    }

    /// Whether this is only a body someone carries.
    pub fn is_carried_body(&self) -> bool {
        self.zombie.carried.body.is_some()
    }

    /// The corpse someone carries, put where and how it is now.
    pub fn carried_corpse(&self) -> Option<DeadBodyRef> {
        let body = self.zombie.carried.body.clone()?;
        if let Ok(mut corpse) = body.try_borrow_mut() {
            (corpse.base.x, corpse.base.y, corpse.base.z) = (self.vars.x, self.vars.y, self.vars.z);
            corpse.base.dir = self.vars.dir as i32;
            corpse.angle = self.anim_angle_radians();
            corpse.fall_on_front = self.environment.fall_on_front;
            // It lies as it was left, not as it fell.
            corpse.killed_by_fall = false;
            corpse.ragdoll = None;
        }
        Some(body)
    }

    /// The end of being carried: the corpse, where and how it lies now. The
    /// character is left with nothing.
    pub fn lie_down_again(&mut self) -> Option<DeadBodyRef> {
        let body = self.carried_corpse()?;
        self.zombie.carried.body = None;
        self.zombie.carried.into = None;
        self.vars.died_body = true;
        self.items.inventory = SharedContainer { explored: true, ..Default::default() }.into_ref();
        if let Some(w) = self.items.worn_items.as_mut() {
            w.clear();
        }
        self.zombie.attached_items.clear();
        Some(body)
    }

    /// The `IsoDeadBody(chr, false)` constructor for a zombie, a player or
    /// an animal (`animal_dead_body`):
    /// the corpse takes the character's position, look, inventory and worn
    /// items, and the character is left a new empty inventory.
    /// `death_time` is `GameTime.getWorldAgeHours()`.
    ///
    /// `place` puts the corpse on its square (`getStaticMovingObjects().add`,
    /// which the original does before it takes the inventory) and returns
    /// whether it is there. The character keeps its inventory and worn items
    /// when the corpse cannot be made or placed; the result is whether the
    /// corpse was placed.
    ///
    /// The square, the world registries and the Lua events are the
    /// caller's part. Not ported: the ragdoll pose (`diedBoneTransforms`),
    /// the eating zombies, the shadow, the speech fields, `StartFire` for a
    /// burning character, a player's `removeSaveFile` and `deathFinished`,
    /// and the `ObjectIDManager` id (the id is left unset).
    pub fn become_dead_body(
        &mut self,
        death_time: f32,
        place: impl FnOnce(IsoDeadBody) -> bool,
    ) -> ScriptResult<bool> {
        if self.is_animal() {
            let placed = place(self.animal_dead_body(death_time)?);
            self.vars.died_body |= placed;
            return Ok(placed);
        }
        if self.items.primary_hand_item.is_some() || self.items.secondary_hand_item.is_some() {
            // `die()` drops the hand items before `becomeCorpse()`.
            return Err(ScriptError::new("unsupported: IsoGameCharacter.dropHeldItems"));
        }
        let zombie = self.is_zombie();
        let mut fall_on_front = self.environment.fall_on_front;
        let mut crawling = false;
        if zombie && self.vars.crawling {
            if !self.zombie.reanimate {
                fall_on_front = true;
            }
            crawling = true;
        }
        let female = HumanVisualOwner::is_female(self);
        let (fake_dead, was_skeleton) = if zombie {
            (self.zombie.fake_dead, HumanVisualOwner::is_skeleton(self))
        } else {
            (false, false)
        };
        // `desc = new SurvivorDesc(chr.getDescriptor())`, for a zombie with
        // a descriptor and for any other character. A player's copy then
        // gets the `FemaleZombie` voice prefix after `VoiceFemale`, else
        // `MaleZombie`.
        let player = self.is_player();
        let desc = self.descriptor.as_ref().map(|d| {
            let d = d.borrow();
            let mut voice_prefix = d.voice_prefix.clone().unwrap_or_default();
            if player {
                voice_prefix = if voice_prefix == "VoiceFemale" { "FemaleZombie" } else { "MaleZombie" }.into();
            }
            SurvivorDesc {
                id: d.id,
                forename: d.forename.clone().unwrap_or_default(),
                surname: d.surname.clone().unwrap_or_default(),
                torso: d.torso.clone().unwrap_or_default(),
                female: d.character_gender == CharacterGender::Female,
                profession: d.character_profession.as_ref().map(|p| p.location.id()).unwrap_or_default(),
                extra: d.extra.clone(),
                xp_boosts: d.xp_boost_map.clone(),
                voice_prefix,
                voice_pitch: d.voice_pitch,
                voice_type: d.voice_type,
            }
        });
        let visual = self.human_visual.clone().unwrap_or_else(|| HumanVisual::new(blood_part::MAX));
        let zombie_rot_stage_at_death = i32::from(visual.zombie_rot_stage);
        // `setContainer(chr.getInventory())`, `setWornItems(chr.getWornItems())`:
        // worn items are saved as their index in the container.
        let mut container = self.items.inventory.borrow().to_container();
        let worn_items = self
            .items
            .worn_items
            .as_ref()
            .map(|w| {
                w.items()
                    .iter()
                    .filter_map(|worn| {
                        let location = worn.location.as_ref()?.location.id();
                        let index = container.items.iter().position(|i| i.id() == worn.item)?;
                        Some((location, index as i16))
                    })
                    .collect()
            })
            .unwrap_or_default();
        // `IsoDeadBody.setContainer`: the corpse's type and capacity (the
        // parent and `sourceGrid` are its Lua object's, see `bind_dead_body`).
        container.kind = Some(if female { "inventoryfemale" } else { "inventorymale" }.into());
        container.capacity = 12;
        // `setExplored(chr instanceof IsoPlayer || reanimated player)`, then
        // `setExplored(true)` once the character has left the world.
        container.explored = true;
        let body = IsoDeadBody {
            base: MovingBase {
                // `chr.offsetX`/`offsetY`: 0 for a character.
                offset_x: 0.0,
                offset_y: 0.0,
                x: self.vars.x,
                y: self.vars.y,
                z: if self.vars.z < -32.0 { 0.0 } else { self.vars.z },
                dir: self.vars.dir as i32,
                mod_data: self.saved_mod_data()?,
            },
            female,
            was_zombie: zombie,
            animal: None,
            object_id: (-1, DEAD_BODY_ID_TYPE),
            persistent_outfit_id: if zombie { self.zombie.persistent_outfit_id } else { 0 },
            desc,
            visual: CorpseVisual::Human(Box::new(visual)),
            container: Some(container),
            worn_items,
            // TODO(port): `setAttachedItems(chr.getAttachedItems())`; the
            // attached items are in the container after `DoZombieInventory`.
            attached_items: Vec::new(),
            death_time,
            reanimate_time: -1.0,
            fall_on_front,
            killed_by_fall: self.killed_by_fall,
            was_skeleton,
            angle: self.anim_angle_radians(),
            zombie_rot_stage_at_death,
            animal_rot_stage_at_death: 0,
            rotten_texture: String::new(),
            skel_inv_icon: String::new(),
            crawling,
            fake_dead,
            ragdoll: None,
            burn_timer: 0.0,
            runtime_mod_data: None,
            runtime: None,
        };
        if !place(body) {
            return Ok(false);
        }
        self.vars.died_body = true;
        // `chr.setInventory(new ItemContainer())`, `clearWornItems()`,
        // `clearAttachedItems()`.
        self.items.inventory = SharedContainer { explored: true, ..Default::default() }.into_ref();
        if let Some(w) = self.items.worn_items.as_mut() {
            w.clear();
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "corpse_tests.rs"]
mod tests;
