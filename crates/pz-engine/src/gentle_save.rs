//! A save made a little in each frame. A server saves every few minutes, and
//! each time somebody comes, with others playing: writing at once the map
//! around ten of them would stop the world for a quarter of a second.
//!
//! The chunks and the rooms of the whole map, which are nearly all of it, go
//! first; what is left goes in one frame, when the disk has what came
//! before.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use pz_lua_api::bind_world::with_world;
use pz_lua_api::{shared_world, LuaManager};
use pz_world::meta_save::CellsWriting;

use crate::iso_world::IsoWorld;

/// What each frame gives to it: a server has nothing to draw.
const SHARE: Duration = Duration::from_micros(700);
const SHARE_OF_A_SERVER: Duration = Duration::from_millis(3);

/// How many frames it waits for the disk, at most.
const WAITS: u32 = 60;

#[derive(Default)]
struct Going {
    chunks: VecDeque<(i32, i32)>,
    rooms: CellsWriting,
    waited: u32,
}

/// See the module.
#[derive(Default)]
pub(crate) struct GentleSaves {
    going: Option<Going>,
    /// How many have ended, and what went wrong with the last one.
    done: u32,
    failed: Option<String>,
}

impl GentleSaves {
    /// Somebody has saved it all at once.
    pub fn overtaken(&mut self) {
        if self.going.take().is_some() {
            self.done += 1;
            self.failed = None;
        }
    }
}

impl IsoWorld {
    /// Begins a save, or joins the one there is. `with_map` is with the
    /// chunks. It is over when [`Self::has_saved`] says so of the number it
    /// gives.
    pub(crate) fn saves_gently(&mut self, with_map: bool) -> u32 {
        let chunks = self.streamer.as_ref().filter(|_| with_map).map(|s| s.chunks_in_maps());
        let going = self.gentle.going.get_or_insert_with(Going::default);
        if let Some(chunks) = chunks {
            going.chunks = chunks.into();
        }
        self.gentle.done + 1
    }

    pub(crate) fn has_saved(&self, number: u32) -> Option<Result<(), String>> {
        (self.gentle.done >= number).then(|| self.gentle.failed.clone().map_or(Ok(()), Err))
    }

    /// Goes on with the save there is.
    pub(crate) fn saves_on(&mut self, lua: &mut LuaManager) {
        let Some(mut going) = self.gentle.going.take() else { return };
        let until = Instant::now() + if shared_world::is_dedicated() { SHARE_OF_A_SERVER } else { SHARE };
        let more = || Instant::now() < until;
        if !going.chunks.is_empty() {
            let carried: Vec<_> = self.zombies.iter().filter_map(|z| z.carried_corpse()).collect();
            let chunks = &mut going.chunks;
            self.with_stream(|s, cell, ctx| {
                crate::world_drag::lying(cell, &carried, |cell| {
                    while let Some(at) = chunks.pop_front() {
                        s.save_loaded_chunk(at, cell, ctx);
                        if !more() {
                            break;
                        }
                    }
                });
            });
        }
        let written = going.chunks.is_empty() && with_world(|w| w.meta_grid.as_ref().is_none_or(|meta| meta.write_cells(&mut going.rooms, more)));
        let settled = self.files.as_ref().is_none_or(|files| files.is_idle()) || going.waited >= WAITS;
        going.waited += u32::from(written);
        if !(written && settled && more()) {
            self.gentle.going = Some(going);
            return;
        }
        let done = self.save_the_rest(lua, None, Some(going.rooms));
        self.gentle.done += 1;
        self.gentle.failed = done.err().map(|e| e.to_string());
    }
}
