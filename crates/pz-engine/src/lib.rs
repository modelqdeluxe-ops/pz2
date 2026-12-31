//! Game loop and state machine: `GameWindow`, `GameStateMachine` and game
//! states (`MainScreenState`, `GameLoadingState`, `IngameState`).

/// The client's: what is measured here is what the game does.
#[cfg(test)]
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub use pz_core::majestic;

pub mod again;
mod by_id;
pub mod boot;
pub mod chosen_mode;
pub mod failure;
mod designation;
mod floor_world;
mod gore;
pub mod game_loading;
mod gentle_save;
pub mod game_state;
pub mod game_window;
#[cfg(test)]
mod horde_tests;
mod effort;
mod eyes;
mod left_behind;
pub mod guard;
pub mod ingame;
pub mod iso_world;
pub mod main_screen;
pub mod net;
mod new_bodies;
mod reticle;
pub mod save_thumbnail;
pub mod served;
mod screenshot;
pub mod sim;
pub(crate) mod settings_menu;
pub mod sound;
pub mod ui_models;
mod world_activation;
pub mod world_animals;
pub mod world_dictionary;
mod world_newcomer;
mod world_drag;
pub mod world_fire;
pub mod world_hearths;
pub mod world_extras;
pub mod world_hud;
mod world_lit;
pub mod world_models;
pub mod world_pick;
pub mod world_radio;
pub mod world_ragdolls;
pub mod world_regions;
pub mod world_render;
pub mod world_render_effects;
pub mod world_surfaces;
pub mod world_update;
pub mod world_vehicles;
mod world_wilds;
pub mod zone_clipper;
mod zombie_dress;
mod object_sounds;
mod zombie_sounds;
mod zombie_groups;
mod zombie_turns;

pub use pz_core::core;
