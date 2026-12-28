use super::*;
use pz_inventory::item::InventoryItem;
use pz_inventory::template::{ItemClass, ItemTemplate};
use std::cell::RefCell;
use std::rc::Rc;

fn thread() -> Thread {
    let mut t = Thread::new(pz_kahlua::TableRef::new());
    pz_kahlua::stdlib::install(&mut t, None).unwrap();
    crate::bind_java_util::register(&mut t);
    crate::bind_globals::register(&mut t);
    super::super::register(&mut t);
    t
}

fn make(class: ItemClass, name: &str) -> ItemRef {
    let mut t = ItemTemplate::new(class, "Base", name);
    t.display_name = name.into();
    Rc::new(RefCell::new(InventoryItem::create(Rc::new(t), 1)))
}

fn food(name: &str, stale: i32, rotten: i32) -> ItemRef {
    let item = make(ItemClass::Food, name);
    change_food(&item, |f| (f.off_age, f.off_age_max) = (stale, rotten));
    item
}

fn take(t: &mut Thread, new: &ItemRef, from: &ItemRef, flag: InputFlag, split: i32) {
    inherit(t, &Value::Nil, new, from, flag, split).unwrap();
}

/// The part that was left, rounded down, and the repairs with it.
#[test]
fn a_condition_goes_over_as_the_part_that_was_left() {
    let mut t = thread();
    let (old, new) = (make(ItemClass::Normal, "Old"), make(ItemClass::Normal, "New"));
    {
        let mut o = old.borrow_mut();
        (o.condition_max, o.condition, o.have_been_repaired) = (10, 7, 2);
        let mut n = new.borrow_mut();
        (n.condition_max, n.condition) = (15, 15);
    }
    take(&mut t, &new, &old, InputFlag::InheritCondition, 1);
    assert_eq!((new.borrow().condition, new.borrow().have_been_repaired), (10, 2));
}

/// Four slices of a pie are a fourth of it each.
#[test]
fn what_is_cut_up_shares_out_what_it_feeds() {
    let mut t = thread();
    let (pie, slice) = (food("Pie", 4, 7), food("Slice", 2, 4));
    change_food(&pie, |f| {
        (f.base_hunger, f.hung_change, f.calories) = (-0.8, -0.8, 1000.0);
        (f.age, f.poison_power, f.heat) = (6.0, 5, 1.6);
        f.spices = Some(vec!["Base.Salt".into()]);
    });
    take(&mut t, &slice, &pie, InputFlag::InheritFood, 4);
    let f = food_of(&slice).unwrap();
    assert_eq!((f.base_hunger, f.hung_change, f.calories), (-0.2, -0.2, 250.0));
    assert_eq!((f.poison_power, f.heat, f.spices), (5, 1.6, Some(vec!["Base.Salt".to_string()])));
    assert_eq!(f.age, 3.0, "as stale as the pie was");
}

#[test]
fn a_food_is_as_far_into_its_life_as_the_other_was() {
    let age = |of: f32, stale: i32, rotten: i32| {
        let (old, new) = (food("Old", 10, 20), food("New", stale, rotten));
        change_food(&old, |f| f.age = of);
        age_from(&new, &food_of(&old).unwrap());
        let age = food_of(&new).unwrap().age;
        age
    };
    assert_eq!(age(5.0, 4, 6), 2.0, "fresh");
    assert_eq!(age(12.0, 4, 6), 4.8, "stale");
    assert_eq!(age(20.0, 4, 6), 6.0, "rotten");
    assert_eq!(age(20.0, NEVER_SPOILS, NEVER_SPOILS), 0.0, "never spoils");
}

/// Half of what the first weighed.
#[test]
fn uses_weight_and_favourite_go_over() {
    let mut t = thread();
    let (old, new) = (make(ItemClass::Normal, "Old"), make(ItemClass::Normal, "New"));
    {
        let mut o = old.borrow_mut();
        (o.actual_weight, o.weight, o.favorite) = (3.0, 3.0, true);
    }
    take(&mut t, &new, &old, InputFlag::InheritWeight, 1);
    take(&mut t, &new, &old, InputFlag::InheritFavorite, 1);
    assert_eq!((new.borrow().actual_weight, new.borrow().weight, new.borrow().favorite), (1.5, 1.5, true));
}

#[test]
fn a_gun_keeps_what_was_loaded() {
    let gun = |chamber: bool| {
        let mut t = ItemTemplate::new(ItemClass::Weapon, "Base", "Gun");
        t.have_chamber = chamber;
        t.magazine_type = Some("Base.Clip".into());
        Rc::new(RefCell::new(InventoryItem::create(Rc::new(t), 1)))
    };
    let (old, new, open) = (gun(true), gun(true), gun(false));
    {
        let mut o = old.borrow_mut();
        o.current_ammo_count = 9;
        if let ItemKind::Weapon(w) = &mut o.kind {
            (w.round_chambered, w.contains_clip, w.is_jammed) = (true, true, true);
        }
    }
    let loaded = |i: &ItemRef| match &i.borrow().kind {
        ItemKind::Weapon(w) => (i.borrow().current_ammo_count, w.round_chambered, w.contains_clip, w.is_jammed),
        _ => panic!("not a weapon"),
    };
    ammunition_from(&new, &old);
    assert_eq!(loaded(&new), (9, true, true, true));
    ammunition_from(&open, &old);
    assert_eq!(loaded(&open), (9, false, true, true), "no chamber to keep a round in");
}

/// `setCooked(true)` leaves it as long on the fire as it takes.
#[test]
fn lua_can_mark_a_food_as_done() {
    let mut t = thread();
    let stew = food("Stew", 3, 6);
    t.globals().set_str("stew", item_value(&stew));
    let f = pz_kahlua::stdlib::load_string("stew:setCooked(true) stew:setHaveBeenRepaired(3)", Some("t"), t.globals().clone());
    assert!(t.pcall(&f.unwrap(), &[]).is_ok());
    let f = food_of(&stew).unwrap();
    assert!(f.cooked && f.cooking_time >= f.minutes_to_cook && f.minutes_to_cook > 0.0);
    assert_eq!(stew.borrow().have_been_repaired, 3);
}
