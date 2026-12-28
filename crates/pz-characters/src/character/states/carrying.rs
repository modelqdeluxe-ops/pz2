//! A body carried around: what the player does with one in the hands
//! (`PlayerDraggingCorpse`), and the body on its way out of a window, over a
//! fence or into a container (`GrappledThrownOutWindowState`,
//! `GrappledThrownOverFenceState`, `GrappledThrownIntoContainerState`).
//!
//! The classes' names are the game's; what they do is what the animations
//! ask of them.

use pz_anim::{AnimEventRecord, AnimationVariableSource};

use super::ids;
use crate::character::state::{State, StateCx, StateId, StateRef};
use crate::character::{GameCharacter, SimEvent};

/// The flag their animations raise while the feet have to stay.
const STILL: &str = "BlockMovement";
/// One voice at a time, as in the other states.
const VOICE: &str = "PlayerVoiceSound";

pub struct PlayerDraggingCorpse;

impl<I: 'static> State<I> for PlayerDraggingCorpse {
    fn id(&self) -> StateId {
        ids::PLAYER_DRAGGING_CORPSE
    }
    fn execute(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.vars.block_movement = owner.get_variable_boolean(STILL);
    }
    fn exit(&self, owner: &mut GameCharacter<I>, _cx: &mut StateCx<'_, I>) {
        owner.vars.block_movement = false;
        owner.clear_variable(VOICE);
    }
    fn anim_event(&self, owner: &mut GameCharacter<I>, cx: &mut StateCx<'_, I>, e: &AnimEventRecord) {
        let name = e.event.event_name.as_str();
        let param = e.event.parameter_value.as_deref().unwrap_or("");
        if name.eq_ignore_ascii_case("PlayerVoiceSound") {
            if owner.is_player() && !owner.get_variable_boolean(VOICE) {
                owner.set_variable_bool(VOICE, true);
                cx.ctx.event(SimEvent::PlayerVoiceSoundNamed(param.to_string()));
            }
        } else if name.eq_ignore_ascii_case("GrapplerRandomGrunt") && owner.is_player() {
            // One of a list, now and then.
            let grunts: Vec<&str> = param.split(',').map(str::trim).filter(|g| !g.is_empty()).collect();
            let pick = cx.ctx.rand_next(2 * grunts.len().max(1) as i32) as usize;
            if let Some(grunt) = grunts.get(pick) {
                cx.ctx.event(SimEvent::PlayerVoiceSoundNamed(grunt.to_string()));
            }
        }
    }
}

/// A body that flies: nothing stops it.
pub struct Thrown(StateId);

impl<I: 'static> State<I> for Thrown {
    fn id(&self) -> StateId {
        self.0
    }
    fn is_ignore_collide(&self, _owner: &GameCharacter<I>, _from: (i32, i32, i32), _to: (i32, i32, i32)) -> bool {
        true
    }
}

static DRAGGING: PlayerDraggingCorpse = PlayerDraggingCorpse;
static OUT_WINDOW: Thrown = Thrown(ids::GRAPPLED_THROWN_OUT_WINDOW);
static OVER_FENCE: Thrown = Thrown(ids::GRAPPLED_THROWN_OVER_FENCE);
static INTO_CONTAINER: Thrown = Thrown(ids::GRAPPLED_THROWN_INTO_CONTAINER);

pub fn all<I: 'static>() -> Vec<StateRef<I>> {
    vec![&DRAGGING, &OUT_WINDOW, &OVER_FENCE, &INTO_CONTAINER]
}

impl<I: 'static> GameCharacter<I> {
    /// Whether it is a body in the air.
    pub fn is_thrown_body(&self) -> bool {
        [ids::GRAPPLED_THROWN_OUT_WINDOW, ids::GRAPPLED_THROWN_OVER_FENCE, ids::GRAPPLED_THROWN_INTO_CONTAINER]
            .iter()
            .any(|s| self.is_current_state_id(*s))
    }
}
