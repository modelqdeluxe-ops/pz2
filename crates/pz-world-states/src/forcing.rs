//! What a crowbar does to a door or a window that holds
//! (`failForceOpen`, `forceStruggleEffects`, `forceStruggleDamage`).

use pz_pathfind::mover::ObjectRef;
use pz_world::objects::ObjectKind;

use crate::broken_fences::fence_break_sound;
use crate::{StatesWorldAdapter, Thumper};

impl StatesWorldAdapter<'_> {
    /// `failForceOpen(chr)`: the lock of a window takes the pane with it; a
    /// door takes the blow of the tool.
    pub fn force_fails(&mut self, r: ObjectRef, t: &Thumper, door_damage: i32) {
        let Some(object) = self.object_ref(r) else { return };
        let (sound, amount) = {
            let o = object.borrow();
            match &o.kind {
                ObjectKind::Window(w) => ("BreakLockOnWindow".to_string(), w.health),
                ObjectKind::Door(_) => (format!("{}Break", self.sound_prefix(&o)), door_damage),
                ObjectKind::Thumpable(_) => (fence_break_sound(&o, self.sprites), door_damage),
                _ => return,
            }
        };
        self.engine.play_sound(t.id, &sound, Some(r));
        self.force_damage(r, t, amount);
    }

    /// `forceStruggleEffects(chr)`.
    pub fn force_struggle(&mut self, r: ObjectRef, t: &Thumper) {
        let Some(object) = self.object_ref(r) else { return };
        self.hit_door_effect(r);
        let sound = {
            let o = object.borrow();
            match &o.kind {
                ObjectKind::Window(_) => "WindowIsLocked",
                _ if self.env().obj_has_prop(&o, "GarageDoor") => "GarageDoorLocked",
                _ => "DoorIsLocked",
            }
        };
        self.engine.play_sound(t.id, sound, None);
    }

    /// Damage from forcing; what it breaks falls.
    pub fn force_damage(&mut self, r: ObjectRef, t: &Thumper, amount: i32) {
        if self.settings.tutorial {
            return;
        }
        let left = self.with_object_mut(r, |o| match &mut o.kind {
            ObjectKind::Door(d) => {
                d.health -= amount;
                Some(d.health)
            }
            ObjectKind::Thumpable(b) => {
                b.health -= if b.is_thumpable { amount } else { 0 };
                Some(b.health)
            }
            _ => None,
        });
        match left {
            Some(Some(health)) if health <= 0 => self.destroy_from_outside(r),
            Some(Some(_)) => {}
            _ => self.window_damage(r, amount, t),
        }
    }
}
