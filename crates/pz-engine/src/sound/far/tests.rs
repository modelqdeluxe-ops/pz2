use super::*;
use pz_core::save_trackers::HelicopterSave;

#[test]
fn nothing_wild_cries_in_a_town_of_the_first_weeks() {
    let heard = |hour, tame, n| cry(hour, tame, |_| n);
    assert_eq!(heard(12, false, 0), Some("MetaDogBark"));
    assert_eq!(heard(12, false, 1), Some("MetaScream"));
    assert_eq!(heard(12, false, 2), None);
    assert_eq!((heard(2, false, 2), heard(2, false, 3)), (Some("MetaOwl"), Some("MetaWolfHowl")));
    assert_eq!((heard(2, true, 2), heard(2, true, 3)), (None, None));
    assert_eq!(heard(2, true, 1), Some("MetaScream"));
}

#[test]
fn a_helicopter_with_nobody_to_look_for_goes_away() {
    let mut heli = Helicopter::default();
    assert_eq!(heli.think(ARRIVING, (0.0, 0.0), 0.1), Some(LEAVING));
    assert_eq!(heli.think(HOVERING, (0.0, 0.0), 0.1), Some(LEAVING));
    // Nobody hears it either, so it is gone.
    assert_eq!(heli.think(LEAVING, (0.0, 0.0), 0.1), None);
    let mut tracker = MetaTracker {
        helicopter: HelicopterSave { active: true, state: LEAVING, x: 1.0, y: 2.0 },
        ..Default::default()
    };
    heli.leave(&mut tracker);
    assert!(!tracker.helicopter.active);
    heli.come(&mut tracker);
    assert!(!tracker.helicopter.active, "there is nobody to come for");
}

#[test]
fn it_flies_straight_to_where_it_is_going() {
    let mut heli = Helicopter::default();
    heli.head_for((10.0, 10.0), (13.0, 14.0), 0.5);
    assert!((heli.step.0 - 0.3).abs() < 1e-6 && (heli.step.1 - 0.4).abs() < 1e-6);
    let far = around((100.0, 50.0), 500.0);
    assert!((distance_squared(far, (100.0, 50.0)).sqrt() - 500.0).abs() < 0.1);
}
