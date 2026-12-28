//! What somebody who stands still does now and then: shiver, yawn, hold
//! where it hurts (`IsoPlayer.onIdlePerformFidgets`). The animation is
//! chosen by the variable `Ext`.

use super::super::body_part::next_bool;
use super::super::combat::WeaponType;
use super::super::{GameCharacter, SimContext};
use pz_scripts::ScriptManager;

/// Two places that hurt alike, by `BodyPartType`, and what they do.
struct Sore {
    parts: &'static [usize],
    /// Said of the blood that runs there, and with how many forms.
    wipe: Option<(&'static str, i32)>,
    pain: (&'static str, i32),
    /// Not while sitting on the ground.
    on_foot: bool,
}

const SORE: [Sore; 8] = [
    Sore { parts: &[8, 9], wipe: Some(("WipeHead", 1)), pain: ("PainHead", 2), on_foot: false },
    Sore { parts: &[4, 2], wipe: Some(("WipeArmL", 1)), pain: ("PainArmL", 1), on_foot: false },
    Sore { parts: &[5, 3], wipe: Some(("WipeArmR", 1)), pain: ("PainArmR", 1), on_foot: false },
    Sore { parts: &[0], wipe: None, pain: ("PainHandL", 1), on_foot: false },
    Sore { parts: &[1], wipe: None, pain: ("PainHandR", 1), on_foot: false },
    Sore { parts: &[11, 13], wipe: Some(("WipeLegL", 1)), pain: ("PainLegL", 1), on_foot: true },
    Sore { parts: &[12, 14], wipe: Some(("WipeLegR", 1)), pain: ("PainLegR", 1), on_foot: true },
    Sore { parts: &[6, 7], wipe: Some(("WipeTorso", 2)), pain: ("PainTorso", 1), on_foot: false },
];

impl<I: 'static> GameCharacter<I> {
    pub(crate) fn perform_fidget(&mut self, sm: &ScriptManager, ctx: &dyn SimContext) {
        let what = self.choose_fidget(sm, ctx);
        self.set_var_str("Ext", &what);
    }

    fn choose_fidget(&self, sm: &ScriptManager, ctx: &dyn SimContext) -> String {
        let feels = |moodle: &str| self.moodles.moodle_level_of(sm, moodle).unwrap_or(0);
        let one_in = |n: i32| next_bool(ctx, n);
        let any = |name: &str, forms: i32| if forms > 1 { format!("{name}{}", ctx.rand_next(forms) + 1) } else { name.to_string() };
        if feels("HYPOTHERMIA") > 0 && one_in(7) {
            return "Shiver".into();
        }
        if feels("HYPERTHERMIA") > 0 && one_in(7) {
            return "WipeBrow".into();
        }
        if feels("SICK") > 0 && one_in(7) {
            return if one_in(4) { "Cough".into() } else { any("PainStomach", 2) };
        }
        if feels("ENDURANCE") > 2 && one_in(10) {
            return if one_in(5) && !self.sit_on_ground { "BentDouble" } else { "WipeBrow" }.into();
        }
        if feels("TIRED") > 2 && one_in(10) {
            return if one_in(7) {
                "TiredStretch"
            } else if one_in(7) {
                "Sway"
            } else {
                "Yawn"
            }
            .into();
        }
        for sore in &SORE {
            let parts = || sore.parts.iter().filter_map(|i| self.body_damage.body_part(*i));
            if sore.on_foot && self.sit_on_ground || !parts().any(|p| p.has_injury()) || !one_in(7) {
                continue;
            }
            let bleeds = parts().any(|p| p.bleeding);
            return match sore.wipe {
                Some((wipe, forms)) if bleeds && one_in(2) => any(wipe, forms),
                _ => any(sore.pain.0, sore.pain.1),
            };
        }
        if self.weapon_type_of(sm) == WeaponType::Unarmed {
            for habit in ["ChewNails", "ShiftWeight", "PullAtColar", "BridgeNose"] {
                if one_in(10) {
                    return habit.into();
                }
            }
        }
        (ctx.rand_next(5) + 1).to_string()
    }
}
