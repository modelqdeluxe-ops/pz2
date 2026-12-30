//! The model of a living animal: what `AnimalDefinitions` and the breed say
//! it looks like, on the same animator as everybody else.

use pz_anim::{AdvancedAnimator, AnimationPlayer};
use pz_animals::look::AnimalLook;
use pz_character_model::items::{AttachedModel, HeldItem};
use pz_character_model::model_tree::ModelSlot;
use pz_inventory::visual::human::HumanVisualOwner;
use pz_inventory::shared::ItemRef;
use pz_lua_api::bind_character_sim::LuaGameCharacter;
use pz_scripts::objects::models::ModelScript;
use pz_scripts::{ScriptManager, ScriptType};

use crate::ui_models::{Assets, MeshAnims};

use super::{retire, CharacterModel, EquippedTextures, WorldModels};

/// The files a body model script is made of.
#[derive(Clone, Debug)]
pub(super) struct BodyModel {
    pub(super) name: String,
    pub(super) mesh: String,
    pub(super) skeleton_mesh: String,
    pub(super) shader: String,
    pub(super) texture: String,
    /// `None`: it has no `animationsMesh`.
    pub(super) anims: Option<MeshAnims>,
}

fn text(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

/// The model and the skin on it.
pub(super) fn dressed(
    look: &AnimalLook<'_>,
    def: &pz_animals::AnimalDefinitions,
    sm: &ScriptManager,
) -> Result<(BodyModel, String), String> {
    let name = look.model(def).ok_or_else(|| format!("animal definition '{}' has no body model script", look.kind))?;
    let body = BodyModel::of(name, sm)?;
    let skin = text(Some(look.skin(def))).unwrap_or(&body.texture).to_string();
    Ok((body, skin))
}

impl BodyModel {
    fn of(name: &str, sm: &ScriptManager) -> Result<Self, String> {
        let ms = sm
            .get::<ModelScript>(ScriptType::Model, name)
            .ok_or_else(|| format!("animal model script '{name}' is unavailable"))?;
        let ms = ms.borrow();
        let mesh = text(ms.mesh_name.as_deref())
            .ok_or_else(|| format!("animal model script '{name}' has no mesh"))?
            .to_string();
        let (skeleton_mesh, anims) = match MeshAnims::of_model(name, sm) {
            Some((file, anims)) => (file, Some(anims)),
            None => (mesh.clone(), None),
        };
        Ok(BodyModel {
            name: name.to_string(),
            mesh,
            skeleton_mesh,
            shader: text(ms.shader_name.as_deref()).unwrap_or("animalEffect").to_string(),
            texture: text(ms.texture_name.as_deref()).unwrap_or("").to_string(),
            anims,
        })
    }
}

/// The file of a skin (`Body/` when it has no folder of its own).
pub(super) fn skin_path(skin: &str) -> String {
    if skin.is_empty() || skin.contains('/') {
        skin.to_string()
    } else {
        format!("Body/{skin}")
    }
}

/// `definition.animset`, or the type itself.
pub(super) fn anim_set_name<'a>(def: &'a pz_animals::AnimalDefinitions, animal_type: &'a str) -> &'a str {
    text(def.animset.as_deref()).unwrap_or(animal_type)
}

/// Puts on the animal what hangs from it.
fn hang(slot: &mut ModelSlot, hung: &[(String, ItemRef)], sm: &ScriptManager) -> Result<(), String> {
    if hung.is_empty() {
        return Ok(());
    }
    let group = pz_lua_api::bind_characters::shared_characters()
        .borrow_mut()
        .attached_locations
        .get_group(Some("Animal"))
        .map_err(|e| e.to_string())?;
    let group = group.borrow();
    for (_, item) in hung {
        pz_inventory::moddata::prepare_static_model_mod_data_ref(item).map_err(|e| e.to_string())?;
    }
    let items: Vec<_> = hung.iter().map(|(at, item)| (at, item.borrow())).collect();
    let items: Vec<AttachedModel<'_>> = items
        .iter()
        .map(|(at, item)| AttachedModel {
            attachment_name: group.location(Some(at)).and_then(|l| l.borrow().attachment_name().map(str::to_string)),
            item: HeldItem::new(item),
        })
        .collect();
    slot.try_hang(sm, &items, true, &|_| false).map_err(|e| e.to_string())?;
    // Nobody makes textures of its own for an animal.
    for i in &slot.attached_models {
        slot.instances[*i].texture_init = None;
    }
    Ok(())
}

impl WorldModels {
    /// The skeletons of every kind of animal, by threads that do not stop the
    /// game: the first cow of the road did.
    pub(super) fn read_animals_ahead(&mut self) {
        if self.assets.is_none() {
            self.assets = Assets::load(&self.game_dir, &self.fs, &self.tm);
        }
        let Some(assets) = &self.assets else { return };
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let mut wanted: Vec<_> = self
            .animal_defs
            .iter()
            .filter_map(|(kind, def)| {
                let body = BodyModel::of(text(def.body_model_str.as_deref())?, &sm).ok()?;
                Some((body.skeleton_mesh, body.anims, anim_set_name(def, kind).to_string()))
            })
            .collect();
        wanted.sort_by(|a, b| (&a.0, &a.2).cmp(&(&b.0, &b.2)));
        wanted.dedup_by(|a, b| (&a.0, &a.2) == (&b.0, &b.2));
        assets.begin_rigs(wanted, &self.fs);
    }

    /// The animal's model, made when it changes: it grows into another
    /// type, loses its wool, or the butcher takes something from it.
    pub(super) fn prepare_animal(&mut self, chr: &LuaGameCharacter) -> Result<(), String> {
        let Some(f) = chr.animal_fields() else { return Err("an animal without its data".into()) };
        let a = &f.animal;
        let kind = a.animal_type.as_deref().unwrap_or("").trim();
        let skeleton = a.should_be_skeleton || chr.is_skeleton();
        let headless = chr.says("headless");
        let skinned = chr.says("skinned");
        let woolly = a.breed().is_some_and(|b| text(b.wool_type.as_deref()).is_some());
        let fleece = woolly && (chr.says("shouldBeBodyFleece") || {
            let gene = a.used_gene("maxWool").map_or(1.0, |g| g.current_value);
            a.data.wool_qty >= f.def.as_ref().map_or(0.0, |d| d.adef.max_wool.max(0.0) * gene) / 2.0
        });
        // What tells one look from another.
        let skin = a.skin_texture_name.as_deref().unwrap_or("");
        let mut look = format!("{kind}|{skin}|{skeleton}|{headless}|{skinned}|{fleece}|{}", a.rot_stage);
        // Its hat, its bow tie, the bags of a pack animal.
        let hung = chr.items.attached();
        for (at, item) in &hung {
            look += &format!("|{at}={}", item.borrow().get_full_type());
        }
        if self.characters.get(&chr.id).is_some_and(|m| m.look == look) {
            return Ok(());
        }
        let def = self
            .animal_defs
            .get(&kind.to_lowercase())
            .ok_or_else(|| format!("animal definition for '{kind}' is unavailable"))?;
        let sm = pz_lua_api::bind_registry::shared_script_manager();
        let rotten = a.breed().and_then(|b| b.rotten_texture.as_deref()).unwrap_or("");
        let how = AnimalLook { kind, skin, rotten, rot_stage: a.rot_stage, corpse: false, skeleton, skinned, headless, fleece };
        let (body, skin) = dressed(&how, def, &sm)?;
        let set_name = anim_set_name(def, kind);
        let assets = self.assets.as_mut().ok_or("character media is not loaded")?;
        let set = assets.anim_set(set_name);
        let rig = assets
            .skeleton_for_mesh(&body.skeleton_mesh, body.anims.as_ref(), &set)
            .ok_or_else(|| format!("the skeleton of '{kind}' is unavailable (mesh={})", body.skeleton_mesh))?;
        let mut player = AnimationPlayer::with_rig(rig);
        // Only what is on screen needs its bones.
        player.pose_on_demand = true;
        LuaGameCharacter::animal_on_anim_player_created(&mut player);
        player.set_target_and_current_direction(chr.vars.forward_x, chr.vars.forward_y);
        let mut animator = AdvancedAnimator::new();
        animator.set_anim_set(Some(set));
        let skin = skin_path(&skin);
        let mut slot = ModelSlot::single_body(&body.mesh, &skin, Some(&body.shader));
        // It says where its head is, and where it is milked and sheared.
        slot.instances[slot.model].model_script = sm.get(pz_scripts::ScriptType::Model, &body.name);
        hang(&mut slot, &hung, &sm)?;
        let model = CharacterModel {
            female: chr.is_female(),
            zombie: false,
            skeleton,
            set_name: set_name.into(),
            look,
            look_again: 0,
            glance: Default::default(),
            player,
            animator,
            appearance: None,
            equipped_textures: EquippedTextures::default(),
            slot: Some(slot),
            wardrobe: Default::default(),
            lights: Default::default(),
            shadow: Default::default(),
            initial_turn_around_target: 0.0,
            ragdoll: None,
            stride: None,
        };
        self.dressing.insert(chr.id);
        if let Some(old) = self.characters.insert(chr.id, Box::new(model)) {
            retire(*old, &mut self.retired_textures);
        }
        Ok(())
    }
}
