//! `AnimalVisual`: the model and the skin an animal, or what is left of it,
//! is drawn with.

use crate::AnimalDefinitions;

fn text(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

/// What `AnimalVisual` looks at to choose a model and a skin.
#[derive(Clone, Copy, Debug, Default)]
pub struct AnimalLook<'a> {
    pub kind: &'a str,
    /// The skin it was born with.
    pub skin: &'a str,
    /// The breed's once it rots.
    pub rotten: &'a str,
    /// `animalRotStage`: 1 rotten, 2 bones with blood, 3 bones.
    pub rot_stage: i8,
    pub corpse: bool,
    pub skeleton: bool,
    /// What the butcher took.
    pub skinned: bool,
    pub headless: bool,
    pub fleece: bool,
}

impl AnimalLook<'_> {
    fn bones(&self) -> bool {
        self.skeleton || self.corpse && self.rot_stage > 1
    }

    /// `AnimalVisual.getModel()`: the model script.
    pub fn model<'d>(&self, def: &'d AnimalDefinitions) -> Option<&'d str> {
        let headless = text(def.body_model_headless_str.as_deref()).filter(|_| self.headless);
        let fleece = text(def.body_model_fleece_str.as_deref()).filter(|_| self.fleece);
        let bones = text(def.body_model_skel_str.as_deref()).filter(|_| self.bones());
        let bones = text(def.body_model_skel_no_head_str.as_deref()).filter(|_| self.bones() && self.headless).or(bones);
        let whole = if self.corpse { fleece.or(headless) } else { headless.or(fleece) };
        bones.or(whole).or(text(def.body_model_str.as_deref()))
    }

    /// `AnimalVisual.getSkinTexture()`; empty for the model's own.
    pub fn skin<'s>(&'s self, def: &'s AnimalDefinitions) -> &'s str {
        let bones = text(def.texture_skeleton.as_deref()).filter(|_| self.bones());
        let own = bones.or(text(Some(self.skin))).unwrap_or("");
        if let Some(skinned) = text(def.texture_skinned.as_deref()).filter(|_| self.skinned && !self.bones()) {
            return skinned;
        }
        match self.rot_stage {
            1 => text(def.texture_rotten.as_deref()).or(text(Some(self.rotten))).filter(|_| !self.bones()),
            2 => text(def.texture_skeleton_bloody.as_deref()),
            3 => text(def.texture_skeleton.as_deref()),
            _ => None,
        }
        .unwrap_or(own)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_butcher_took_and_the_rot_choose_model_and_skin() {
        let own = |s: &str| Some(s.to_string());
        let mut def = AnimalDefinitions::default();
        def.body_model_str = own("Body");
        def.body_model_fleece_str = own("Woolly");
        def.body_model_headless_str = own("NoHead");
        def.body_model_skel_str = own("Bones");
        def.body_model_skel_no_head_str = own("BonesNoHead");
        def.texture_skinned = own("Skinned");
        def.texture_skeleton = own("White");
        def.texture_skeleton_bloody = own("Red");
        let alive = AnimalLook { kind: "test", skin: "Coat", rotten: "Green", rot_stage: -1, ..Default::default() };
        let of = |l: AnimalLook<'_>| (l.model(&def).unwrap().to_string(), l.skin(&def).to_string());
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(of(alive), pair("Body", "Coat"));
        assert_eq!(of(AnimalLook { fleece: true, ..alive }), pair("Woolly", "Coat"));
        assert_eq!(of(AnimalLook { fleece: true, headless: true, ..alive }), pair("NoHead", "Coat"));
        assert_eq!(of(AnimalLook { skinned: true, ..alive }), pair("Body", "Skinned"));
        let corpse = AnimalLook { corpse: true, rot_stage: 0, ..alive };
        assert_eq!(of(AnimalLook { rot_stage: 1, ..corpse }), pair("Body", "Green"));
        assert_eq!(of(AnimalLook { rot_stage: 2, headless: true, ..corpse }), pair("BonesNoHead", "Red"));
        assert_eq!(of(AnimalLook { rot_stage: 3, skinned: true, skeleton: true, ..corpse }), pair("Bones", "White"));
    }
}
