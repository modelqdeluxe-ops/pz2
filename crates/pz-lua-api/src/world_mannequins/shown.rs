//! The mannequin that shows where the one somebody carries is about to be
//! put, and the way one that is there would be turned.
//!
//! Lua asks for them each frame, before the world is drawn; they wait here
//! for the renderer ([`take`]).

use super::*;
use pz_inventory::ItemKind;
use pz_kahlua::LuaResult;
use std::rc::Weak;

/// A mannequin that is not where, or as, the renderer thinks.
#[derive(Clone, Debug)]
pub struct Shown {
    pub object: IsoObjectRef,
    pub at: (i32, i32, i32),
    /// It is there already, and would only turn.
    pub there: bool,
    pub dir: Option<IsoDirections>,
}

type Carried = (Weak<RefCell<pz_inventory::InventoryItem>>, IsoObjectRef);

thread_local! {
    static SHOWN: RefCell<Vec<Shown>> = const { RefCell::new(Vec::new()) };
    /// The last one that was inside an item.
    static CARRIED: RefCell<Option<Carried>> = const { RefCell::new(None) };
}

/// What Lua asked for since the last time.
pub fn take() -> Vec<Shown> {
    SHOWN.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

pub(super) fn show(object: IsoObjectRef, at: (i32, i32, i32), dir: Option<IsoDirections>) {
    SHOWN.with(|s| s.borrow_mut().push(Shown { object, at, there: false, dir }));
}

pub(super) fn turn(object: IsoObjectRef, at: (i32, i32, i32), dir: IsoDirections) {
    SHOWN.with(|s| s.borrow_mut().push(Shown { object, at, there: true, dir: Some(dir) }));
}

/// `IsoMannequin.isMannequinSprite(sprite)`.
pub(super) fn is_mannequin(sprite: &str) -> bool {
    crate::bind_sprites::sprite_property(sprite, "CustomName").flatten().as_deref() == Some("Mannequin")
}

/// The mannequin that an item is. One that has never been put anywhere is
/// dressed now, and that is how it will be.
pub(super) fn of_item(t: &mut Thread, item: &ItemRef) -> LuaResult<Option<IsoObjectRef>> {
    let known = CARRIED.with(|c| {
        let c = c.borrow();
        let (of, object) = c.as_ref()?;
        of.upgrade().is_some_and(|of| Rc::ptr_eq(&of, item)).then(|| object.clone())
    });
    if known.is_some() {
        return Ok(known);
    }
    let (sprite, new) = {
        let i = item.try_borrow().map_err(|_| pz_kahlua::LuaError::runtime("moveable item is borrowed"))?;
        let ItemKind::Moveable(m) = &i.kind else { return Ok(None) };
        (m.world_sprite.clone(), i.byte_data.is_none())
    };
    if !is_mannequin(&sprite) {
        return Ok(None);
    }
    let Some(object) = moveable::bare(&sprite)? else { return Ok(None) };
    if !new {
        moveable::read_settings(&object, item)?;
    }
    moveable::start(t, &object, InitialSettings::Square { sprite_name: Some(&sprite), zone: None })?;
    if new {
        moveable::write_settings(&object, item)?;
    }
    CARRIED.with(|c| *c.borrow_mut() = Some((Rc::downgrade(item), object.clone())));
    Ok(Some(object))
}
