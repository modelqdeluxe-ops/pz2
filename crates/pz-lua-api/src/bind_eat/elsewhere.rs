//! What a player is heard doing on the computers of the others.

use std::collections::HashMap;

use pz_sound::emitter::{Order, ParentObject};

use super::*;
use crate::bind_players::SEATS;

/// Only for who has them.
const OWN: [&str; 2] = [player_sounds::HEART, "ZombieSurprisedPlayer"];

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// A step, and how fast (`CharacterMovementSpeed`) and with what bag.
    Step { speed: u8, bag: u8 },
    Order(Order),
}

thread_local! {
    static STEPS: RefCell<Vec<Heard>> = const { RefCell::new(Vec::new()) };
    /// The sounds that the others have been told of.
    static TOLD: RefCell<Vec<i64>> = const { RefCell::new(Vec::new()) };
    /// What those of the others are here.
    static THEIRS: RefCell<Vec<HashMap<i64, i64>>> = RefCell::new((0..SEATS).map(|_| HashMap::new()).collect());
}

fn me() -> Option<LuaGameCharacterRef> {
    crate::bind_players::player(0)
}

pub(super) fn step(chr: &LuaGameCharacterRef) {
    if (crate::shared_world::has_company() || crate::shared_world::is_guest()) && me().is_some_and(|m| Rc::ptr_eq(&m, chr)) {
        let (speed, bag) = { let c = chr.borrow(); (c.player.sound_movement_speed, c.player.sound_baggage_container) };
        STEPS.with(|s| s.borrow_mut().push(Heard::Step { speed: speed as u8, bag: bag as u8 }));
    }
}

/// What has been heard from this copy's player since the last time.
pub fn take_heard() -> Vec<Heard> {
    let Some(me) = me() else { return Vec::new() };
    let mut heard = STEPS.with(|s| std::mem::take(&mut *s.borrow_mut()));
    let voice = with_audio(&me, |a| a.emitter.clone());
    let burst = player_sounds::burst_emitter(&me);
    TOLD.with(|told| {
        let mut told = told.borrow_mut();
        for emitter in [voice, burst] {
            let orders = emitter.borrow_mut().orders.replace(Vec::new()).unwrap_or_default();
            for order in orders {
                match &order {
                    Order::Play { name, .. } if OWN.contains(&name.as_str()) => continue,
                    Order::Play { sound, .. } => told.push(*sound),
                    Order::Stop { sound } | Order::End { sound } | Order::Set { sound, .. } | Order::Volume { sound, .. }
                        if !told.contains(sound) => continue,
                    _ => {}
                }
                // Only the last of what is set over and over.
                if let (Order::Set { sound, name, .. }, Some(Heard::Order(Order::Set { sound: s, name: n, .. }))) = (&order, heard.last()) {
                    if sound == s && name == n {
                        heard.pop();
                    }
                }
                heard.push(Heard::Order(order));
            }
        }
        if told.len() > 64 {
            told.drain(..32);
        }
    });
    heard
}

/// The player at `place` is heard.
pub fn hear(place: usize, heard: Vec<Heard>) {
    let Some(chr) = crate::bind_players::other(place) else { return };
    let at = { let c = chr.borrow(); [c.vars.x, c.vars.y, c.vars.z] };
    player_sounds::is_as_it_is(&chr);
    THEIRS.with(|theirs| {
        let mut theirs = theirs.borrow_mut();
        let theirs = &mut theirs[place];
        for heard in heard {
            let order = match heard {
                Heard::Step { speed, bag } => {
                    {
                        let mut c = chr.borrow_mut();
                        c.player.sound_movement_speed = speed as _;
                        c.player.sound_baggage_container = bag as _;
                    }
                    let _ = footsteps::play(&chr, "HumanFootstepsCombined");
                    continue;
                }
                Heard::Order(order) => order,
            };
            with_emitter(&chr, |e, ctx| {
                e.set_pos(at[0], at[1], at[2]);
                match order {
                    Order::Play { sound, name } => {
                        theirs.retain(|_, here| e.is_playing(*here));
                        let here = e.play_sound_impl(&name, ParentObject::None, ctx);
                        theirs.insert(sound, here);
                    }
                    Order::Stop { sound } => drop(theirs.remove(&sound).map(|s| e.stop_sound(s, ctx))),
                    Order::End { sound } => drop(theirs.get(&sound).map(|s| e.stop_or_trigger_sound(*s, ctx))),
                    Order::Set { sound, name, value } => {
                        drop(theirs.get(&sound).map(|s| e.set_parameter_value_by_name(*s, &name, value, ctx)));
                    }
                    Order::Volume { sound, volume } => drop(theirs.get(&sound).map(|s| e.set_volume(*s, volume))),
                }
            });
        }
    });
}

/// Something done to the world, heard at its place by all.
pub fn take_done() -> Vec<(String, [f32; 3])> {
    crate::bind_audio::sound_system().borrow_mut().told.replace(Vec::new()).unwrap_or_default()
}

/// Nobody else is there any more.
pub fn alone() {
    crate::bind_audio::sound_system().borrow_mut().told = None;
    STEPS.with(|s| s.borrow_mut().clear());
    TOLD.with(|t| t.borrow_mut().clear());
    THEIRS.with(|t| t.borrow_mut().iter_mut().for_each(HashMap::clear));
    if let Some(me) = me() {
        for emitter in [with_audio(&me, |a| a.emitter.clone()), player_sounds::burst_emitter(&me)] {
            emitter.borrow_mut().orders = None;
        }
    }
}
