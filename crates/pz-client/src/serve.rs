//! A server: `--serve-world FOLDER` keeps its world, with nobody playing in
//! this computer ([`pz_engine::served`]).

use std::path::Path;

use pz_engine::game_window::{DevGame, Launch, Start};
use pz_engine::served::plan::{self, Plan};

/// Keeps the server in `folder` on, with this same program for its world:
/// `--serve FOLDER` ([`pz_keeper`]).
pub fn keep(folder: &Path, at_rest: bool) -> i32 {
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    pz_keeper::keep::keep(folder, at_rest, pz_keeper::keep::Opens { program, args: vec!["--serve-world".into()] })
}

/// Keeps the world of the server in `folder` until it is told to stop.
pub fn world(folder: &Path) -> i32 {
    let plan = match Plan::read(folder) {
        Ok(plan) => plan,
        Err(e) => {
            eprintln!("{}: {e}", folder.join(plan::FILE).display());
            return 2;
        }
    };
    let Some(game) = crate::install::find_game_dir(Some(plan.game_dir.clone()).filter(|d| !d.as_os_str().is_empty())) else {
        eprintln!("No se encuentra Project Zomboid.");
        return 2;
    };
    let game_dir = pz_fs::canonical_dir(&game);
    let cache_dir = folder.join(plan::DATA);
    if let Err(e) = std::fs::create_dir_all(cache_dir.join("Saves")) {
        eprintln!("{}: {e}", cache_dir.display());
        return 1;
    }
    pz_keeper::computer::ends_after_the_rest();
    pz_engine::majestic::open(&cache_dir);
    pz_fs::set_workshop_dirs(plan.workshop.clone());
    pz_fs::keep_listing();
    pz_fs::kept::open(&cache_dir.join("arranque/juntos.idx"));
    let new = !plan.save_dir(folder).join("map_ver.bin").exists();
    let start = Start::Game(DevGame {
        game_mode: plan.mode.clone(),
        world: plan.world.clone(),
        new_game: new.then(|| pz_engine::iso_world::NewGameSetup { spawn: None, seed: plan.seed.clone() }),
        map: plan.map.clone(),
    });
    match pz_engine::game_window::serve(folder, Launch { game_dir, cache_dir, start }, plan) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
