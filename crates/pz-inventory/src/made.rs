//! The items and the containers that there are.
//!
//! An item knows the container it is in and the container its items; a bag,
//! its inside, and that the bag; a bottle and what it is filled with, the
//! same. When whoever had them goes, as a zombie does or the copy a chunk is
//! saved from, they would hold each other for ever. This goes round them all,
//! a few each time, and tells those that nobody else seems to hold.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use pz_entity::RuntimeEntryView;

use crate::item::{InventoryItem, ItemKind};
use crate::shared::{ContainerRef, ItemRef, SharedContainer};

/// In how many calls all of them are looked at, when they are many.
const ROUND: usize = 600;

struct Known<T> {
    all: Vec<Weak<RefCell<T>>>,
    at: usize,
}

impl<T> Known<T> {
    const fn new() -> Self {
        Self { all: Vec::new(), at: 0 }
    }

    /// The next ones. The room of those that are gone is given back.
    fn next(&mut self, least: usize) -> Vec<Rc<RefCell<T>>> {
        let many = least.max(self.all.len().div_ceil(ROUND)).min(self.all.len());
        let mut found = Vec::with_capacity(many);
        for _ in 0..many {
            if self.at >= self.all.len() {
                self.at = 0;
                self.all.shrink_to(self.all.len() * 2);
            }
            match self.all.get(self.at).map(Weak::upgrade) {
                Some(Some(one)) => {
                    found.push(one);
                    self.at += 1;
                }
                Some(None) => drop(self.all.swap_remove(self.at)),
                None => break,
            }
        }
        found
    }
}

thread_local! {
    static CONTAINERS: RefCell<Known<SharedContainer>> = const { RefCell::new(Known::new()) };
    static ITEMS: RefCell<Known<InventoryItem>> = const { RefCell::new(Known::new()) };
}

pub(crate) fn container(made: &ContainerRef) {
    let _ = CONTAINERS.try_with(|known| known.borrow_mut().all.push(Rc::downgrade(made)));
}

pub(crate) fn item(made: &ItemRef) {
    let _ = ITEMS.try_with(|known| known.borrow_mut().all.push(Rc::downgrade(made)));
}

/// Of the next ones, those that only their own things seem to hold: whether
/// it is so, the collector says.
pub fn loose() -> (Vec<Weak<RefCell<SharedContainer>>>, Vec<Weak<RefCell<InventoryItem>>>) {
    let containers = CONTAINERS.with_borrow_mut(|known| known.next(4));
    let items = ITEMS.with_borrow_mut(|known| known.next(16));
    (
        containers.iter().filter(|c| is_loose_container(c)).map(Rc::downgrade).collect(),
        items.iter().filter(|i| is_loose_item(i)).map(Rc::downgrade).collect(),
    )
}

/// `one` and the one that asks are held by no more than `pointing`.
fn only<T>(one: &Rc<T>, pointing: usize) -> bool {
    Rc::strong_count(one) <= pointing + 1
}

fn is_loose_container(this: &ContainerRef) -> bool {
    let Ok(body) = this.try_borrow() else { return false };
    // That of a bag goes with the bag.
    body.containing_item.is_none() && only(this, body.items.iter().filter(|item| is_in(item, this)).count())
}

fn is_in(item: &ItemRef, container: &ContainerRef) -> bool {
    item.try_borrow().is_ok_and(|item| item.container_slot().is_some_and(|c| Rc::ptr_eq(c, container)))
}

fn is_loose_item(this: &ItemRef) -> bool {
    let Ok(body) = this.try_borrow() else { return false };
    // One in a container goes with it.
    if body.container_slot().is_some() {
        return false;
    }
    let inside = match &body.kind {
        ItemKind::Container(bag) => bag.container.slot(),
        _ => None,
    };
    // Its inside knows it twice: what it is in, and whose inventory it is.
    let of_inside = inside.and_then(|inside| {
        let inside = inside.try_borrow().ok()?;
        let owners = [&inside.containing_item, &inside.inventory_container];
        Some(owners.into_iter().flatten().filter(|bag| Rc::ptr_eq(bag, this)).count())
    });
    let of_components = body.components.entry_slots().filter(|entry| {
        let RuntimeEntryView::Live { component, .. } = entry else { return false };
        component.try_borrow().is_ok_and(|c| {
            c.owner_slot().is_some_and(|owner| Rc::as_ptr(owner.erased_slot()) as *const () == Rc::as_ptr(this) as *const ())
        })
    });
    only(this, of_inside.unwrap_or(0) + of_components.count())
}
