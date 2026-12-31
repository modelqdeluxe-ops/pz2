//! `zombie.iso.objects.IsoDeadBody` exposed to Lua.
//!
//! A userdata owns one real corpse ([`DeadBodyRef`], the object in its
//! square's `staticMovingObjects`); while it lives, the same corpse gives
//! the same Lua object, so Lua `==` is Java identity.
//!
//! Bound: what vanilla Lua calls on a corpse in the inventory pane
//! (`refreshBackpacks`), the grab-corpse menu and the transfer action.
//! TODO(port): the rest of `IsoDeadBody` (`getModData`, highlights,
//! `isFakeDead`, reanimation, the hand items and the grappling calls).

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use pz_kahlua::{LuaError, LuaObject, LuaResult, NativeCall, Thread, Value};
use pz_characters::worn_items::WornItems;
use pz_inventory::shared::{ItemRef, SharedContainer};
use pz_scripts::ScriptResult;
use pz_world::dead_body::inventory::CorpseInventory;
use pz_world::save::visual::DeadBodyRef;

use crate::bind_characters::{shared_characters, LuaItem};
use crate::bind_registry::{java_error, shared_script_manager};
use crate::expose::{expose_class, int_arg, num_arg, ClassBuilder};

pub const ISO_DEAD_BODY: &str = "zombie.iso.objects.IsoDeadBody";
pub(crate) const ISO_MOVING_OBJECT: &str = "zombie.iso.IsoMovingObject";

pub struct LuaDeadBody {
    pub body: DeadBodyRef,
    /// `setOutlineHighlight` and the like: the one whose things are looked at.
    pub(crate) outline: RefCell<pz_world::objects::ObjectOutlineState>,
}

impl LuaObject for LuaDeadBody {
    fn class_name(&self) -> &str {
        ISO_DEAD_BODY
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn super_classes(&self) -> &[&'static str] {
        &[ISO_MOVING_OBJECT, "zombie.iso.IsoObject", "zombie.entity.GameEntity"]
    }
}

thread_local! {
    static USERDATA: RefCell<HashMap<usize, Weak<LuaDeadBody>>> = RefCell::new(HashMap::new());
}

/// The Lua object of `body` (one per corpse while it lives).
pub fn dead_body_value(body: &DeadBodyRef) -> Value {
    let key = Rc::as_ptr(body) as usize;
    let value = USERDATA.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(v) = cache.get(&key).and_then(Weak::upgrade) {
            if Rc::ptr_eq(&v.body, body) {
                return v;
            }
        }
        if cache.len() == cache.capacity() {
            cache.retain(|_, v| v.strong_count() != 0);
        }
        let v = Rc::new(LuaDeadBody { body: body.clone(), outline: RefCell::default() });
        cache.insert(key, Rc::downgrade(&v));
        v
    });
    Value::Object(value)
}

/// The colour a corpse is outlined in for `player`, and whether it blinks.
/// `now` is when the interface last drew and updated: an outline it asked
/// for in passing lasts as long as it goes on asking.
pub fn outline_of(body: &DeadBodyRef, player: usize, now: (i64, i64)) -> Option<(u32, bool)> {
    USERDATA.with(|cache| {
        let known = cache.borrow().get(&(Rc::as_ptr(body) as usize))?.upgrade()?;
        let mut outline = known.outline.try_borrow_mut().ok()?;
        let shown = outline.shown(player, true)?;
        let blinks = outline.is_blink(player);
        outline.render_last(player, true, now);
        if outline.painted_once & (1 << player) != 0 {
            outline.set_painted(Some(player), false, false);
        }
        Some((shown, blinks))
    })
}

/// A corpse that leaves with its square. Once somebody has looked at its
/// things, they know whose they are and it would stay for them: they forget
/// it, if nobody has them in hand. What it carried is given to be let go too.
pub fn leaves(body: &DeadBodyRef) -> Option<Weak<RefCell<SharedContainer>>> {
    let things = body.try_borrow().ok()?.known_container()?;
    let mut inside = things.try_borrow_mut().ok()?;
    let pointing = inside.items.iter().filter(|i| {
        i.try_borrow().is_ok_and(|i| i.container_slot().is_some_and(|c| Rc::ptr_eq(c, &things)))
    });
    // The corpse's, and the one here.
    let alone = Rc::strong_count(&things) == pointing.count() + 2;
    let parent = inside.parent.take_if(|p| {
        alone && p.downcast_ref::<crate::bind_item_container::LuaRef>().is_some_and(|p| {
            matches!(&p.0, Value::Object(o) if o.as_any().is::<LuaDeadBody>() && Rc::strong_count(o) == 1)
        })
    });
    drop(inside);
    drop(parent);
    Some(Rc::downgrade(&things))
}

/// The corpse behind a Lua value, if it is an `IsoDeadBody`.
pub fn dead_body_of(v: &Value) -> Option<DeadBodyRef> {
    match v {
        Value::Object(o) => o.as_any().downcast_ref::<LuaDeadBody>().map(|b| b.body.clone()),
        _ => None,
    }
}

const BODY_ID: &str = "zombie.network.id.ObjectID";

/// What tells a corpse from the others (`ObjectID`).
struct BodyId(i16);

impl LuaObject for BodyId {
    fn class_name(&self) -> &str {
        BODY_ID
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn to_lua_string(&self) -> String {
        format!("DeadBody-{}", self.0)
    }
}

fn this(c: &NativeCall<'_>) -> LuaResult<DeadBodyRef> {
    dead_body_of(&c.arg(0)).ok_or_else(|| {
        LuaError::runtime(format!(
            "Expected an IsoDeadBody but got {}",
            pz_kahlua::stdlib::java_class_name(&c.arg(0))
        ))
    })
}

fn borrowed() -> LuaError {
    crate::bind_world_object::borrowed("IsoDeadBody")
}

fn get(b: &ClassBuilder, name: &str, f: impl Fn(&mut NativeCall<'_>) -> LuaResult<Value> + 'static) {
    b.method(name, move |c| {
        let v = f(c)?;
        Ok(c.push(v))
    });
}

/// `x`, `y` and `z`.
fn position(body: &DeadBodyRef) -> LuaResult<(f32, f32, f32)> {
    let b = body.try_borrow().map_err(|_| borrowed())?;
    Ok((b.base.x, b.base.y, b.base.z))
}

/// The square the corpse lies on: `current`/`square`, the grid square at
/// its position when it was made or loaded.
fn square_of(x: f32, y: f32, z: f32) -> (i32, i32, i32) {
    (x.floor() as i32, y.floor() as i32, z.floor() as i32)
}

/// `other.getX()`, `other.getY()` of an `IsoMovingObject` argument.
fn other_xy(t: &mut Thread, obj: &Value) -> LuaResult<Option<(f32, f32)>> {
    if obj.is_nil() {
        return Ok(None);
    }
    if let Some(body) = dead_body_of(obj) {
        let (x, y, _) = position(&body)?;
        return Ok(Some((x, y)));
    }
    let mut call = |name: &str| -> LuaResult<f32> {
        let f = t.table_get(obj, &Value::str(name))?;
        if f.is_nil() {
            return Err(LuaError::runtime(format!(
                "{}.{name} is not bound",
                pz_kahlua::stdlib::java_class_name(obj)
            )));
        }
        Ok(t.call1(&f, std::slice::from_ref(obj))?.as_num().unwrap_or(0.0) as f32)
    };
    let x = call("getX")?;
    let y = call("getY")?;
    Ok(Some((x, y)))
}

/// `getStaticMovingObjectIndex()`: the corpse's index in its square's
/// `staticMovingObjects`, `-1` when it is on no square.
fn static_moving_index(body: &DeadBodyRef) -> LuaResult<i32> {
    let (x, y, z) = position(body)?;
    let (x, y, z) = square_of(x, y, z);
    let index = crate::bind_world::with_cell_square(x, y, z, |sq| {
        sq.static_moving.iter().position(|b| Rc::ptr_eq(b, body))
    });
    Ok(index.flatten().map_or(-1, |i| i as i32))
}

/// What `read` takes of the things the corpse has on, whose container is
/// made first.
fn held(
    body: &DeadBodyRef,
    read: impl Fn(&CorpseInventory) -> Vec<(String, Option<ItemRef>)>,
) -> LuaResult<Vec<(String, Option<ItemRef>)>> {
    let mut body = body.try_borrow_mut().map_err(|_| borrowed())?;
    body.runtime_container();
    Ok(body.runtime.as_ref().map(read).unwrap_or_default())
}

/// The clothes as a `WornItems`; places the game does not know are left out.
fn worn_list(worn: Vec<(String, Option<ItemRef>)>) -> ScriptResult<WornItems<ItemRef>> {
    let scripts = shared_script_manager();
    let places = scripts.registries.get("item_body_location");
    let group = shared_characters().borrow_mut().body_locations.get_group("Human")?;
    let mut list = WornItems::new(group.clone());
    for (location, item) in worn {
        let Some(place) = places.as_ref().map(|r| r.borrow().get_id(&location)).transpose()?.flatten() else { continue };
        if item.is_some() && group.borrow().location(Some(&place))?.is_some() {
            list.set_item(Some(place), item)?;
        }
    }
    Ok(list)
}

/// `getContainer()`: the live container. As `IsoDeadBody.setContainer`
/// makes it, its parent is the corpse and its `sourceGrid` the square.
fn container(c: &NativeCall<'_>, body: &DeadBodyRef) -> LuaResult<Value> {
    let container = body.try_borrow_mut().map_err(|_| borrowed())?.runtime_container();
    let Some(container) = container else {
        return Ok(Value::Nil);
    };
    // `setContainer`: `container.parent = this`.
    let parent = crate::bind_item_container::parent_of(&container.borrow());
    if dead_body_of(&parent).is_none_or(|p| !Rc::ptr_eq(&p, body)) {
        crate::bind_item_container::set_parent(&container, c.arg(0));
        let (x, y, z) = position(body)?;
        let (x, y, z) = square_of(x, y, z);
        let grid = crate::bind_world::square_value(x, y, z);
        container.borrow_mut().source_grid =
            (!grid.is_nil()).then(|| Rc::new(crate::bind_item_container::LuaRef(grid)) as Rc<dyn Any>);
    }
    Ok(crate::bind_item_container::container_value(&container))
}

pub(crate) fn register(thread: &mut Thread) {
    // `IsoDeadBody extends IsoMovingObject extends IsoObject`: the corpse
    // finds the parents' methods through the class tables.
    crate::bind_world_object::register_classes(thread);
    expose_class(thread, ISO_MOVING_OBJECT, Some(crate::bind_world_object::ISO_OBJECT));
    let b = expose_class(thread, ISO_DEAD_BODY, Some(ISO_MOVING_OBJECT));
    // The `IsoObject` methods the loot window calls on a container's
    // parent, for a corpse. It is not an `IsoFireplace` or `IsoBarbecue`, so
    // `isFireInteractionObject()`, `isPropaneBBQ()` and `hasPropaneTank()`
    // are false; `IsoObject.isLit()` is false.
    for name in ["isFireInteractionObject", "isPropaneBBQ", "hasPropaneTank", "isLit"] {
        get(&b, name, |c| {
            this(c)?;
            Ok(Value::Bool(false))
        });
    }
    // `getName()` and `getSprite()` read `IsoObject.name` and `sprite`.
    // The corpse constructors and `IsoMovingObject.load` do not set them,
    // so they are null.
    for name in ["getName", "getSprite"] {
        get(&b, name, |c| {
            this(c)?;
            Ok(Value::Nil)
        });
    }
    get(&b, "isFemale", |c| Ok(Value::Bool(this(c)?.try_borrow().map_err(|_| borrowed())?.female)));
    get(&b, "isZombie", |c| Ok(Value::Bool(this(c)?.try_borrow().map_err(|_| borrowed())?.was_zombie)));
    // `!StringUtils.isNullOrEmpty(animalType)`.
    get(&b, "isAnimal", |c| {
        let body = this(c)?;
        let b = body.try_borrow().map_err(|_| borrowed())?;
        Ok(Value::Bool(b.animal.as_ref().is_some_and(|a| !a.animal_type.is_empty())))
    });
    get(&b, "isSkeleton", |c| Ok(Value::Bool(this(c)?.try_borrow().map_err(|_| borrowed())?.is_skeleton())));
    get(&b, "getX", |c| Ok(Value::Num(f64::from(position(&this(c)?)?.0))));
    get(&b, "getY", |c| Ok(Value::Num(f64::from(position(&this(c)?)?.1))));
    get(&b, "getZ", |c| Ok(Value::Num(f64::from(position(&this(c)?)?.2))));
    get(&b, "getSquare", |c| {
        let (x, y, z) = position(&this(c)?)?;
        let (x, y, z) = square_of(x, y, z);
        Ok(crate::bind_world::square_value(x, y, z))
    });
    // `DistTo(int, int)` / `DistTo(IsoMovingObject)`:
    // `IsoUtils.DistanceManhatten`, 0 for a null object.
    get(&b, "DistTo", |c| {
        let (x, y, _) = position(&this(c)?)?;
        let other = match c.arg(1) {
            Value::Num(_) => Some((int_arg(c, 1) as f32, int_arg(c, 2) as f32)),
            obj => other_xy(c.thread, &obj)?,
        };
        let d = other.map_or(0.0, |(ox, oy)| (ox - x).abs() + (oy - y).abs());
        Ok(Value::Num(f64::from(d)))
    });
    // `DistToSquared(float, float)` / `DistToSquared(IsoMovingObject)`:
    // `IsoUtils.DistanceToSquared` (or `BaseVehicle.getClosestPointOnPoly`).
    get(&b, "DistToSquared", |c| {
        let (x, y, _) = position(&this(c)?)?;
        let d_sq = match c.arg(1) {
            Value::Num(_) => {
                let (ox, oy) = (num_arg(c, 1) as f32, num_arg(c, 2) as f32);
                (ox - x) * (ox - x) + (oy - y) * (oy - y)
            }
            obj => {
                if let Some(vehicle) = pz_vehicles::lua::vehicle_from_value(&obj) {
                    vehicle.closest_point_on_poly(x, y).0
                } else {
                    let (ox, oy) = other_xy(c.thread, &obj)?.ok_or_else(|| LuaError::Runtime {
                        class: "java.lang.NullPointerException",
                        message: String::new(),
                    })?;
                    (ox - x) * (ox - x) + (oy - y) * (oy - y)
                }
            }
        };
        Ok(Value::Num(f64::from(d_sq)))
    });
    get(&b, "getCurrentSquare", |c| {
        let (x, y, z) = position(&this(c)?)?;
        let (x, y, z) = square_of(x, y, z);
        Ok(crate::bind_world::square_value(x, y, z))
    });
    get(&b, "getID", |c| Ok(Value::Num(f64::from(this(c)?.try_borrow().map_err(|_| borrowed())?.object_id.0))));
    get(&b, "isOnFloor", |_| Ok(Value::Bool(true)));
    get(&b, "getAngle", |c| Ok(Value::Num(f64::from(this(c)?.try_borrow().map_err(|_| borrowed())?.angle))));
    for name in ["getHumanVisual", "getVisual"] {
        get(&b, name, |c| {
            let body = this(c)?;
            let human = matches!(
                body.try_borrow().map_err(|_| borrowed())?.visual,
                pz_world::save::visual::CorpseVisual::Human(_)
            );
            if !human {
                return Ok(Value::Nil);
            }
            Ok(Value::Object(Rc::new(crate::bind_characters::HumanVisualObject::Body(body))))
        });
    }
    // `setReanimateTime(hours)`: when they get up again, never below 0.
    b.method("setReanimateTime", |c| {
        this(c)?.try_borrow_mut().map_err(|_| borrowed())?.reanimate_time = num_arg(c, 1) as f32;
        Ok(0)
    });
    // `reanimate()`: they get up at once, which is when the world next goes
    // over its corpses.
    get(&b, "reanimate", |c| {
        this(c)?.try_borrow_mut().map_err(|_| borrowed())?.reanimate_time = f32::MIN_POSITIVE;
        Ok(Value::Nil)
    });
    get(&b, "getStaticMovingObjectIndex", |c| Ok(Value::Num(f64::from(static_moving_index(&this(c)?)?))));
    get(&b, "getContainer", |c| {
        let body = this(c)?;
        container(c, &body)
    });
    // What it holds, which is also among its things.
    for (n, get_name, set_name) in [
        (0, "getPrimaryHandItem", "setPrimaryHandItem"),
        (1, "getSecondaryHandItem", "setSecondaryHandItem"),
    ] {
        get(&b, get_name, move |c| {
            let body = this(c)?;
            let body = body.try_borrow().map_err(|_| borrowed())?;
            let item = body.runtime.as_ref().and_then(|r| r.hands[n].as_ref());
            Ok(item.map_or(Value::Nil, crate::bind_items::item_value))
        });
        b.method(set_name, move |c| {
            let body = this(c)?;
            let item = crate::bind_items::item_arg_value(&c.arg(1));
            let bag = {
                let mut body = body.try_borrow_mut().map_err(|_| borrowed())?;
                let bag = body.runtime_container();
                if let Some(r) = &mut body.runtime {
                    r.hands[n] = item.clone();
                }
                bag
            };
            if let (Some(bag), Some(item)) = (bag, item) {
                if !bag.borrow().items.iter().any(|i| std::rc::Rc::ptr_eq(i, &item)) {
                    crate::bind_item_container::add_item(c.thread, &bag, Some(item))?;
                }
            }
            Ok(0)
        });
    }
    get(&b, "isPlayer", |c| {
        let body = this(c)?;
        let body = body.try_borrow().map_err(|_| borrowed())?;
        Ok(Value::Bool(!body.was_zombie && body.animal.is_none()))
    });
    get(&b, "getObjectID", |c| {
        let body = this(c)?;
        let id = body.try_borrow().map_err(|_| borrowed())?.object_id.0;
        Ok(Value::Object(Rc::new(BodyId(id))))
    });
    get(&b, "getObjectIDAsLong", |c| {
        let body = this(c)?;
        let id = body.try_borrow().map_err(|_| borrowed())?.object_id.0;
        Ok(Value::Num(f64::from(id)))
    });
    let id = expose_class(thread, BODY_ID, Some("java.lang.Object"));
    get(&id, "getObjectID", |c| match c.arg(0) {
        Value::Object(o) => Ok(o.as_any().downcast_ref::<BodyId>().map_or(Value::Nil, |i| Value::Num(f64::from(i.0)))),
        _ => Ok(Value::Nil),
    });
    // `getInventoryWeight()`: 0 without a container; else per item the
    // hotbar weight of an attached item not equipped, the equipped weight
    // of an equipped one, or the unequipped weight.
    get(&b, "getInventoryWeight", |c| {
        let body = this(c)?;
        let container = body.try_borrow_mut().map_err(|_| borrowed())?.runtime_container();
        let Some(container) = container else {
            return Ok(Value::Num(0.0));
        };
        let items = container.borrow().items.clone();
        let e = crate::bind_items::item_env();
        let ctx = e.context();
        let mut total = 0.0f32;
        for item in &items {
            let equipped = body.try_borrow().map_err(|_| borrowed())?.is_equipped(item);
            let owner = e.owner(item);
            let i = item.borrow();
            if i.attached_slot > -1 && !equipped {
                total += i.get_hotbar_equipped_weight(ctx, owner.as_ref());
            } else if equipped {
                total += i.get_equipped_weight(ctx, owner.as_ref());
            } else {
                total += i.get_unequipped_weight(ctx, owner.as_ref());
            }
        }
        Ok(Value::Num(f64::from(total)))
    });
    // `getWornItems()` and `getAttachedItems()`: what it has on, as lists of
    // their own (nothing in the game changes them).
    get(&b, "getWornItems", |c| {
        let worn = held(&this(c)?, |r| r.worn.clone())?;
        let list = worn_list(worn).map_err(java_error)?;
        Ok(crate::bind_characters::held_worn_items(Rc::new(RefCell::new(list))))
    });
    get(&b, "getAttachedItems", |c| {
        let attached = held(&this(c)?, |r| r.attached.clone())?;
        let group = shared_characters().borrow_mut().attached_locations.get_group(Some("Human")).map_err(java_error)?;
        let mut list = pz_characters::attached_items::AttachedItems::new(group);
        for (location, item) in attached {
            let Some(item) = item else { continue };
            let item = LuaItem(crate::bind_items::item_value(&item));
            list.set_item(Some(&location), Some(item)).map_err(java_error)?;
        }
        let list = crate::bind_attached_items::AttachedItemsObject::Own(RefCell::new(list));
        Ok(Value::Object(Rc::new(list)))
    });
    // `checkClothing(item)`: worn and attached items no longer in the
    // container leave `wornItems`/`attachedItems` (the body texture follows
    // from the new item visuals).
    // TODO(port): the hand items (`setPrimaryHandItem(null)` when `item` is
    // one); the port's corpses have none.
    b.method("checkClothing", |c| {
        let body = this(c)?;
        body.try_borrow_mut().map_err(|_| borrowed())?.check_clothing();
        Ok(0)
    });
}
