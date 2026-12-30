//! The body of those who play on other computers: what a doctor looks at,
//! and what they do about it.

use std::time::{Duration, Instant};

use pz_characters::character::body_part::BodyPart;
use pz_lua_api::bind_character_sim::LuaGameCharacterRef;
use pz_lua_api::bind_players::{self, SEATS};
use pz_lua_api::shared_world::healing::Medical;

use super::wire::Wire;

macro_rules! wounds {
    ($(#[$doc:meta])* $name:ident { $($field:ident: $t:ty,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name { $($field: $t,)* }

        impl $name {
            pub fn of(part: &BodyPart) -> Self {
                Self { $($field: part.$field.clone(),)* }
            }

            pub fn becomes(&self, part: &mut BodyPart) {
                $(part.$field.clone_from(&self.$field);)*
            }
        }

        impl Wire for $name {
            fn put(&self, out: &mut Vec<u8>) {
                $(self.$field.put(out);)*
            }
            fn get(from: &mut &[u8]) -> Option<Self> {
                Some(Self { $($field: Wire::get(from)?,)* })
            }
        }
    };
}

wounds! {
    /// What a treatment can change of a part of the body.
    Treatment {
        bandaged: bool,
        bandage_life: f32,
        bandage_type: Option<String>,
        alcoholic_bandage: bool,
        bleeding: bool,
        is_bleeding_stemmed: bool,
        is_cauterized: bool,
        bleeding_time: f32,
        stitched: bool,
        stitch_time: f32,
        deep_wounded: bool,
        deep_wound_time: f32,
        have_glass: bool,
        have_bullet: bool,
        infected_wound: bool,
        wound_infection_level: f32,
        alcohol_level: f32,
        additional_pain: f32,
        get_bandage_xp: bool,
        get_stitch_xp: bool,
        get_splint_xp: bool,
        fracture_time: f32,
        splint: bool,
        splint_factor: f32,
        splint_item: Option<String>,
        burn_time: f32,
        need_burn_wash: bool,
        last_time_burn_wash: f32,
        plantain_factor: f32,
        comfrey_factor: f32,
        garlic_factor: f32,
    }
}

wounds! {
    /// And the wound itself.
    Wound {
        health: f32,
        bitten: bool,
        bite_time: f32,
        scratched: bool,
        scratch_time: f32,
        cut: bool,
        cut_time: f32,
        is_infected: bool,
        is_fake_infected: bool,
        stiffness: f32,
        wetness: f32,
    }
}

/// A whole body, and how much it hurts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
    parts: Vec<(Wound, Treatment)>,
    pain: i32,
}

impl Wire for Body {
    fn put(&self, out: &mut Vec<u8>) {
        self.parts.put(out);
        self.pain.put(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        Some(Self { parts: Wire::get(from)?, pain: Wire::get(from)? })
    }
}

impl Wire for Medical {
    fn put(&self, out: &mut Vec<u8>) {
        (match self {
            Medical::Asks => 0u8,
            Medical::Yes => 1,
            Medical::No => 2,
        })
        .put(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        [Medical::Asks, Medical::Yes, Medical::No].get(usize::from(u8::get(from)?)).copied()
    }
}

impl Body {
    pub fn of(chr: &LuaGameCharacterRef) -> Option<Self> {
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let c = chr.try_borrow().ok()?;
        let parts = c.body_damage.parts.iter().map(|p| (Wound::of(p), Treatment::of(p))).collect();
        Some(Self { parts, pain: c.moodles.moodle_level_of(&sm, "PAIN").unwrap_or(0) })
    }

    pub fn becomes(&self, chr: &LuaGameCharacterRef) {
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let Ok(mut c) = chr.try_borrow_mut() else { return };
        for (part, (wound, treatment)) in c.body_damage.parts.iter_mut().zip(&self.parts) {
            wound.becomes(part);
            treatment.becomes(part);
        }
        c.moodles.set_level(&sm, "PAIN", self.pain);
    }
}

pub fn treatment_of(chr: &LuaGameCharacterRef, part: usize) -> Option<Treatment> {
    chr.try_borrow().ok()?.body_damage.parts.get(part).map(Treatment::of)
}

/// Somebody has treated our `part`.
pub fn is_treated(chr: &LuaGameCharacterRef, part: usize, treatment: &Treatment) {
    let Ok(mut c) = chr.try_borrow_mut() else { return };
    if let Some(part) = c.body_damage.parts.get_mut(part) {
        treatment.becomes(part);
    }
}

/// How often our body is told to those who are by us, and how near that is.
const AGAIN: Duration = Duration::from_millis(500);
const BY_US: f32 = 4.0;

/// Bodies told and heard.
pub struct Bodies {
    last: Option<Body>,
    told: Option<Instant>,
    /// Whom we have just treated: what they say about before is late.
    treated: [Option<Instant>; SEATS],
}

impl Default for Bodies {
    fn default() -> Self {
        Self { last: None, told: None, treated: [None; SEATS] }
    }
}

impl Bodies {
    /// Our body, when somebody near would see something else in it.
    pub fn news(&mut self) -> Option<Body> {
        if self.told.is_some_and(|t| t.elapsed() < AGAIN) {
            return None;
        }
        self.told = Some(Instant::now());
        let me = bind_players::player(0)?;
        let at = |p: &LuaGameCharacterRef| p.try_borrow().ok().map(|p| (p.vars.x, p.vars.y));
        let (x, y) = at(&me)?;
        let near = |i| bind_players::other(i).and_then(|o| at(&o)).is_some_and(|o| (o.0 - x).hypot(o.1 - y) < BY_US);
        if !(0..SEATS).any(near) {
            return None;
        }
        let now = Body::of(&me)?;
        if self.last.as_ref() == Some(&now) {
            return None;
        }
        self.last = Some(now.clone());
        Some(now)
    }

    pub fn is(&self, place: usize, body: &Body) {
        let late = self.treated.get(place).copied().flatten().is_some_and(|t| t.elapsed() < AGAIN * 2);
        if let Some(chr) = bind_players::other(place).filter(|_| !late) {
            body.becomes(&chr);
        }
    }

    /// We have treated `place`.
    pub fn treats(&mut self, place: usize, part: usize) -> Option<Treatment> {
        *self.treated.get_mut(place)? = Some(Instant::now());
        treatment_of(&bind_players::other(place)?, part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_treatment_travels() {
        let bandage = Treatment { bandaged: true, bandage_life: 7.5, bandage_type: Some("Base.Bandage".into()), ..Default::default() };
        let body = Body { parts: vec![(Wound { health: 88.0, cut: true, ..Default::default() }, bandage)], pain: 2 };
        assert_eq!(Body::from_bytes(&body.to_bytes()), Some(body));
        assert_eq!(Medical::from_bytes(&Medical::No.to_bytes()), Some(Medical::No));
        assert_eq!(Medical::from_bytes(&[9]), None);
    }
}
