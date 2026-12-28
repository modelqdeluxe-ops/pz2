//! `zombie.iso.FishSchoolManager` Lua binding: `FishSchoolManager.getInstance()`,
//! what Lua asks of it, and the splashes of the fish of the loaded water.

use crate::bind_world::{look_at_world, with_world};
use crate::expose::{expose_class, int_arg};
use pz_kahlua::value::LuaObject;
use pz_kahlua::{Thread, Value};
use pz_world::fish_school::FishSchoolManager;
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub const FISH_SCHOOL_MANAGER_CLASS: &str = "zombie.iso.FishSchoolManager";

struct FishSchoolManagerObject;

impl LuaObject for FishSchoolManagerObject {
    fn class_name(&self) -> &str {
        FISH_SCHOOL_MANAGER_CLASS
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

thread_local! {
    static MANAGER: RefCell<FishSchoolManager> = RefCell::new(FishSchoolManager::default());
    static POINTS: RefCell<Points> = RefCell::default();
    static INSTANCE: Value = Value::Object(Rc::new(FishSchoolManagerObject));
}

fn with_manager<R>(f: impl FnOnce(&mut FishSchoolManager) -> R) -> R {
    MANAGER.with(|m| {
        let mut m = m.borrow_mut();
        m.abundance = f64::from(crate::bind_sandbox::current_int("FishAbundance").unwrap_or(5)) / 5.0;
        f(&mut m)
    })
}

/// `getCurrentGameTimeInMinutes()`.
fn minutes() -> i32 {
    (crate::bind_climate::shared_game_time().borrow().calendar_time_in_millis() / 60_000) as i32
}

/// The world of the save whose `fishingData.bin` is `saved` begins.
pub fn init(t: &Thread, saved: Option<&[u8]>) {
    let no_fish = no_fish_zones(t);
    with_manager(|m| {
        m.no_fish = no_fish;
        m.init(saved, minutes());
    });
    POINTS.with(|p| *p.borrow_mut() = Points::default());
}

/// `Fishing.NoFishZones`.
fn no_fish_zones(t: &Thread) -> Vec<[i32; 4]> {
    let Value::Table(zones) = crate::item_tooltip::chr::static_field(t, "Fishing", "NoFishZones") else {
        return Vec::new();
    };
    let corners = |zone: &Value| {
        let Value::Table(zone) = zone else { return None };
        let of = |name: &str| Some(zone.get_str(name).as_num()? as i32);
        Some([of("x1")?, of("y1")?, of("x2")?, of("y2")?])
    };
    zones.try_entries().unwrap_or_default().iter().filter_map(|(_, z)| corners(z)).collect()
}

pub fn reset() {
    MANAGER.with(|m| *m.borrow_mut() = FishSchoolManager::default());
    POINTS.with(|p| *p.borrow_mut() = Points::default());
}

/// What `fishingData.bin` holds.
pub fn save() -> Vec<u8> {
    with_manager(|m| m.save())
}

/// The squares of the loaded water where fish gather, by chunk.
#[derive(Default)]
struct Points {
    chunks: HashMap<(i32, i32), Vec<(i32, i32)>>,
    /// The places they were looked for with.
    seed: i32,
    minute: i32,
}

/// `update()`: `frames` is how many sixtieths of a second have gone by.
pub fn update(frames: f32) {
    let now = minutes();
    with_world(|w| {
        with_manager(|m| m.update(now, w.meta_grid.as_mut()));
        POINTS.with(|p| {
            let mut points = p.borrow_mut();
            let all = with_manager(|m| {
                let other = m.seed() != points.seed || points.minute != now;
                points.seed = m.seed();
                points.minute = now;
                other
            });
            if let Some(cell) = w.cell.as_ref() {
                points.look(cell, all);
            }
        });
    });
    let splashes = POINTS.with(|p| {
        let points = p.borrow();
        look_at_world(|w| {
            with_manager(|m| {
                let of = points.chunks.values().flatten();
                of.filter_map(|&(x, y)| m.splash(x, y, frames, w.meta_grid.as_ref())).collect::<Vec<_>>()
            })
        })
    });
    for (x, y) in splashes {
        if water(x, y) {
            crate::bind_world::start_water_splash(x, y, 0, false, None);
        }
    }
}

fn water(x: i32, y: i32) -> bool {
    let Ok(sprites) = crate::bind_sprites::manager() else { return false };
    let Ok(sprites) = sprites.try_borrow() else { return false };
    let flag = sprites.tables.flag.water;
    look_at_world(|w| {
        let square = w.cell.as_ref()?.get_grid_square(x, y, 0)?;
        let there = square.try_borrow().ok()?.has(flag);
        Some(there)
    }) == Some(true)
}

impl Points {
    /// The chunks that came or went since the last time; all of them if
    /// `again`.
    fn look(&mut self, cell: &pz_world::IsoCell, again: bool) {
        if again {
            self.chunks.clear();
        } else if self.chunks.len() == cell.chunks.len() {
            return;
        }
        self.chunks.retain(|at, _| cell.chunks.contains_key(at));
        let Ok(sprites) = crate::bind_sprites::manager() else { return };
        let Ok(sprites) = sprites.try_borrow() else { return };
        let flag = sprites.tables.flag.water;
        for (at, chunk) in &cell.chunks {
            if self.chunks.contains_key(at) {
                continue;
            }
            let squares = chunk.squares().filter_map(|s| {
                let s = s.try_borrow().ok()?;
                (s.z == 0 && s.has(flag)).then_some((s.x, s.y))
            });
            let stirred = with_manager(|m| squares.filter(|p| m.stirs(p.0, p.1)).collect());
            self.chunks.insert(*at, stirred);
        }
    }
}

pub fn add_sound_noise(x: i32, y: i32, radius: i32) {
    with_manager(|m| m.add_sound_noise(x, y, radius));
}

pub fn register(thread: &mut Thread) {
    let b = expose_class(thread, FISH_SCHOOL_MANAGER_CLASS, None);
    b.static_fn("getInstance", |c| Ok(c.push(INSTANCE.with(Clone::clone))));
    b.method("init", |c| {
        init(c.thread, None);
        Ok(0)
    });
    // The world does it.
    b.method("update", |_| Ok(0));
    b.method("updateSeed", |_| {
        with_manager(FishSchoolManager::update_seed);
        Ok(0)
    });
    b.method("generateSeed", |_| {
        with_manager(FishSchoolManager::generate_seed);
        Ok(0)
    });
    b.method("getFishAbundance", |c| {
        let (x, y) = (int_arg(c, 1), int_arg(c, 2));
        let fish = look_at_world(|w| with_manager(|m| m.abundance_at(x, y, w.meta_grid.as_ref())));
        Ok(c.push(fish))
    });
    b.method("getTrashAbundance", |c| {
        let (x, y) = (int_arg(c, 1), int_arg(c, 2));
        Ok(c.push(with_manager(|m| m.trash_at(x, y))))
    });
    b.method("catchFish", |c| {
        let (x, y) = (int_arg(c, 1), int_arg(c, 2));
        with_world(|w| {
            if let Some(meta) = w.meta_grid.as_mut() {
                with_manager(|m| m.catch_fish(x, y, meta));
            }
        });
        Ok(0)
    });
    b.method("addChum", |c| {
        let (x, y, force) = (int_arg(c, 1), int_arg(c, 2), int_arg(c, 3));
        with_manager(|m| m.add_chum(x, y, force));
        Ok(0)
    });
    b.method("addSoundNoise", |c| {
        let (x, y, radius) = (int_arg(c, 1), int_arg(c, 2), int_arg(c, 3));
        add_sound_noise(x, y, radius);
        Ok(0)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pz_kahlua::TableRef;

    #[test]
    fn fishing_asks_for_the_fish_of_a_place() {
        let mut t = Thread::new(TableRef::new());
        pz_kahlua::stdlib::install(&mut t, None).unwrap();
        register(&mut t);
        init(&t, None);
        let f = pz_kahlua::stdlib::load_string(
            r#"
            local fsm = FishSchoolManager.getInstance()
            local most, x, y = 0, 0, 0
            for i = 100, 140 do for j = 100, 140 do
                local n = fsm:getFishAbundance(i, j)
                if n > most then most, x, y = n, i, j end
            end end
            local trash = fsm:getTrashAbundance(x, y)
            fsm:addSoundNoise(x, y, 12)
            return most, trash, fsm:getFishAbundance(x, y)
            "#,
            Some("fish_school_lua"),
            t.globals().clone(),
        )
        .unwrap();
        let r = t.pcall(&f, &[]).unwrap();
        let n = |i: usize| r[i].as_num().unwrap();
        assert!(n(0) > 0.0);
        assert!((0.05..=0.55).contains(&n(1)));
        assert_eq!(n(2), 0.0);
        reset();
    }
}
