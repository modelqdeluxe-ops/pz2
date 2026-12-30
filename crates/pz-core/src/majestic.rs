//! The engine's own settings and the game's options together, as the profiles
//! set them ([`settings`]).

mod settings;

pub use settings::*;

use crate::core::Core;

/// Sets a key of a profile, of these settings or of the game's options.
pub fn put(core: &mut Core, key: &str, value: &str) -> bool {
    match key.strip_prefix("game.") {
        Some(option) => set_option(core, option, value),
        None => set(key, value),
    }
}

/// What `profile` would change, as it is now ([`put`] leaves it so again).
pub fn kept_by(core: &Core, profile: &str) -> Vec<(&'static str, String)> {
    let now = |key: &str| match key.strip_prefix("game.") {
        Some(option) => option_is(core, option),
        None => get(key).map(str::to_string),
    };
    let keys = of_profile(profile).into_iter().map(|(key, _)| key).chain(["profile"]);
    keys.filter_map(|key| Some((key, now(key)?))).collect()
}

/// Sets all that `profile` does.
pub fn choose_profile(core: &mut Core, profile: &str) -> bool {
    let choices = of_profile(profile);
    for (key, value) in &choices {
        put(core, key, value);
    }
    set("profile", profile) && !choices.is_empty()
}

/// Sets what the launcher could not of the profile chosen in it.
pub fn follow_pending(core: &mut Core) -> bool {
    let choices = of_profile(get("pending").unwrap_or_default());
    for (key, value) in &choices {
        if let Some(option) = key.strip_prefix("game.") {
            set_option(core, option, value);
        }
    }
    set("pending", "off");
    !choices.is_empty()
}

/// Whether everything is still as `profile` left it.
pub fn follows_profile(core: &Core, profile: &str) -> bool {
    let choices = of_profile(profile);
    !choices.is_empty()
        && choices.iter().all(|(key, value)| match key.strip_prefix("game.") {
            Some(option) => option_is(core, option).as_deref() == Some(*value),
            None => get(key) == Some(*value),
        })
}

fn set_option(core: &mut Core, option: &str, value: &str) -> bool {
    let on = value == "on";
    let n: i32 = value.parse().unwrap_or(0);
    match option {
        "lighting" => core.performance.set_lighting_fps(n),
        "water" => core.performance.water_quality = n,
        "puddles" => core.set_perf_puddles(n),
        "puddle_detail" => core.performance.puddles_quality = n,
        "fog" => core.performance.fog_quality = n,
        "sky" => core.set_perf_skybox(n),
        "blood" => core.set_option_blood_decals(n),
        "rain" => core.set_option_render_precipitation(n),
        "simple_clothes" => core.set_option_simple_clothing_textures(n),
        "simple_weapons" => core.set_option_simple_weapon_textures(on),
        "wind" => core.set_option_do_wind_sprite_effects(on),
        "doors" => core.set_option_do_door_sprite_effects(on),
        "sharp_items" => core.set_option_high_res_placed_items(on),
        "items_3d" => core.set_option3_d_ground_item(on),
        "body_shadows" => core.set_option_corpse_shadows(on),
        "textures" => core.set_option_max_texture_size(n),
        "car_textures" => core.set_option_max_vehicle_texture_size(n),
        "ragdolls" => core.set_max_active_ragdolls(n),
        "hit_physics" => core.set_option_use_physics_hit_reaction(on),
        "interface" => core.set_option_ui_render_fps(n),
        _ => return false,
    }
    true
}

fn option_is(core: &Core, option: &str) -> Option<String> {
    let on = |b: bool| if b { "on" } else { "off" }.to_string();
    Some(match option {
        "lighting" => core.performance.lighting_fps.to_string(),
        "water" => core.performance.water_quality.to_string(),
        "puddles" => core.get_perf_puddles().to_string(),
        "puddle_detail" => core.performance.puddles_quality.to_string(),
        "fog" => core.performance.fog_quality.to_string(),
        "sky" => core.get_perf_skybox().to_string(),
        "blood" => core.get_option_blood_decals().to_string(),
        "rain" => core.get_option_render_precipitation().to_string(),
        "simple_clothes" => core.get_option_simple_clothing_textures().to_string(),
        "simple_weapons" => on(core.get_option_simple_weapon_textures()),
        "wind" => on(core.get_option_do_wind_sprite_effects()),
        "doors" => on(core.get_option_do_door_sprite_effects()),
        "sharp_items" => on(core.get_option_high_res_placed_items()),
        "items_3d" => on(core.is_option3_d_ground_item()),
        "body_shadows" => on(core.get_option_corpse_shadows()),
        "textures" => core.get_option_max_texture_size().to_string(),
        "car_textures" => core.get_option_max_vehicle_texture_size().to_string(),
        "ragdolls" => core.get_max_active_ragdolls().to_string(),
        "hit_physics" => on(core.get_option_use_physics_hit_reaction()),
        "interface" => core.get_option_ui_render_fps().to_string(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_launcher_chose_comes_to_the_options() {
        let mut core = Core::new();
        assert!(!follow_pending(&mut core));
        // As the launcher does, and something changed after.
        for (key, value) in of_profile("low") {
            set(key, value);
        }
        assert!(set("profile", "low") && set("pending", "low") && set("shadows", "near"));
        assert!(follow_pending(&mut core) && !follow_pending(&mut core));
        assert_eq!((core.get_option_blood_decals(), get("shadows"), get("pending")), (3, Some("near"), Some("off")));
        set("shadows", "off");
        assert!(follows_profile(&core, "low"));
    }

    #[test]
    fn profiles_are_followed_until_something_changes() {
        for (profile, _) in SETTINGS[0].1.iter().skip(1).zip(0..) {
            let mut core = Core::new();
            assert!(choose_profile(&mut core, profile), "{profile}");
            assert!(follows_profile(&core, profile), "{profile}: {:?}", of_profile(profile));
            assert_eq!(get("profile"), Some(*profile));
            core.set_option_blood_decals(1);
            assert!(!follows_profile(&core, profile));
        }
        assert!(of_profile("custom").is_empty() && of_profile("setting").is_empty());
        assert!(!follows_profile(&Core::new(), "custom"));
    }
}
