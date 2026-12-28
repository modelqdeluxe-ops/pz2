use super::{on_create, on_eat};
use pz_kahlua::Value;

/// Every method a recipe function calls by name is bound somewhere: a name
/// that nobody answers would only show in the middle of a game.
#[test]
fn what_the_recipes_call_is_bound() {
    let lua = crate::expose_clash_tests::all_bindings();
    let source = [include_str!("on_create.rs"), include_str!("on_eat.rs")].concat();
    let classes = [
        "InventoryItem",
        "Food",
        "Clothing",
        "HandWeapon",
        "Literature",
        "Radio",
        "WeaponPart",
        "IsoPlayer",
        "IsoGameCharacter",
        "GameEntity",
        "ItemContainer",
        "CraftRecipeData",
        "CraftRecipe",
        "DeviceData",
        "FluidContainer",
        "FluidSample",
        "Color",
        "Moodles",
        "BodyDamage",
        "Stats",
        "CharacterStat",
        "Item",
    ];
    let mut known = std::collections::HashSet::new();
    for class in lua.thread.class_metatables.keys() {
        let name = class.as_str().unwrap_or_default();
        if !classes.contains(&name.rsplit('.').next().unwrap_or_default()) {
            continue;
        }
        let Value::Table(meta) = lua.thread.class_metatables.get_own(&class) else { continue };
        if let Value::Table(methods) = meta.get_str("__index") {
            known.extend(methods.keys().iter().filter_map(|k| k.as_str().map(str::to_string)));
        }
    }
    let mut missing = Vec::new();
    for call in ["d.of(", "d.num(", "d.yes(", "d.text(", "d.set(", "d.ask(", "put("] {
        for (at, _) in source.match_indices(call) {
            let args = &source[at + call.len()..];
            let Some(open) = args.find('"') else { continue };
            // The name is the first text of the call, right after the object.
            if args[..open].contains(')') && !args[..open].contains("()?") || args[..open].contains(';') {
                continue;
            }
            let name = args[open + 1..].split('"').next().unwrap_or("");
            let named = |p: &str| name.strip_prefix(p).is_some_and(|n| n.starts_with(char::is_uppercase));
            if !["get", "set", "is", "has", "have", "add", "copy", "can", "attach", "reset", "transmit"].iter().any(|p| named(p)) {
                continue;
            }
            if !known.contains(name) && !missing.contains(&name) {
                missing.push(name);
            }
        }
    }
    assert!(missing.is_empty(), "{missing:?}");
}

/// The scripts of a copy of the game, when there is one here: every function
/// that a recipe or a food names must exist.
#[test]
#[ignore = "needs a copy of the game (PZ_GAME_DIR)"]
fn every_function_the_scripts_name_exists() {
    let dir = std::path::PathBuf::from(std::env::var("PZ_GAME_DIR").expect("PZ_GAME_DIR")).join("media/scripts");
    let lua = crate::expose_clash_tests::all_bindings();
    let (mut dirs, mut missing) = (vec![dir], std::collections::BTreeSet::new());
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            let words = text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'));
            for word in words.filter(|w| w.starts_with("RecipeCodeOn") || w.starts_with("ItemCodeOn")) {
                let word = word.trim_end_matches('.');
                if word.contains('.') && crate::bind_item_container::function_object(&lua.thread, word).is_nil() {
                    missing.insert(word.to_string());
                }
            }
        }
    }
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn no_function_is_written_twice() {
    let mut names: Vec<&str> = on_create::ALL.iter().map(|(n, _)| *n).chain(on_eat::EATEN.iter().map(|(n, _)| *n)).collect();
    names.sort_unstable();
    let count = names.len();
    names.dedup();
    assert_eq!(names.len(), count);
}
