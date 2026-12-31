//! Desktop client entry point (`zombie.gameStates.MainScreenState.main` /
//! `GameWindow`).
//!
//! `--headless-frames N` runs the boot sequence and N main-menu frames
//! without a window and prints Lua errors and UI statistics; it is the
//! menu development harness. The PNG path also renders through the GPU.
//!
//! `--new-game <name>` / `--load-game <mode>/<name>` skip the main menu:
//! they set `Core.gameMode` / `gameSaveWorld` (and for a new game
//! `createWorld` and the player setup) as the menu's Lua does, then go
//! through `LoadingQueueState` and `GameLoadingState` into `IngameState`.
//! The save lives under `<cache dir>/Saves`. `--game-mode` (default
//! `Sandbox`), `--map` (default `Muldraugh, KY`), `--spawn x,y,z` (default:
//! a point of the map's `spawnpoints.lua`) and `--seed` shape a new game.
//! With `--headless-frames N` (and optionally `--png`) the frames run
//! without a window.
//!
//! `--host PORT` opens the game to others, who enter with
//! `--join ADDRESS[:PORT]`; both take `--password P` and `--name N`.
//! `--mods FILE` begins with the mods of a list like those of the saves, the
//! ones of the game that is going to be joined.
//!
//! `--frame-gen N` shows N images for each frame of the world drawn (the
//! ones between are generated), `--world-scale PERCENT` draws the world
//! small and enlarges it, `--dlss QUALITY` does so with NVIDIA's DLSS where
//! there is an RTX card (and the build has it), `--fsr QUALITY` with AMD's
//! FSR 3.1 on any card with compute shaders, `--show-fps` puts the frame
//! rate in the window title and `--fullscreen` covers the monitor without a
//! border. `--graphics auto|vulkan|dx12|opengl` says what to drive the card
//! through: by itself, the best there is for it. `--card` tells the card there is and what it can be asked for.
//! `--prepare` leaves ready what makes the first start slow, and ends.
//! `--size WIDTHxHEIGHT`, `--vsync on|off` and `--max-fps N` (0: no limit)
//! replace what the game's own options say.

/// On a laptop with two graphics cards OpenGL goes to the one that saves
/// power, and never asks which; their drivers look for these in the program
/// and give the other. Vulkan and DirectX 12 are asked for it by name.
#[cfg(windows)]
mod the_powerful_card {
    #[used]
    #[no_mangle]
    #[allow(non_upper_case_globals)]
    pub static NvOptimusEnablement: u32 = 1;
    #[used]
    #[no_mangle]
    #[allow(non_upper_case_globals)]
    pub static AmdPowerXpressRequestHighPerformance: u32 = 1;
}

mod install;
mod main_screen;
mod prepare;
mod serve;

use std::path::{Path, PathBuf};

/// The game asks for memory many thousands of times a second, from many
/// threads; the system's allocator, above all the one of Windows, is slower.
#[cfg(not(feature = "system-memory"))]
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// For who stays open for days beside other programs: what is freed goes back
/// to the system there and then, not when more is asked for.
fn keeps_no_memory() {
    #[cfg(not(feature = "system-memory"))]
    {
        extern "C" {
            fn mi_option_set(option: i32, value: std::ffi::c_long);
        }
        /// `mi_option_purge_delay`.
        const PURGE_DELAY: i32 = 15;
        // SAFETY: it is of the allocator above, and can be called at any time.
        unsafe { mi_option_set(PURGE_DELAY, 0) };
    }
}

fn give_memory_back() {
    #[cfg(not(feature = "system-memory"))]
    {
        extern "C" {
            fn mi_collect(force: bool);
        }
        // SAFETY: it is of the allocator above, and can be called at any time.
        unsafe { mi_collect(true) };
    }
    #[cfg(all(feature = "system-memory", target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: the C library's own, which can be called at any time.
        unsafe { malloc_trim(0) };
    }
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), png::EncodingError> {
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()
}

/// What the launcher asks to know what to offer: a line for each thing.
fn tell_card() {
    match pz_engine::game_window::Card::find() {
        Ok(card) => {
            let yes = |b: bool| if b { "yes" } else { "no" };
            println!("card: {}", card.name);
            println!("discrete: {}", yes(card.discrete));
            println!("rtx: {}", card.rtx().unwrap_or(0));
            println!("dlss: {}", yes(card.dlss()));
            println!("fsr: {}", yes(card.fsr()));
            println!("images: {}", card.most_images());
            println!("api: {}", card.api.name());
            let there: Vec<&str> = pz_engine::game_window::api::there_are().into_iter().map(|a| a.name()).collect();
            println!("apis: {}", there.join(" "));
        }
        Err(e) => eprintln!("card: {e}"),
    }
}

fn usage_error(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}

fn option_value(args: &mut impl Iterator<Item = String>, name: &str) -> String {
    args.next()
        .filter(|value| (name == "--seed" || !value.is_empty()) && !value.starts_with("--"))
        .unwrap_or_else(|| usage_error(&format!("{name} requires a value")))
}

fn parse_spawn(value: &str) -> Option<(i32, i32, i32)> {
    let mut coordinates = value.split(',');
    let x = coordinates.next()?.trim().parse().ok()?;
    let y = coordinates.next()?.trim().parse().ok()?;
    let z = coordinates.next()?.trim().parse().ok()?;
    coordinates.next().is_none().then_some((x, y, z))
}

fn parse_size(value: &str) -> Option<(u32, u32)> {
    let (width, height) = value.split_once('x')?;
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    ((640..=16384).contains(&width) && (480..=16384).contains(&height)).then_some((width, height))
}

fn main() {
    pz_jobs::full_speed();
    // What was chosen in the launcher and in the game's menu goes first, and
    // over it what is asked here.
    pz_jobs::memory::set_how(give_memory_back);
    let told: Vec<String> = std::env::args().skip(1).collect();
    if let [what, folder] = told.as_slice() {
        match what.as_str() {
            "--serve-world" => std::process::exit(serve::world(Path::new(folder))),
            "--describe-server" => std::process::exit(serve::describe(Path::new(folder))),
            "--serve" => std::process::exit(serve::keep(Path::new(folder), serve::On::Always)),
            "--serve-at-rest" => std::process::exit(serve::keep(Path::new(folder), serve::On::AtRest)),
            "--serve-with-launcher" => std::process::exit(serve::keep(Path::new(folder), serve::On::WithTheLauncher)),
            _ => {}
        }
    }
    let cache_told = told.iter().rposition(|a| a == "--cache-dir").and_then(|at| told.get(at + 1));
    pz_engine::majestic::open(&cache_told.map_or_else(|| install::home_dir().join("Zomboid-rs"), PathBuf::from));
    pz_engine::game_window::api::choose(pz_engine::game_window::api::Api::named(pz_engine::majestic::get("graphics").unwrap_or_default()));
    let mut args = told.into_iter();
    let mut game_dir = None;
    let mut headless_frames = None;
    let mut only_prepare = false;
    let mut cache_dir = None;
    let mut workshop = Vec::new();
    let mut mods: Option<PathBuf> = None;
    let mut png_out: Option<PathBuf> = None;
    let mut new_game: Option<String> = None;
    let mut load_game: Option<String> = None;
    let mut game_mode = "Sandbox".to_string();
    let mut map = "Muldraugh, KY".to_string();
    let mut spawn = None;
    let mut choose_mode = None;
    let mut seed = String::new();
    let mut display = pz_engine::game_window::Display::chosen();
    let (mut host, mut join) = (None, None);
    let (mut password, mut name) = (String::new(), "Superviviente".to_string());
    while let Some(a) = args.next() {
        match a.as_str() {
            "--new-game" => new_game = Some(option_value(&mut args, &a)),
            "--load-game" => load_game = Some(option_value(&mut args, &a)),
            "--game-mode" => game_mode = option_value(&mut args, &a),
            "--map" => map = option_value(&mut args, &a),
            "--seed" => seed = args.next().unwrap_or_default(),
            "--spawn" => {
                let value = option_value(&mut args, &a);
                spawn = Some(parse_spawn(&value).unwrap_or_else(|| usage_error("--spawn takes x,y,z")));
            }
            "--game-dir" => game_dir = Some(PathBuf::from(option_value(&mut args, &a))),
            "--png" => png_out = Some(PathBuf::from(option_value(&mut args, &a))),
            "--cache-dir" => cache_dir = Some(PathBuf::from(option_value(&mut args, &a))),
            "--mods" => mods = Some(PathBuf::from(option_value(&mut args, &a))),
            "--workshop" => workshop.push(PathBuf::from(option_value(&mut args, &a))),
            "--headless-frames" => {
                let value = option_value(&mut args, &a);
                headless_frames = Some(value.parse::<u32>()
                    .unwrap_or_else(|_| usage_error("--headless-frames takes a nonnegative integer")));
            }
            "--frame-gen" => {
                let value = option_value(&mut args, &a);
                display.images_per_frame = (value != "auto").then(|| {
                    value.parse().ok().filter(|n| (1..=pz_engine::game_window::MAX_IMAGES_PER_FRAME).contains(n))
                        .unwrap_or_else(|| usage_error(&format!("--frame-gen takes auto or a number from 1 (off) to {}", pz_engine::game_window::MAX_IMAGES_PER_FRAME)))
                });
            }
            "--world-scale" => {
                let value = option_value(&mut args, &a);
                display.world_scale = value.parse::<u32>().ok().filter(|n| (50..=100).contains(n)).map(|n| n as f32 / 100.0)
                    .unwrap_or_else(|| usage_error("--world-scale takes a percentage from 50 to 100 (the screen's own size)"));
            }
            "--dynamic-scale" => {
                display.dynamic_scale = match option_value(&mut args, &a).as_str() {
                    "on" => true,
                    "off" => false,
                    _ => usage_error("--dynamic-scale takes on or off"),
                };
            }
            "--dlss" | "--fsr" => {
                use pz_engine::game_window::{UpscaleQuality::*, Upscaling};
                let quality = match option_value(&mut args, &a).as_str() {
                    "off" => None,
                    "native" => Some(Native),
                    "quality" => Some(Quality),
                    "balanced" => Some(Balanced),
                    "performance" => Some(Performance),
                    "ultra" => Some(UltraPerformance),
                    _ => usage_error(&format!("{a} takes off, native, quality, balanced, performance or ultra")),
                };
                display.upscaling = quality.map(if a == "--dlss" { Upscaling::Dlss } else { Upscaling::Fsr });
            }
            "--card" => {
                tell_card();
                return;
            }
            "--graphics" => {
                let value = option_value(&mut args, &a);
                let api = pz_engine::game_window::api::Api::named(&value);
                if api.name() != value {
                    usage_error("--graphics takes auto, vulkan, dx12 or opengl");
                }
                pz_engine::game_window::api::choose(api);
            }
            "--show-fps" => display.show_fps = true,
            "--tell-mods" => pz_engine::guard::mods::tell(true),
            "--prepare" => only_prepare = true,
            "--size" => {
                let value = option_value(&mut args, &a);
                display.size = Some(parse_size(&value).unwrap_or_else(|| usage_error("--size takes WIDTHxHEIGHT, at least 640x480")));
            }
            "--vsync" => {
                display.vsync = Some(match option_value(&mut args, &a).as_str() {
                    "on" => true,
                    "off" => false,
                    _ => usage_error("--vsync takes on or off"),
                });
            }
            "--max-fps" => {
                let value = option_value(&mut args, &a);
                if value == "monitor" {
                    display.follow_monitor = true;
                    continue;
                }
                display.follow_monitor = false;
                display.max_fps = Some(value.parse().ok().filter(|n| *n == 0 || (24..=244).contains(n))
                    .unwrap_or_else(|| usage_error("--max-fps takes monitor, a number from 24 to 244, or 0 for no limit")));
            }
            "--view" => {
                display.full_view = match option_value(&mut args, &a).as_str() {
                    "all" => true,
                    "cone" => false,
                    _ => usage_error("--view takes all or cone"),
                };
            }
            "--choose-mode" => {
                let mode = option_value(&mut args, &a);
                if !pz_engine::chosen_mode::MODES.contains(&mode.as_str()) {
                    usage_error(&format!("--choose-mode takes one of {}", pz_engine::chosen_mode::MODES.join(", ")));
                }
                choose_mode = Some(mode);
            }
            "--fullscreen" => display.fullscreen = true,
            "--host" => {
                let port = option_value(&mut args, &a);
                host = Some(port.parse::<u16>().unwrap_or_else(|_| usage_error("--host takes a port")));
            }
            "--join" => join = Some(option_value(&mut args, &a)),
            "--password" => password = args.next().unwrap_or_default(),
            "--name" => name = option_value(&mut args, &a),
            "--help" | "-h" => {
                println!(
                    "pz-client [--game-dir DIR] [--cache-dir DIR] [--workshop DIR]... [--prepare] [--headless-frames N] [--png OUT] \
                     [--frame-gen auto|N] [--world-scale PERCENT] [--dynamic-scale on|off] [--dlss|--fsr off|native|quality|balanced|performance|ultra] [--card] [--graphics auto|vulkan|dx12|opengl] [--show-fps] [--fullscreen] [--size WxH] [--vsync on|off] [--max-fps monitor|N] [--view all|cone] \
                     [--host PORT | --join ADDRESS[:PORT] [--mods FILE]] [--password P] [--name N] \
                     [--choose-mode MODE | --new-game NAME [--game-mode MODE] [--map MAP] [--spawn X,Y,Z] [--seed S] | --load-game MODE/NAME]"
                );
                return;
            }
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    if png_out.is_some() && headless_frames.is_none() {
        usage_error("--png requires --headless-frames");
    }
    let Some(dir) = install::find_game_dir(game_dir) else {
        eprintln!("Cannot find the Project Zomboid install (a directory containing media/) in the Steam libraries. Use --game-dir or PZ_GAME_DIR.");
        std::process::exit(2);
    };
    let dir = pz_fs::canonical_dir(&dir);
    // Development cache dir: ~/Zomboid-rs unless --cache-dir is given. The
    // original game's ~/Zomboid is never written.
    let cache_dir = cache_dir.unwrap_or_else(|| {
        install::home_dir().join("Zomboid-rs")
    });
    let _ = std::fs::create_dir_all(&cache_dir);
    pz_fs::set_workshop_dirs(workshop);
    pz_fs::keep_listing();
    pz_fs::kept::open(&cache_dir.join("arranque/juntos.idx"));
    if !pz_fs::kept::any() {
        pz_fs::kept::gather(prepare::folders(&dir));
    }
    if only_prepare {
        if let Err(e) = prepare::run(dir, &cache_dir) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    use pz_engine::game_window::{DevGame, Launch, Start};
    use pz_engine::net::{self, guest::Guest, Plan};
    // This copy takes the place of another that had to be loaded again: what
    // was asked of that one was done, and it left what comes now.
    if pz_engine::again::comes_back() {
        (new_game, load_game, host, join, choose_mode, mods) = (None, None, None, None, None, None);
    }
    if host.is_some() && join.is_some() {
        usage_error("--host and --join exclude each other");
    }
    // Without a window there is no menu to join from.
    let mut joined = None;
    match (host, join) {
        (Some(port), _) => net::set_plan(Some(Plan::Host { port, password, name })),
        (None, Some(address)) if headless_frames.is_some() => {
            let game = Guest::join(&address, &password, name, cache_dir.join("Saves")).and_then(|mut guest| {
                let game = guest.fetch()?;
                net::set_guest(guest);
                Ok(game)
            });
            joined = Some(game.unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1)
            }));
        }
        (None, Some(address)) => {
            net::set_plan(Some(Plan::Join { address, password, name }));
            if let Some(file) = &mods {
                pz_engine::again::begins_with(file);
            }
        }
        (None, None) => {}
    }
    let start = match (new_game, load_game) {
        _ if joined.is_some() => {
            let (game_mode, world) = joined.unwrap_or_default();
            let folder = cache_dir.join("Saves").join(&game_mode).join(&world);
            // Whoever left before having a character, or lost it, begins with another.
            let known = pz_lua_api::savefile::is_player_alive(false, &folder.to_string_lossy(), 1);
            let new_game = (!known).then_some(pz_engine::iso_world::NewGameSetup { spawn, seed });
            Start::Game(DevGame { game_mode, world, new_game, map })
        }
        (Some(_), Some(_)) => {
            eprintln!("--new-game and --load-game exclude each other");
            std::process::exit(2);
        }
        (Some(world), None) => Start::Game(DevGame {
            game_mode,
            world,
            new_game: Some(pz_engine::iso_world::NewGameSetup { spawn, seed }),
            map,
        }),
        (None, Some(path)) => {
            let Some((mode, world)) = path.trim_end_matches('/').rsplit_once('/') else {
                eprintln!("--load-game takes <game mode>/<save name> (under <cache dir>/Saves)");
                std::process::exit(2);
            };
            let mode = mode.rsplit('/').next().unwrap_or(mode).to_string();
            if !cache_dir.join("Saves").join(&mode).join(world).is_dir() {
                eprintln!("no save {mode}/{world} under {}", cache_dir.join("Saves").display());
                std::process::exit(2);
            }
            Start::Game(DevGame { game_mode: mode, world: world.to_string(), new_game: None, map })
        }
        (None, None) => Start::MainMenu,
    };
    if let Some(mode) = choose_mode.filter(|_| matches!(start, Start::MainMenu)) {
        pz_engine::chosen_mode::choose(mode);
    }
    let in_game = matches!(start, Start::Game(_));
    if let (Some(out), Some(frames)) = (png_out.clone(), headless_frames) {
        let cache = cache_dir.clone();
        let done = pz_engine::game_window::render_headless(Launch { game_dir: dir, cache_dir: cache, start }, frames);
        if let Some(code) = pz_engine::again::go_on(&cache_dir) {
            std::process::exit(code);
        }
        match done {
            Ok((w, h, px)) => {
                if let Err(error) = write_png(&out, w, h, &px) {
                    eprintln!("could not write {}: {error}", out.display());
                    std::process::exit(1);
                }
                println!("wrote {} ({w}x{h})", out.display());
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let (true, Some(frames)) = (in_game, headless_frames) {
        match pz_engine::game_window::run_headless(Launch { game_dir: dir, cache_dir, start }, frames) {
            Ok(state) => println!("state after {frames} frames: {}", state.unwrap_or("none")),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Some(frames) = headless_frames {
        if let Err(e) = main_screen::run_headless(&dir, &cache_dir, frames) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(e) = pz_engine::game_window::run(Launch { game_dir: dir, cache_dir: cache_dir.clone(), start }, display) {
        eprintln!("{e}");
        std::process::exit(1);
    }
    if let Some(code) = pz_engine::again::go_on(&cache_dir) {
        std::process::exit(code);
    }
}
