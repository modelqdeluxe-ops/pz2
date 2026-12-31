//! The allocations the collector goes through. Each has a place in a list
//! while it lives and leaves it when it ends: nobody has to go through the
//! list looking for the dead. A game makes tens of thousands of tables a
//! second and keeps hundreds of thousands; going through them all, however
//! seldom, stopped it for a moment.

use std::cell::{BorrowMutError, Cell, RefCell, RefMut};
use std::rc::Rc;

use super::NodeId;
use crate::table::Table;
use crate::vm::{LuaClosure, NativeFunction, UpValue};

pub(crate) struct List<T> {
    nodes: Vec<Node<T>>,
    /// Places nobody has.
    free: Vec<u32>,
}

struct Node<T> {
    at: *const T,
    capture: Option<NodeId>,
}

impl<T> Default for List<T> {
    fn default() -> Self {
        List { nodes: Vec::new(), free: Vec::new() }
    }
}

impl<T> List<T> {
    fn add(&mut self, node: Node<T>) -> u32 {
        match self.free.pop() {
            Some(place) => {
                self.nodes[place as usize] = node;
                place
            }
            None => {
                self.nodes.push(node);
                self.nodes.len() as u32 - 1
            }
        }
    }

    fn remove(&mut self, place: u32) {
        self.nodes[place as usize].at = std::ptr::null();
        self.free.push(place);
    }

    /// Leaves only the places up to the last one alive.
    pub(crate) fn shrink(&mut self) {
        let used = self.nodes.iter().rposition(|n| !n.at.is_null()).map_or(0, |last| last + 1);
        self.nodes.truncate(used);
        self.nodes.shrink_to_fit();
        self.free.retain(|&place| (place as usize) < used);
        self.free.shrink_to_fit();
    }

    /// How many are alive.
    pub(crate) fn len(&self) -> usize {
        self.nodes.len() - self.free.len()
    }

    /// The most there have been at once.
    #[cfg(test)]
    pub(crate) fn places(&self) -> usize {
        self.nodes.len()
    }

    /// Another owner of each.
    pub(crate) fn owners(&self) -> impl Iterator<Item = (Rc<T>, Option<NodeId>)> + '_ {
        self.nodes.iter().filter(|n| !n.at.is_null()).map(|n| {
            // SAFETY: `list` took it from an `Rc`, and its place, which is
            // part of it, is the first of it to end.
            let owner = unsafe {
                Rc::increment_strong_count(n.at);
                Rc::from_raw(n.at)
            };
            (owner, n.capture)
        })
    }
}

/// What has a list of its own, one for each thread.
pub(crate) trait Listed: Sized + 'static {
    fn place(&self) -> &Place<Self>;
    /// Nothing if the thread is ending.
    fn with_list<R>(f: impl FnOnce(&mut List<Self>) -> R) -> Option<R>;
}

/// The place of an allocation in its list.
pub(crate) struct Place<T: Listed>(Cell<u32>, std::marker::PhantomData<*const T>);

const NOWHERE: u32 = u32::MAX;

impl<T: Listed> Place<T> {
    /// Of one the collector does not know of.
    pub(crate) const fn nowhere() -> Self {
        Place(Cell::new(NOWHERE), std::marker::PhantomData)
    }
}

impl<T: Listed> Drop for Place<T> {
    fn drop(&mut self) {
        let place = self.0.get();
        if place != NOWHERE {
            T::with_list(|list| list.remove(place));
        }
    }
}

/// The collector knows of `node` from now on.
pub(crate) fn list<T: Listed>(node: Rc<T>, capture: Option<NodeId>) -> Rc<T> {
    let at = Rc::as_ptr(&node);
    let place = T::with_list(|list| list.add(Node { at, capture }));
    node.place().0.set(place.unwrap_or(NOWHERE));
    node
}

macro_rules! listed {
    ($type:ty, $list:ident) => {
        thread_local! {
            static $list: RefCell<List<$type>> = const { RefCell::new(List { nodes: Vec::new(), free: Vec::new() }) };
        }
        impl Listed for $type {
            fn place(&self) -> &Place<Self> {
                &self.place
            }
            fn with_list<R>(f: impl FnOnce(&mut List<Self>) -> R) -> Option<R> {
                $list.try_with(|list| f(&mut list.borrow_mut())).ok()
            }
        }
    };
}

/// A `RefCell` with a [`Place`], which goes first.
macro_rules! listed_cell {
    ($name:ident, $type:ty, $list:ident) => {
        pub struct $name {
            place: Place<$name>,
            /// Whether [`changes`] counts what is done to it.
            watched: Cell<bool>,
            value: RefCell<$type>,
        }
        impl $name {
            /// One the collector does not know of.
            pub(crate) fn unlisted(value: $type) -> Rc<Self> {
                Rc::new($name { place: Place::nowhere(), watched: Cell::new(false), value: RefCell::new(value) })
            }

            // In front of those of the `RefCell`: nothing changes without
            // going through here.
            #[inline]
            pub(crate) fn try_borrow_mut(&self) -> Result<RefMut<'_, $type>, BorrowMutError> {
                if self.watched.get() {
                    CHANGES.set(CHANGES.get() + 1);
                }
                self.value.try_borrow_mut()
            }

            #[inline]
            pub(crate) fn borrow_mut(&self) -> RefMut<'_, $type> {
                self.try_borrow_mut().expect("already borrowed")
            }
        }
        impl std::ops::Deref for $name {
            type Target = RefCell<$type>;
            #[inline(always)]
            fn deref(&self) -> &RefCell<$type> {
                &self.value
            }
        }
        listed!($name, $list);
    };
}

thread_local!(static CHANGES: Cell<u64> = const { Cell::new(0) });

/// How many times a watched table has been, or may have been, changed.
#[inline]
pub(crate) fn changes() -> u64 {
    CHANGES.get()
}

impl TableCell {
    pub(crate) fn watch(&self) {
        self.watched.set(true);
    }
}

listed_cell!(TableCell, Table, TABLES);
listed_cell!(UpValueCell, UpValue, UPVALUES);
listed!(LuaClosure, CLOSURES);
listed!(NativeFunction, NATIVES);
