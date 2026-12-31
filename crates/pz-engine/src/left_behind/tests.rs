use super::*;
use std::rc::Rc;

use pz_inventory::{shared, InventoryItem, ItemClass, ItemTemplate};
use pz_world::floor_item::FloorItem;
use pz_world::floor_object::FloorObject;
use pz_world::objects::{IsoObject, IsoWorldInventoryObject, ObjectKind};
use pz_world::ObjectSlot;

/// A square with `n` objects, each pointing at it.
fn square(n: usize, kind: impl Fn() -> ObjectKind) -> SquareSlot {
    pz_lua_api::component_gc::install_observers();
    let slot = SquareSlot::new(IsoGridSquare::new(1, 2, 0));
    for _ in 0..n {
        let object = ObjectSlot::new(IsoObject::new(1, kind(), None));
        let mut old = Default::default();
        object.owner_slot().borrow_mut().replace_square(Some(&slot.ref_handle()), &mut old);
        slot.borrow_mut().objects.push(object);
    }
    slot
}

fn floor_item() -> ObjectKind {
    let bag = shared::new_item(InventoryItem::create(Rc::new(ItemTemplate::new(ItemClass::Container, "Base", "Bag")), 1));
    ObjectKind::WorldInventory(FloorObject::new(IsoWorldInventoryObject {
        xoff: 0.0,
        yoff: 0.0,
        zoff: 0.0,
        offset_x: 0.0,
        offset_y: 0.0,
        item: FloorItem::retain(&bag),
        drop_time: 0.0,
        ignore_remove_sandbox: false,
        extended_placement: false,
    }))
}

fn weak(slot: &SquareSlot) -> Left {
    Rc::downgrade(&slot.ref_handle())
}

#[test]
fn a_square_left_behind_ends_with_its_objects() {
    let slot = square(3, || ObjectKind::Object);
    let (gone, object) = (weak(&slot), Rc::downgrade(slot.borrow().objects[0].owner_slot()));
    // They hold each other: dropping it does nothing.
    drop(slot);
    assert_eq!((gone.strong_count(), object.strong_count()), (3, 1));
    // The chunk gives it twice, as it does with one it has just taken.
    let slot = SquareSlot::retain(&gone.upgrade().unwrap());
    add(vec![SquareSlot::retain(&slot.ref_handle()), slot]);
    step();
    assert_eq!((gone.strong_count(), object.strong_count()), (0, 0));
}

#[test]
fn what_lies_on_the_floor_goes_too() {
    let slot = square(2, floor_item);
    let list = slot.borrow().world_objects.clone();
    slot.borrow().objects.iter().for_each(|o| list.borrow_mut().push_object(o.owner_slot()));
    drop(list);
    let (gone, object) = (weak(&slot), Rc::downgrade(slot.borrow().objects[1].owner_slot()));
    add(vec![slot]);
    step();
    assert_eq!((gone.strong_count(), object.strong_count()), (0, 0));
}

#[test]
fn one_that_a_script_holds_waits_for_it() {
    let slot = square(2, || ObjectKind::Object);
    let gone = weak(&slot);
    let held = slot.borrow().objects[0].ref_handle();
    add(vec![slot]);
    step();
    // It is whole, and the object still knows where it is.
    let at = held.borrow().square_slot().cloned().unwrap();
    assert_eq!((at.borrow().x, at.borrow().objects.len()), (1, 2));
    drop(at);
    (0..ASK_AGAIN * 2).for_each(|_| step());
    assert!(gone.strong_count() != 0);
    drop(held);
    (0..ASK_AGAIN * 4).for_each(|_| step());
    assert_eq!(gone.strong_count(), 0);
}

#[test]
fn many_take_several_frames_and_leaving_the_game_takes_them_all() {
    let all: Vec<_> = (0..500).map(|_| square(2, || ObjectKind::Object)).collect();
    let gone: Vec<_> = all.iter().map(weak).collect();
    add(all);
    step();
    assert!(gone.iter().filter(|g| g.strong_count() == 0).count() >= GROUP);
    finish();
    assert!(gone.iter().all(|g| g.strong_count() == 0));
}
