//! What is heard of the others, and of what they do.

use pz_lua_api::bind_eat::elsewhere::{self, Heard};
use pz_lua_api::bind_players;
use pz_sound::emitter::Order;

use super::wire::Wire;

/// Something heard, and where.
pub type Done = (String, (f32, f32, f32));

/// Farther than this nothing is heard.
const FAR: f32 = 150.0;

impl Wire for Heard {
    fn put(&self, out: &mut Vec<u8>) {
        match self {
            Heard::Step { speed, bag } => (0u8, *speed, *bag).put(out),
            Heard::Order(Order::Play { sound, name }) => (1u8, *sound, name.clone()).put(out),
            Heard::Order(Order::Stop { sound }) => (2u8, *sound).put(out),
            Heard::Order(Order::End { sound }) => (3u8, *sound).put(out),
            Heard::Order(Order::Set { sound, name, value }) => (4u8, *sound, (name.clone(), *value)).put(out),
            Heard::Order(Order::Volume { sound, volume }) => (5u8, *sound, *volume).put(out),
        }
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let kind = u8::get(from)?;
        if kind == 0 {
            return Some(Heard::Step { speed: Wire::get(from)?, bag: Wire::get(from)? });
        }
        let sound = i64::get(from)?;
        Some(Heard::Order(match kind {
            1 => Order::Play { sound, name: Wire::get(from)? },
            2 => Order::Stop { sound },
            3 => Order::End { sound },
            4 => {
                let (name, value) = Wire::get(from)?;
                Order::Set { sound, name, value }
            }
            5 => Order::Volume { sound, volume: Wire::get(from)? },
            _ => return None,
        }))
    }
}

/// What this copy's player has been heard doing, and what has been heard of
/// what they did to the world.
pub fn news() -> (Vec<Heard>, Vec<Done>) {
    let done = elsewhere::take_done().into_iter().map(|(name, [x, y, z])| (name, (x, y, z)));
    (elsewhere::take_heard(), done.collect())
}

pub fn done(done: &[Done]) {
    let Some(me) = bind_players::player(0) else { return };
    let (x, y) = { let me = me.borrow(); (me.vars.x, me.vars.y) };
    let system = pz_lua_api::bind_audio::sound_system();
    let mut system = system.borrow_mut();
    for (name, at) in done.iter().filter(|(_, at)| (at.0 - x).hypot(at.1 - y) < FAR) {
        system.play_from_another(name, [at.0, at.1, at.2]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_heard_travels() {
        let all = vec![
            Heard::Step { speed: 2, bag: 1 },
            Heard::Order(Order::Play { sound: 1 << 40, name: "AxeHit".into() }),
            Heard::Order(Order::Set { sound: 7, name: "CharacterVoicePitch".into(), value: -2.5 }),
            Heard::Order(Order::Volume { sound: 7, volume: 0.5 }),
            Heard::Order(Order::End { sound: 7 }),
            Heard::Order(Order::Stop { sound: 7 }),
        ];
        assert_eq!(Vec::<Heard>::from_bytes(&all.to_bytes()), Some(all));
    }
}
