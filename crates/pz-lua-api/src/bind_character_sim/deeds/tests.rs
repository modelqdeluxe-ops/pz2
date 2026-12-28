use super::super::tests::{run, setup_with};
use pz_scripts::ScriptManager;

/// The mechanics window, the only one that sends a change to a character,
/// gets it back as the event it waits for.
#[test]
fn what_is_sent_to_a_character_comes_back_to_it() {
    let (mut t, chr, events) = setup_with(ScriptManager::new());
    crate::bind_blood_enums::register(&mut t);
    run(
        &mut t,
        "player:sendObjectChange(IsoObjectChange.MECHANIC_ACTION_DONE, { success = true })
         player:sendObjectChange('mechanicActionDone', 'success', false)
         player:setZombieKills(4)
         player:sendObjectChange(IsoObjectChange.ADD_ZOMBIE_KILL)",
    )
    .unwrap();
    assert_eq!(events.borrow()[..], ["OnMechanicActionDone true", "OnMechanicActionDone false"]);
    assert_eq!(chr.borrow().zombie_kills, 5);
}

/// Shouting is something the character does, until its state has seen it.
#[test]
fn a_shout_is_a_noise_and_a_gesture() {
    let (mut t, chr, _) = setup_with(ScriptManager::new());
    run(&mut t, "player:Callout(true)").unwrap();
    assert!(chr.borrow().environment.call_out);
}
