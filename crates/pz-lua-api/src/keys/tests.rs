use super::*;
use crate::bind_item_picker::tests::{setup, van};

#[test]
fn the_dead_drive_what_they_would_have_driven() {
    for (outfit, car, skin, yes) in [
        ("Police", "CarLightsPolice", 0, true),
        ("Police", "CarNormal", 0, false),
        ("Generic01", "PickUpVanLightsFire", 0, false),
        ("Ranger", "PickUpTruckLights", 0, true),
        ("Fossoil", "PickUpTruckLightsFossoil", 1, true),
        ("Postal", "StepVanMail", 0, true),
        ("Postal", "CarNormal", 0, false),
        ("Generic02", "CarTaxi", 0, true),
        ("Farmer", "PickupTruck", 0, true),
        ("Farmer", "CarSports", 0, false),
        ("Classy", "CarLuxury", 0, true),
        ("Redneck", "CarLuxury", 0, false),
        ("Classy", "SmallCar", 0, false),
        ("Biker", "CarNormal", 0, true),
        ("Generic01", "CarNormal", 0, true),
    ] {
        assert_eq!(suits(outfit, car, skin), yes, "{outfit} in {car}{skin}");
    }
}

#[test]
fn some_of_the_dead_carry_no_keys() {
    for outfit in ["InmateEscaped", "Naked", "HospitalPatient", "StripperBlack", "Swimmer"] {
        assert!(!carries_keys(Some(outfit), true), "{outfit}");
    }
    assert!(carries_keys(Some("Generic01"), false) && carries_keys(None, false));
    assert!(carries_keys(Some("Bandit"), true) && !carries_keys(Some("Bandit"), false));
}

#[test]
fn the_dead_have_the_key_of_where_they_lived_or_worked() {
    let rooms = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let home = rooms(&["bedroom", "livingroom", "kitchen", "bathroom"]);
    let shop = rooms(&["grocery", "storage"]);
    let station = rooms(&["policestorage", "cells"]);
    assert!(belongs(Some("Generic01"), &home) && !belongs(Some("Generic01"), &shop));
    assert!(belongs(Some("Chef"), &shop) && belongs(Some("Chef"), &home));
    assert!(belongs(Some("Police"), &station) && !belongs(Some("Police"), &home));
    assert!(!belongs(Some("Chef"), &station) && !belongs(None, &home));
}

#[test]
fn the_key_in_the_glove_box_opens_the_car() {
    let mut t = setup();
    crate::bind_vehicles::register(&mut t);
    let v = van(0);
    v.set_key_id(1234);
    {
        let mut st = v.st_mut();
        (st.color_hue, st.color_saturation, st.color_value) = (0.0, 1.0, 1.0);
    }
    in_glove_box(&mut t, &v).unwrap();
    // One only.
    in_glove_box(&mut t, &v).unwrap();
    let inside = glove_box(&v).unwrap();
    let mut keys = Vec::new();
    fn look(c: &ContainerRef, keys: &mut Vec<ItemRef>) {
        for i in c.borrow().items.clone() {
            match inventory_of(&i.borrow()) {
                Some(c) => look(&c, keys),
                None => keys.push(i.clone()),
            }
        }
    }
    look(&inside, &mut keys);
    assert_eq!(keys.len(), 1);
    let key = keys[0].borrow();
    assert_eq!((key.get_full_type().as_str(), key.get_key_id()), ("Base.CarKey", 1234));
    // Its colour is that of the paint, paler.
    assert!(key.custom_color && key.color_red > 0.99 && (key.color_green - 0.5).abs() < 0.01);
    assert_eq!(v.st().key_spawned, 1);
}
