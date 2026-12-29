//! Looking at the wounds of somebody who plays on another computer, and
//! treating them.

use crate::bind_character_sim::{character_value, chr_from_value, LuaGameCharacterRef};
use crate::expose::global;
use crate::{bind_body, bind_players};
use pz_kahlua::{NativeCall, Thread, Value};
use std::cell::RefCell;

/// `requestMedicalCheck`, `acceptMedicalCheck` and `rejectMedicalCheck`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Medical {
    Asks,
    Yes,
    No,
}

/// Between two players, by their places in this copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Care {
    Check { patient: usize, doctor: usize, what: Medical },
    /// A wound of theirs has been treated here.
    Treated { patient: usize, part: usize },
}

thread_local! {
    static CARES: RefCell<Vec<Care>> = const { RefCell::new(Vec::new()) };
}

pub fn take_cares() -> Vec<Care> {
    CARES.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

fn at(place: usize) -> Option<LuaGameCharacterRef> {
    bind_players::player(place).or_else(|| bind_players::other(place))
}

fn event(what: Medical) -> Option<&'static str> {
    match what {
        Medical::Asks => Some("RequestMedicalCheck"),
        Medical::Yes => Some("AcceptedMedicalCheck"),
        Medical::No => None,
    }
}

/// It has been asked or answered: the game's own windows go on from there.
pub fn check(thread: &mut Thread, patient: usize, doctor: usize, what: Medical) {
    let (Some(event), Some(patient), Some(doctor)) = (event(what), at(patient), at(doctor)) else { return };
    crate::chat::trigger_event(event, vec![character_value(&patient), character_value(&doctor)]);
    crate::chat::fire_pending_events(thread);
}

fn asked(c: &mut NativeCall<'_>, what: Medical) {
    let who = |v: Value| {
        let chr = chr_from_value(&v)?;
        let chr = chr.try_borrow().ok()?;
        Some((usize::try_from(chr.player.player_index).ok()?, chr.player.elsewhere))
    };
    let (Some((patient, far)), Some((doctor, too))) = (who(c.arg(0)), who(c.arg(1))) else { return };
    if far || too {
        CARES.with(|a| a.borrow_mut().push(Care::Check { patient, doctor, what }));
    } else {
        check(c.thread, patient, doctor, what);
    }
}

pub(crate) fn register(thread: &mut Thread) {
    for (name, what) in
        [("requestMedicalCheck", Medical::Asks), ("acceptMedicalCheck", Medical::Yes), ("rejectMedicalCheck", Medical::No)]
    {
        global(thread, name, move |c| {
            asked(c, what);
            Ok(0)
        });
    }
    global(thread, "syncBodyPart", |c| {
        if let Value::Object(o) = c.arg(0) {
            if let Some(part) = o.as_any().downcast_ref::<bind_body::BodyPartObject>() {
                let treated = part.chr.try_borrow().ok().filter(|p| p.player.elsewhere).map(|p| p.player.player_index);
                if let Some(patient) = treated.and_then(|p| usize::try_from(p).ok()) {
                    CARES.with(|a| a.borrow_mut().push(Care::Treated { patient, part: part.index }));
                }
            }
        }
        Ok(0)
    });
}
