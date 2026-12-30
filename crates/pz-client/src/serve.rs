//! A server: `--serve-world FOLDER` keeps its world, with nobody playing in
//! this computer ([`pz_engine::served`]).

use std::path::{Path, PathBuf};

use pz_engine::game_window::{DevGame, Launch, Start};
use pz_engine::served::plan::{self, Plan};

/// How long a server is on.
pub enum On {
    /// Until it is told to stop: `--serve FOLDER`.
    Always,
    /// The same, and its world is not opened until somebody comes:
    /// `--serve-at-rest FOLDER`.
    AtRest,
    /// Until what started it closes, and with it this program's standard
    /// input: `--serve-with-launcher FOLDER`.
    WithTheLauncher,
}

/// Keeps the server in `folder` on, with this same program for its world
/// ([`pz_keeper`]).
pub fn keep(folder: &Path, on: On) -> i32 {
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let leash: Option<Box<dyn std::io::Read + Send>> = match on {
        On::WithTheLauncher => Some(Box::new(std::io::stdin())),
        On::Always | On::AtRest => None,
    };
    pz_keeper::keep::keep(folder, matches!(on, On::AtRest), leash, pz_keeper::keep::Opens { program, args: vec!["--serve-world".into()] })
}

/// What is needed to open the engine for the server in `folder`: its plan and
/// where the game and its own things are.
fn ready(folder: &Path) -> Result<(Plan, PathBuf, PathBuf), i32> {
    let plan = match Plan::read(folder) {
        Ok(plan) => plan,
        Err(e) => {
            eprintln!("{}: {e}", folder.join(plan::FILE).display());
            return Err(2);
        }
    };
    let Some(game) = crate::install::find_game_dir(Some(plan.game_dir.clone()).filter(|d| !d.as_os_str().is_empty())) else {
        eprintln!("No se encuentra Project Zomboid.");
        return Err(2);
    };
    let game_dir = pz_fs::canonical_dir(&game);
    let cache_dir = folder.join(plan::DATA);
    if let Err(e) = std::fs::create_dir_all(cache_dir.join("Saves")) {
        eprintln!("{}: {e}", cache_dir.display());
        return Err(1);
    }
    speaks(&cache_dir, &plan.language);
    pz_engine::majestic::open(&cache_dir);
    pz_fs::set_workshop_dirs(plan.workshop.clone());
    pz_fs::keep_listing();
    pz_fs::kept::open(&cache_dir.join("arranque/juntos.idx"));
    Ok((plan, game_dir, cache_dir))
}

/// The texts of who runs in `cache_dir` are in `language` from now on.
fn speaks(cache_dir: &Path, language: &str) {
    let file = cache_dir.join("options.ini");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let said = format!("language={language}");
    if language.is_empty() || text.lines().any(|l| l.trim() == said) {
        return;
    }
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.starts_with("language=")).collect();
    lines.push(&said);
    if let Err(e) = plan::whole(&file, (lines.join("\n") + "\n").as_bytes()) {
        eprintln!("{}: {e}", file.display());
    }
}

fn ended(done: Result<(), impl std::fmt::Display>) -> i32 {
    match done {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// Leaves in `folder` what can be asked of its world, with the mods it has:
/// `--describe-server FOLDER`.
pub fn describe(folder: &Path) -> i32 {
    match ready(folder) {
        Ok((_, game_dir, cache_dir)) => ended(pz_engine::game_window::describe(folder, Launch { game_dir, cache_dir, start: Start::MainMenu })),
        Err(code) => code,
    }
}

/// Keeps the world of the server in `folder` until it is told to stop.
pub fn world(folder: &Path) -> i32 {
    crate::keeps_no_memory();
    let (plan, game_dir, cache_dir) = match ready(folder) {
        Ok(ready) => ready,
        Err(code) => return code,
    };
    pz_keeper::computer::ends_after_the_rest();
    let new = !plan.save_dir(folder).join("map_ver.bin").exists();
    let start = Start::Game(DevGame {
        game_mode: plan.mode.clone(),
        world: plan.world.clone(),
        new_game: new.then(|| pz_engine::iso_world::NewGameSetup { spawn: None, seed: plan.seed.clone() }),
        map: plan.map.clone(),
    });
    ended(pz_engine::game_window::serve(folder, Launch { game_dir, cache_dir, start }, plan))
}
