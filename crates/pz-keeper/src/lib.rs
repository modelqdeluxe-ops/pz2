//! Who keeps a server on: a small program that opens the world, opens it
//! again if it falls, puts it away while nobody plays and wakes it when
//! somebody calls, makes copies of it and answers to the launcher. It goes on
//! with the game and the launcher closed. See `docs/SERVIDOR.md`.

pub mod computer;
pub mod control;
pub mod copies;
pub mod cost;
pub mod journal;
pub mod keep;
pub mod plan;
pub mod rest;
