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

/// A square with a crate with something in it, that a script has opened.
fn square_with_crate() -> (SquareSlot, shared::ContainerRef) {
    let slot = square(1, || ObjectKind::Object);
    let object = slot.borrow().objects[0].ref_handle();
    let inside = shared::SharedContainer::new(0, "crate").into_ref();
    shared::observe_container(&inside);
    shared::add_item(&inside, &shared::new_item(InventoryItem::create(Rc::new(ItemTemplate::new(ItemClass::Normal, "Base", "Nails")), 1)));
    object.borrow_mut().runtime_containers =
        Some(pz_world::object_containers::RuntimeContainers { main: Some(inside.clone()), secondary: Vec::new() });
    let value = pz_lua_api::bind_world_object::object_value(&object).unwrap();
    pz_lua_api::bind_item_container::set_parent(&inside, value.clone());
    assert!(pz_lua_api::bind_item_container::parent_of(&inside.borrow()).raw_equals(&value));
    // As every frame does when it ends.
    pz_inventory::component_host::drain_retired_components();
    pz_lua_api::component_gc::retry_pending();
    (slot, inside)
}

#[test]
fn a_full_container_goes_with_its_furniture() {
    let (slot, inside) = square_with_crate();
    let (gone, things) = (weak(&slot), Rc::downgrade(&inside));
    drop(inside);
    add(vec![slot]);
    step();
    assert_eq!((gone.strong_count(), things.strong_count()), (0, 0));
}

#[test]
fn a_corpse_that_somebody_looked_at_goes_with_what_it_carried() {
    let slot = square(1, || ObjectKind::Object);
    let mut body = pz_world::save::visual::IsoDeadBody::for_tests(1.0, 2.0, 0.0);
    body.container = Some(pz_inventory::container::ItemContainer::new(Some("inventorymale")));
    let body = Rc::new(RefCell::new(body));
    slot.borrow_mut().push_corpse(body.clone());
    let things = body.borrow_mut().runtime_container().unwrap();
    shared::add_item(&things, &shared::new_item(InventoryItem::create(Rc::new(ItemTemplate::new(ItemClass::Normal, "Base", "Nails")), 1)));
    let value = pz_lua_api::bind_dead_body::dead_body_value(&body);
    pz_lua_api::bind_item_container::set_parent(&things, value);
    pz_inventory::component_host::drain_retired_components();
    let (gone, carried) = (Rc::downgrade(&body), Rc::downgrade(&things));
    drop((body, things));
    add(vec![slot]);
    step();
    assert_eq!((gone.strong_count(), carried.strong_count()), (0, 0));
}

#[test]
fn an_open_container_keeps_its_furniture() {
    let (slot, inside) = square_with_crate();
    let gone = weak(&slot);
    add(vec![slot]);
    (0..ASK_AGAIN * 2).for_each(|_| step());
    // Nobody holds the object's Lua value: it is made again.
    let parent = pz_lua_api::bind_item_container::parent_of(&inside.borrow());
    assert!(!parent.is_nil() && parent.raw_equals(&pz_lua_api::bind_item_container::parent_of(&inside.borrow())));
    assert_eq!(gone.upgrade().unwrap().borrow().objects.len(), 1);
    drop((parent, inside));
    (0..ASK_AGAIN * 4).for_each(|_| step());
    assert_eq!(gone.strong_count(), 0);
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

#[test]
fn one_that_waits_long_does_not_keep_the_others_waiting() {
    let make = || {
        let slot = square(1, || ObjectKind::Object);
        let held = slot.borrow().objects[0].ref_handle();
        (weak(&slot), slot, held)
    };
    let (first, slot, _kept) = make();
    add(vec![slot]);
    // Asked about twice: the next time is far.
    (0..ASK_AGAIN * 3 + 2).for_each(|_| step());
    let (second, slot, held) = make();
    add(vec![slot]);
    step();
    drop(held);
    (0..ASK_AGAIN + 1).for_each(|_| step());
    assert_eq!((first.strong_count() != 0, second.strong_count()), (true, 0));
}

#[test]
fn a_copy_that_nobody_keeps_goes_with_its_bags_and_one_in_use_stays() {
    pz_lua_api::component_gc::install_observers();
    let new = |class| shared::new_item(InventoryItem::create(Rc::new(ItemTemplate::new(class, "Base", "Thing")), 1));
    let inside_of = |bag: &shared::ItemRef| match &bag.borrow().kind {
        pz_inventory::item::ItemKind::Container(bag) => bag.container.slot().unwrap().clone(),
        _ => unreachable!(),
    };
    let crate_ = shared::SharedContainer::new(0, "crate").into_ref();
    let bag = new(ItemClass::Container);
    shared::add_item(&inside_of(&bag), &new(ItemClass::Normal));
    shared::add_item(&crate_, &bag);
    // What saving a chunk does: a copy with another bag, and it is dropped.
    let copy = crate_.borrow().deep_clone();
    let copied = copy.borrow().items[0].clone();
    let gone = (Rc::downgrade(&copy), Rc::downgrade(&copied), Rc::downgrade(&inside_of(&copied)));
    drop((copy, copied));
    // And a bag alone, as that of a zombie that is gone.
    let alone = new(ItemClass::Container);
    shared::add_item(&inside_of(&alone), &new(ItemClass::Normal));
    let thing = Rc::downgrade(&inside_of(&alone).borrow().items[0]);
    drop(alone);
    drop(bag);
    // Those just made are kept until the end of the frame.
    pz_inventory::component_host::drain_retired_components();
    pz_lua_api::component_gc::retry_pending();
    assert!(gone.0.strong_count() != 0 && gone.1.strong_count() != 0 && thing.strong_count() != 0);
    (0..20).for_each(|_| step());
    assert_eq!((gone.0.strong_count(), gone.1.strong_count(), gone.2.strong_count(), thing.strong_count()), (0, 0, 0, 0));
    // The one in use has all it had.
    let bag = crate_.borrow().items[0].clone();
    assert_eq!(inside_of(&bag).borrow().items.len(), 1);
}
