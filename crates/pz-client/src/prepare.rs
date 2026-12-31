//! What a start does not have to do if it was done before: the launcher runs
//! this once, after the game or the engine change, with nobody waiting.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use pz_engine::game_window::{DevGame, Launch, Start};

/// The folders of the game a start and a new world read whole, or nearly, in
/// the order they do.
pub fn folders(game_dir: &Path) -> Vec<pz_fs::kept::Folder> {
    fn all(_: &Path) -> bool {
        true
    }
    /// The texts of the other languages are not read.
    fn lua(path: &Path) -> bool {
        let mut parts = path.components().map(|c| c.as_os_str()).skip_while(|c| *c != "Translate").skip(1);
        parts.next().is_none_or(|language| language == "EN" || parts.next().is_none())
    }
    fn headers(path: &Path) -> bool {
        path.extension().is_some_and(|e| e == "lotheader")
    }
    let media = game_dir.join("media");
    let mut folders: Vec<pz_fs::kept::Folder> = Vec::new();
    for name in ["ui", "scripts", "lua", "clothing", "AnimSets", "actiongroups"] {
        folders.push((media.join(name), all));
    }
    folders[2].1 = lua;
    folders.push((media.join("maps/Muldraugh, KY"), headers));
    for name in ["depthmaps", "binmap", "basement_access", "textures/Body", "textures/Clothes"] {
        folders.push((media.join(name), all));
    }
    folders
}

/// Goes through a start and a new world that nobody sees, and keeps what it
/// takes. Tells how far it is with lines of `PRECARGA <hundredths>`.
pub fn run(game_dir: PathBuf, cache_dir: &Path) -> Result<(), String> {
    // A folder of its own: nothing of this is seen among the player's games.
    let rehearsal = cache_dir.join("arranque/ensayo");
    let _ = std::fs::remove_dir_all(&rehearsal);
    std::fs::create_dir_all(rehearsal.join("mods")).map_err(|e| format!("{}: {e}", rehearsal.display()))?;
    // What a start depends on: the options, the language among them, and the
    // mods that are on.
    let lists = std::fs::read_dir(cache_dir.join("mods")).into_iter().flatten().flatten();
    // One of the lists says that this version already asked for the mods to
    // be looked at again: without it they are all put away.
    let lists = lists.map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "txt"));
    for file in lists.chain([cache_dir.join("options.ini")]) {
        if let Ok(name) = file.strip_prefix(cache_dir) {
            let _ = std::fs::copy(&file, rehearsal.join(name));
        }
    }
    // The mods themselves are the ones of the player.
    pz_fs::set_mods_of(cache_dir.to_path_buf());
    let shaders = {
        let cache_dir = cache_dir.to_path_buf();
        std::thread::spawn(move || pz_engine::game_window::prepare_shaders(&cache_dir))
    };
    let over = Arc::new(AtomicBool::new(false));
    let ended = over.clone();
    let telling = std::thread::spawn(move || {
        // The start is a third of it, the world the rest; and writing it.
        let (mut told, mut started, mut before) = (0, false, 0.0);
        while !ended.load(Ordering::Relaxed) {
            if let Some(done) = pz_fs::progress::done() {
                if done < before && !started {
                    started = true;
                    // What there is so far stays, if this is cut short.
                    pz_fs::kept::settle();
                }
                before = done;
                let all = if started { 32.0 + done * 60.0 } else { done * 32.0 } as u32;
                if all > told {
                    told = all;
                    println!("PRECARGA {told}");
                }
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    });
    let world = DevGame {
        game_mode: "Apocalypse".into(),
        world: "ensayo".into(),
        new_game: Some(pz_engine::iso_world::NewGameSetup { spawn: None, seed: String::new() }),
        map: "Muldraugh, KY".into(),
    };
    let done = pz_engine::game_window::run_headless(Launch { game_dir, cache_dir: rehearsal.clone(), start: Start::Game(world) }, 30);
    // The pictures of the mods, which the world only begins to keep.
    pz_fs::kept::finish();
    over.store(true, Ordering::Relaxed);
    let _ = telling.join();
    let _ = shaders.join();
    // How long each part took goes with the rest: the first bar tells the truth.
    let times = "arranque/tiempos.txt";
    if !cache_dir.join(times).exists() {
        let _ = std::fs::copy(rehearsal.join(times), cache_dir.join(times));
    }
    let _ = std::fs::remove_dir_all(&rehearsal);
    done.map_err(|e| e.to_string())?;
    println!("PRECARGA 100");
    Ok(())
}
