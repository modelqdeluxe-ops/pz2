//! What the windows of the machines ask them: `Resources` with its groups and
//! slots, `CraftLogic`, and what is being made.

use super::*;
use crate::bind_blood_enums::{RESOURCE_CHANNEL_CLASS, RESOURCE_IO_CLASS, START_MODE_CLASS};
use crate::bind_items::{item_arg, try_item_value};
use crate::bind_java_util::list_value;
use crate::bind_scripts::{crafting::RESOURCE_TYPE_CLASS, script_list, script_value, ScriptHandle};
use crate::expose::{enum_value, expose_class, this, ClassBuilder};
use pz_kahlua::value::LuaObject;
use pz_kahlua::NativeCall;
use pz_scripts::objects::entity::components::crafting::{InputFlag, InputScript};
use pz_scripts::objects::entity::components::resources::ResourceChannel;
use pz_ui::tooltip::Layout;
use std::any::Any;

const COMPONENT: &str = "zombie.entity.Component";
const CRAFT_LOGIC: &str = "zombie.entity.components.crafting.CraftLogic";
const DRYING: &str = "zombie.entity.components.crafting.DryingCraftLogic";
const RESOURCES: &str = "zombie.entity.components.resources.Resources";
const GROUP: &str = "zombie.entity.components.resources.ResourceGroup";
const RESOURCE: &str = "zombie.entity.components.resources.Resource";
const RESOURCE_ITEM: &str = "zombie.entity.components.resources.ResourceItem";
const BLUEPRINT: &str = "zombie.entity.components.resources.ResourceBlueprint";
const DATA: &str = super::super::logic::CRAFT_RECIPE_DATA_CLASS;

impl LuaObject for Machine {
    fn class_name(&self) -> &str {
        if self.kind == ComponentType::DryingCraftLogic { DRYING } else { CRAFT_LOGIC }
    }
    fn super_classes(&self) -> &[&'static str] {
        &[CRAFT_LOGIC, COMPONENT]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl LuaObject for Slot {
    fn class_name(&self) -> &str {
        if self.is_item() { RESOURCE_ITEM } else { RESOURCE }
    }
    fn super_classes(&self) -> &[&'static str] {
        &[RESOURCE]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl LuaObject for Craft {
    fn class_name(&self) -> &str {
        DATA
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `Resources`, one of its groups, or how one of its slots was described.
struct Held(Rc<Machine>);
struct Group(Rc<Machine>, usize);
struct Blueprint(Rc<Slot>);

macro_rules! lua_class {
    ($t:ty, $class:expr, $supers:expr) => {
        impl LuaObject for $t {
            fn class_name(&self) -> &str {
                $class
            }
            fn super_classes(&self) -> &[&'static str] {
                $supers
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
        }
    };
}
lua_class!(Held, RESOURCES, &[COMPONENT]);
lua_class!(Group, GROUP, &[]);
lua_class!(Blueprint, BLUEPRINT, &[]);

/// `getComponent(ComponentType.CraftLogic)` and `DryingCraftLogic`.
pub(crate) fn logic_value(owner: &Value) -> LuaResult<Value> {
    let Some(object) = crate::bind_world_object::object_from_value(owner) else { return Ok(Value::Nil) };
    Ok(machine_of(&object.object)?.map_or(Value::Nil, |m| Value::Object(m)))
}

/// `getComponent(ComponentType.Resources)`.
pub(crate) fn resources_value(owner: &Value) -> LuaResult<Value> {
    let Some(object) = crate::bind_world_object::object_from_value(owner) else { return Ok(Value::Nil) };
    Ok(machine_of(&object.object)?.map_or(Value::Nil, |m| Value::Object(Rc::new(Held(m)))))
}

fn wrong(what: &str) -> LuaError {
    LuaError::runtime(format!("expected {what}"))
}

fn on<T: 'static, R>(c: &NativeCall<'_>, f: impl FnOnce(&T) -> R) -> LuaResult<R> {
    let this = this::<T>(c)?;
    this.as_any().downcast_ref::<T>().map(f).ok_or_else(|| wrong(std::any::type_name::<T>()))
}

/// The machine of a component, live.
pub(crate) fn machine_arg(v: &Value) -> LuaResult<Rc<Machine>> {
    let Value::Object(o) = v else { return Err(npe()) };
    let machine = o.as_any().downcast_ref::<Machine>().ok_or_else(|| wrong("CraftLogic"))?;
    machine.me.upgrade().ok_or_else(npe)
}

fn craft_arg(v: &Value) -> Option<&Craft> {
    match v {
        Value::Object(o) => o.as_any().downcast_ref::<Craft>(),
        _ => None,
    }
}

pub(crate) fn slot_arg(v: &Value) -> Option<&Slot> {
    match v {
        Value::Object(o) => o.as_any().downcast_ref::<Slot>(),
        _ => None,
    }
}

impl Slot {
    pub(crate) fn stored(&self) -> Vec<ItemRef> {
        self.items.borrow().clone()
    }

    fn changed(&self) -> LuaResult<()> {
        self.machine.upgrade().map_or(Ok(()), |m| m.touched(self))
    }

    fn io_name(&self) -> &'static str {
        ResourceIO::ALL.iter().find(|v| v.id() == self.io).map_or("Any", |v| v.name())
    }

    fn type_name(&self) -> &'static str {
        ResourceType::ALL.iter().find(|v| v.id() == self.kind).map_or("Any", |v| v.name())
    }

    fn channel_name(&self) -> &'static str {
        ResourceChannel::ALL.iter().find(|v| v.byte_id() == self.channel).map_or("NO_CHANNEL", |v| v.name())
    }

    /// Whether it is one of those a call asks for by what comes in or goes out,
    /// what it is of, and its colour, in any order.
    fn is_asked_by(&self, wanted: &[Value]) -> bool {
        wanted.iter().all(|v| match v {
            Value::Object(o) if o.class_name() == RESOURCE_IO_CLASS => {
                let name = o.to_lua_string();
                name == "Any" || name == self.io_name()
            }
            Value::Object(o) if o.class_name() == RESOURCE_TYPE_CLASS => {
                let name = o.to_lua_string();
                name == "Any" || name == self.type_name()
            }
            Value::Object(o) if o.class_name() == RESOURCE_CHANNEL_CLASS => o.to_lua_string() == self.channel_name(),
            _ => true,
        })
    }
}

fn items_value(items: &[ItemRef]) -> LuaResult<Value> {
    Ok(list_value(items.iter().map(try_item_value).collect::<LuaResult<_>>()?))
}

fn slots_value<'a>(slots: impl IntoIterator<Item = &'a Rc<Slot>>) -> Value {
    list_value(slots.into_iter().map(|s| Value::Object(s.clone())).collect())
}

/// The items of a Java list or a Lua table.
fn items_of(v: &Value) -> LuaResult<Vec<ItemRef>> {
    let values = match v {
        Value::Object(o) => match o.as_any().downcast_ref::<crate::bind_java_util::JavaList>() {
            Some(list) => list.snapshot(),
            None => return Err(wrong("a list of items")),
        },
        Value::Table(t) => (1..=t.len()).map(|i| t.get_int(i)).collect(),
        Value::Nil => Vec::new(),
        _ => return Err(wrong("a list of items")),
    };
    values.iter().map(crate::bind_world_object::item_argument).collect()
}

/// Adds the slots asked for to the list that came with the call.
fn add_slots<'a>(c: &mut NativeCall<'_>, list: usize, slots: impl IntoIterator<Item = &'a Rc<Slot>>) -> LuaResult<usize> {
    let wanted: Vec<Value> = (list + 1..c.nargs()).map(|i| c.arg(i)).collect();
    let list = c.arg(list);
    for slot in slots {
        if slot.is_asked_by(&wanted) {
            call_or(c.thread, &list, "add", &[Value::Object(slot.clone())], Value::Nil)?;
        }
    }
    Ok(c.push(list))
}

fn script_arg(v: &Value) -> Option<ScriptRef> {
    match v {
        Value::Object(o) => o.as_any().downcast_ref::<ScriptHandle>().map(|h| h.root.clone()),
        _ => None,
    }
}

fn full_type_of(script: &Value) -> Option<String> {
    script_arg(script).and_then(|s| s.full_type().ok())
}

pub(crate) fn register(t: &mut Thread) {
    resources(t);
    slots(t);
    logic(t);
    let b = &expose_class(t, DRYING, Some(CRAFT_LOGIC));
    component(b);
}

fn resources(t: &mut Thread) {
    let b = &expose_class(t, RESOURCES, Some(COMPONENT));
    b.method("isValid", |c| Ok(c.push(true)));
    b.method("getGameEntity", |c| {
        let v = on::<Held, _>(c, |h| h.0.owner_value())??;
        Ok(c.push(v))
    });
    b.method("getResources", |c| {
        let machine = on::<Held, _>(c, |h| h.0.clone())?;
        if c.nargs() > 1 {
            return add_slots(c, 1, machine.slots());
        }
        Ok(c.push(slots_value(machine.slots())))
    });
    b.method("getResourceGroup", |c| {
        let machine = on::<Held, _>(c, |h| h.0.clone())?;
        let name = crate::expose::str_arg(c, 1);
        let i = name.and_then(|n| machine.groups.iter().position(|(g, _)| **g == *n));
        Ok(c.push(i.map_or(Value::Nil, |i| Value::Object(Rc::new(Group(machine, i))))))
    });
    b.method("getResourcesForGroup", |c| {
        let machine = on::<Held, _>(c, |h| h.0.clone())?;
        let name = crate::expose::str_arg(c, 1);
        Ok(c.push(slots_value(machine.group(name.as_deref()))))
    });
    b.method("getResourcesFromGroup", |c| {
        let machine = on::<Held, _>(c, |h| h.0.clone())?;
        let name = crate::expose::str_arg(c, 1);
        add_slots(c, 2, machine.group(name.as_deref()))
    });
    // By its name, or by its place among all of them.
    b.method("getResource", |c| {
        let machine = on::<Held, _>(c, |h| h.0.clone())?;
        let found = match c.arg(1) {
            Value::Str(id) => machine.slots().find(|s| *s.id == *id).cloned(),
            Value::Num(n) if n >= 0.0 => machine.slots().nth(n as usize).cloned(),
            _ => None,
        };
        Ok(c.push(found.map_or(Value::Nil, |s| Value::Object(s))))
    });
    b.method("getResourceIndex", |c| {
        let machine = on::<Held, _>(c, |h| h.0.clone())?;
        let slot = c.arg(1);
        let i = machine.slots().position(|s| slot_arg(&slot).is_some_and(|x| std::ptr::eq(x, &**s)));
        Ok(c.push(i.map_or(-1, |i| i as i32)))
    });
    b.method("getResourceCount", |c| {
        let v = on::<Held, _>(c, |h| h.0.slots().count() as i32)?;
        Ok(c.push(v))
    });
    b.method("isNoContainerOrEmpty", |c| {
        let v = on::<Held, _>(c, |h| h.0.slots().all(|s| s.items.borrow().is_empty()))?;
        Ok(c.push(v))
    });

    let b = &expose_class(t, GROUP, None);
    fn group(c: &NativeCall<'_>) -> LuaResult<(Rc<Machine>, usize)> {
        on::<Group, _>(c, |g| (g.0.clone(), g.1))
    }
    b.method("getName", |c| {
        let (m, i) = group(c)?;
        Ok(c.push(Value::str(&m.groups[i].0)))
    });
    b.method("getResources", |c| {
        let (m, i) = group(c)?;
        if c.nargs() > 1 {
            return add_slots(c, 1, &m.groups[i].1);
        }
        Ok(c.push(slots_value(&m.groups[i].1)))
    });
    b.method("get", |c| {
        let (m, i) = group(c)?;
        let slots = &m.groups[i].1;
        let found = match c.arg(1) {
            Value::Str(id) => slots.iter().find(|s| *s.id == *id).cloned(),
            Value::Num(n) if n >= 0.0 => slots.get(n as usize).cloned(),
            _ => None,
        };
        Ok(c.push(found.map_or(Value::Nil, |s| Value::Object(s))))
    });
    for name in ["size", "getResourceCount"] {
        b.method(name, |c| {
            let (m, i) = group(c)?;
            Ok(c.push(m.groups[i].1.len() as i32))
        });
    }

    let b = &expose_class(t, BLUEPRINT, None);
    b.method("getIO", |c| {
        let v = on::<Blueprint, _>(c, |b| enum_value(RESOURCE_IO_CLASS, b.0.io_name()))?;
        Ok(c.push(v))
    });
    b.method("getType", |c| {
        let v = on::<Blueprint, _>(c, |b| enum_value(RESOURCE_TYPE_CLASS, b.0.type_name()))?;
        Ok(c.push(v))
    });
}

fn slot_of(c: &NativeCall<'_>) -> LuaResult<Rc<Slot>> {
    let this = c.arg(0);
    let slot = slot_arg(&this).ok_or_else(|| wrong("Resource"))?;
    let machine = slot.machine.upgrade().ok_or_else(|| LuaError::runtime("Resource: its furniture is gone"))?;
    let found = machine.slots().find(|s| std::ptr::eq(&***s, slot)).cloned();
    found.ok_or_else(npe)
}

fn slots(t: &mut Thread) {
    let b = &expose_class(t, RESOURCE, None);
    type Get = fn(&Slot) -> Value;
    let getters: &[(&str, Get)] = &[
        ("getId", |s| Value::str(&s.id)),
        ("getType", |s| enum_value(RESOURCE_TYPE_CLASS, s.type_name())),
        ("getIO", |s| enum_value(RESOURCE_IO_CLASS, s.io_name())),
        ("getChannel", |s| enum_value(RESOURCE_CHANNEL_CLASS, s.channel_name())),
        ("getProgress", |s| Value::Num(s.progress.get())),
        ("isLocked", |s| Value::Bool(s.locked.get())),
        ("isStackAnyItem", |s| Value::Bool(s.stack_any)),
        ("isFull", |s| Value::Bool(s.items.borrow().len() >= s.capacity)),
        ("isEmpty", |s| Value::Bool(s.items.borrow().is_empty())),
        ("storedSize", |s| Value::from(s.items.borrow().len() as i32)),
        ("getItemCapacity", |s| Value::from(s.capacity as i32)),
        ("getFreeItemCapacity", |s| Value::from(s.free() as i32)),
        // It has no filter of its own, holds no liquid and no power.
        ("getFilterName", |_| Value::Nil),
        ("isAutoDecay", |_| Value::Bool(false)),
        ("isTemporary", |_| Value::Bool(false)),
        ("getFluidAmount", |_| Value::Num(0.0)),
        ("getEnergyAmount", |_| Value::Num(0.0)),
        ("getFluidCapacity", |_| Value::Num(0.0)),
        ("getEnergyCapacity", |_| Value::Num(0.0)),
        // `resource:getFabricator()`: what the old machines had.
        ("getFabricator", |_| Value::Nil),
    ];
    for (name, get) in getters {
        b.method(name, move |c| {
            let v = on::<Slot, _>(c, get)?;
            Ok(c.push(v))
        });
    }
    b.method("setLocked", |c| {
        let v = c.arg(1).truthy();
        on::<Slot, _>(c, |s| s.locked.set(v))?;
        Ok(0)
    });
    b.method("setProgress", |c| {
        let v = crate::expose::num_arg(c, 1);
        on::<Slot, _>(c, |s| s.progress.set(v))?;
        Ok(0)
    });
    for name in ["sync", "setDirty"] {
        b.method(name, |c| {
            on::<Slot, _>(c, |_| ())?;
            Ok(0)
        });
    }
    b.method("bp", |c| {
        let v = slot_of(c)?;
        Ok(c.push(Value::Object(Rc::new(Blueprint(v)))))
    });
    b.method("getResourcesComponent", |c| {
        let v = on::<Slot, _>(c, |s| s.machine.upgrade())?;
        Ok(c.push(v.map_or(Value::Nil, |m| Value::Object(Rc::new(Held(m))))))
    });
    b.method("getGameEntity", |c| {
        let v = on::<Slot, _>(c, |s| s.machine.upgrade().map_or(Ok(Value::Nil), |m| m.owner_value()))??;
        Ok(c.push(v))
    });

    b.method("getItemAmount", |c| {
        let wanted = full_type_of(&c.arg(1));
        let v = on::<Slot, _>(c, |s| {
            s.items.borrow().iter().filter(|i| wanted.as_ref().is_none_or(|w| full_type(i) == *w)).count() as i32
        })?;
        Ok(c.push(v))
    });
    // `getItemUses(line)`: in what the line of the recipe counts them.
    b.method("getItemUses", |c| {
        let by_count = match c.arg(1) {
            Value::Object(o) => match o.as_any().downcast_ref::<ScriptHandle>() {
                Some(line) => line.read(InputScript::is_item_count)?,
                None => false,
            },
            _ => false,
        };
        let v = on::<Slot, _>(c, |s| {
            s.items.borrow().iter().map(|i| if by_count { 1.0 } else { f64::from(i.borrow().get_current_uses()) }).sum::<f64>()
        })?;
        Ok(c.push(v))
    });
    b.method("getStoredItems", |c| {
        let v = on::<Slot, _>(c, |s| items_value(&s.items.borrow()))??;
        Ok(c.push(v))
    });
    b.method("getStoredItemsOfType", |c| {
        let wanted = full_type_of(&c.arg(1));
        let mut items = on::<Slot, _>(c, Slot::stored)?;
        items.retain(|i| wanted.as_ref().is_some_and(|w| full_type(i) == *w));
        let v = items_value(&items)?;
        Ok(c.push(v))
    });
    // The kinds of item in it, each once.
    b.method("getUniqueItems", |c| {
        let items = on::<Slot, _>(c, Slot::stored)?;
        let sm = crate::bind_registry::shared_script_manager();
        let mut names: Vec<String> = Vec::new();
        for name in items.iter().map(full_type) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let scripts = names.iter().filter_map(|n| sm.get_script(ScriptType::Item, n));
        Ok(c.push(list_value(scripts.map(|s| script_value(Some(&s))).collect())))
    });
    b.method("peekItem", |c| {
        let offset = if c.nargs() > 1 { crate::expose::int_arg(c, 1) } else { 0 };
        let item = on::<Slot, _>(c, |s| {
            let items = s.items.borrow();
            let at = items.len().checked_sub(1 + usize::try_from(offset).ok()?)?;
            items.get(at).cloned()
        })?;
        let v = item.as_ref().map_or(Ok(Value::Nil), try_item_value)?;
        Ok(c.push(v))
    });
    b.method("getItemById", |c| {
        let id = crate::expose::int_arg(c, 1);
        let item = on::<Slot, _>(c, |s| s.items.borrow().iter().find(|i| i.borrow().id == id).cloned())?;
        let v = item.as_ref().map_or(Ok(Value::Nil), try_item_value)?;
        Ok(c.push(v))
    });
    b.method("containsItem", |c| {
        let item = item_arg(c, 1)?;
        let v = on::<Slot, _>(c, |s| s.items.borrow().iter().any(|i| Rc::ptr_eq(i, &item)))?;
        Ok(c.push(v))
    });
    b.method("acceptsItem", |c| {
        if c.arg(1).is_nil() {
            return Ok(c.push(false));
        }
        let item = item_arg(c, 1)?;
        let v = on::<Slot, _>(c, |s| s.accepts(&item))?;
        Ok(c.push(v))
    });
    b.method("canStackItem", |c| {
        let name = match c.arg(1) {
            Value::Nil => return Ok(c.push(false)),
            v => match crate::bind_world_object::item_argument(&v) {
                Ok(item) => Some(full_type(&item)),
                Err(_) => full_type_of(&v),
            },
        };
        let v = on::<Slot, _>(c, |s| {
            s.stack_any || s.items.borrow().last().is_none_or(|top| Some(full_type(top)) == name)
        })?;
        Ok(c.push(v))
    });
    // `offerItem(item)`: nothing when it has gone in, or the item.
    b.method("offerItem", |c| {
        let slot = slot_of(c)?;
        let v = c.arg(1);
        if v.is_nil() {
            return Ok(c.push(Value::Nil));
        }
        let item = item_arg(c, 1)?;
        if put_in(c.thread, &slot, &item)? {
            slot.changed()?;
            return Ok(c.push(Value::Nil));
        }
        Ok(c.push(v))
    });
    b.method("offerItems", |c| {
        let slot = slot_of(c)?;
        let mut added = Vec::new();
        for item in items_of(&c.arg(1))? {
            if put_in(c.thread, &slot, &item)? {
                added.push(item);
            }
        }
        if !added.is_empty() {
            slot.changed()?;
        }
        let v = items_value(&added)?;
        Ok(c.push(v))
    });
    fn take(c: &mut NativeCall<'_>, which: impl Fn(&ItemRef) -> bool) -> LuaResult<usize> {
        let slot = slot_of(c)?;
        let item = {
            let mut items = slot.items.borrow_mut();
            let at = items.iter().rposition(which);
            at.map(|i| items.remove(i))
        };
        let Some(item) = item else { return Ok(c.push(Value::Nil)) };
        slot.changed()?;
        let v = try_item_value(&item)?;
        Ok(c.push(v))
    }
    b.method("pollItem", |c| take(c, |_| true));
    b.method("removeItem", |c| {
        let item = item_arg(c, 1)?;
        take(c, move |i| Rc::ptr_eq(i, &item))
    });
    b.method("removeItemById", |c| {
        let id = crate::expose::int_arg(c, 1);
        take(c, move |i| i.borrow().id == id)
    });
    // `removeAllItems(list, kind)`: what comes out goes to the list.
    b.method("removeAllItems", |c| {
        let slot = slot_of(c)?;
        let wanted = full_type_of(&c.arg(2));
        let out: Vec<ItemRef> = {
            let mut items = slot.items.borrow_mut();
            let (out, stay) = items.drain(..).partition(|i| wanted.as_ref().is_none_or(|w| full_type(i) == *w));
            *items = stay;
            out
        };
        if !out.is_empty() {
            slot.changed()?;
        }
        let list = match c.arg(1) {
            Value::Nil => list_value(Vec::new()),
            list => list,
        };
        for item in &out {
            let item = try_item_value(item)?;
            call_or(c.thread, &list, "add", &[item], Value::Nil)?;
        }
        Ok(c.push(list))
    });
    b.method("DoTooltip", |c| {
        let slot = slot_of(c)?;
        slot_tooltip(c, &slot)?;
        Ok(0)
    });

    expose_class(t, RESOURCE_ITEM, Some(RESOURCE));
}

/// Puts an item in a slot, out of wherever it was.
fn put_in(t: &mut Thread, slot: &Slot, item: &ItemRef) -> LuaResult<bool> {
    if !slot.accepts(item) {
        return Ok(false);
    }
    crate::bind_item_container::item_user_remove_item(t, item)?;
    slot.items.borrow_mut().push(item.clone());
    Ok(true)
}

const LABEL: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const VALUE: [f32; 4] = [1.0, 1.0, 0.8, 1.0];

fn row(layout: &mut Layout, label: &str, value: Option<&str>) {
    let row = layout.add_item();
    row.set_label(label, LABEL[0], LABEL[1], LABEL[2], LABEL[3]);
    if let Some(value) = value {
        row.set_value(value, VALUE[0], VALUE[1], VALUE[2], VALUE[3]);
    }
}

fn text(key: &str) -> String {
    crate::bind_text::translate(key)
}

/// `ResourceItem.DoTooltip`: how much it holds, and what.
fn slot_tooltip(c: &mut NativeCall<'_>, slot: &Slot) -> LuaResult<()> {
    let element = crate::bind_ui::element_of(&c.arg(1)).ok_or_else(npe)?;
    let tip = pz_ui::tooltip::ObjectTooltip::of(&element).ok_or_else(|| wrong("ObjectTooltip"))?;
    let entity_text = |key: &str| crate::bind_text::with_translator_mut(|t| t.get_entity_text(key)).unwrap_or_else(|| key.to_string());
    let mut layout = tip.begin_layout();
    layout.set_min_label_width(80);
    if slot.locked.get() {
        layout.add_item().set_label(&format!("{}:", entity_text("EC_Locked")), 0.9, 0.3, 0.3, 1.0);
    }
    let row = layout.add_item();
    row.set_label(&format!("{}:", entity_text("EC_Stored")), 1.0, 1.0, 0.8, 1.0);
    let items = slot.stored();
    row.set_value(&format!("{}/{}", items.len(), slot.capacity), 1.0, 1.0, 1.0, 1.0);
    let left = tip.pad_left.get();
    let mut y = layout.render(left, tip.pad_top.get(), &element);
    tip.end_layout(layout);

    let mut layout = tip.begin_layout();
    layout.set_min_label_width(80);
    let mut at = y;
    let mut seen: Vec<String> = Vec::new();
    for item in items.iter().rev() {
        let name = full_type(item);
        if !seen.contains(&name) {
            crate::item_tooltip::do_tooltip_embedded(c.thread, item, &element, Some(&mut layout), at)?;
            at += pz_ui::tooltip::ObjectTooltip::line_spacing();
            seen.push(name);
        }
    }
    y = layout.render(left, y.max(layout.offset_y), &element);
    tip.end_layout(layout);
    finish(&element, y + tip.pad_bottom.get());
    Ok(())
}

fn finish(element: &pz_ui::UIElement, height: i32) {
    element.set_height(f64::from(height));
    if element.get_width() < 150.0 {
        element.set_width(150.0);
    }
}

/// `doProgressSlotTooltip` and `doPreviewSlotTooltip`: a line above, and the
/// rows below.
pub(crate) fn titled_tooltip(
    t: &mut Thread,
    tooltip: &Value,
    title: &str,
    rows: Option<impl FnOnce(&mut Layout) -> LuaResult<()>>,
) -> LuaResult<()> {
    call_or(t, tooltip, "render", &[], Value::Nil)?;
    let element = crate::bind_ui::element_of(tooltip).ok_or_else(npe)?;
    let tip = pz_ui::tooltip::ObjectTooltip::of(&element).ok_or_else(|| wrong("ObjectTooltip"))?;
    let (left, top) = (tip.pad_left.get(), tip.pad_top.get());
    let font = call_or(t, tooltip, "getFont", &[], Value::Nil)?;
    let mut args = vec![font, Value::str(title), Value::from(left), Value::from(top)];
    args.extend(VALUE.map(|v| Value::Num(f64::from(v))));
    call_or(t, tooltip, "DrawText", &args, Value::Nil)?;
    call_or(t, tooltip, "adjustWidth", &[Value::from(left), Value::str(title)], Value::Nil)?;
    let mut y = top + pz_ui::tooltip::ObjectTooltip::line_spacing();
    if let Some(rows) = rows {
        let mut layout = tip.begin_layout();
        layout.set_min_label_width(80);
        rows(&mut layout)?;
        y = layout.render(left, y + 5, &element);
        tip.end_layout(layout);
    }
    finish(&element, y + tip.pad_bottom.get());
    Ok(())
}

impl Machine {
    /// `doProgressTooltip`.
    pub(crate) fn progress_rows(&self, layout: &mut Layout, data: &Value) {
        let craft = craft_arg(data);
        if self.crafts.borrow().is_empty() {
            return row(layout, &text("EC_CraftLogicTooltip_NoCraftInProgress"), None);
        }
        if let Some(craft) = craft {
            let progress = (craft.progress() * 100.0) as i32;
            row(layout, &format!("{}:", text("EC_CraftLogicTooltip_Progress")), Some(&format!("{progress}%")));
            let left = craft.time() as i32 - craft.elapsed.get() as i32;
            let time = format!(
                "{:02}d {:02}h {:02}m {:02}s",
                left.div_euclid(86400),
                left / 3600 % 24,
                left / 60 % 60,
                left % 60
            );
            row(layout, &format!("{}:", text("EC_CraftLogicTooltip_TimeRemaining")), Some(&time));
        }
        if self.kind != ComponentType::DryingCraftLogic {
            return;
        }
        let factor = self.drying_factor();
        let wetness = craft.map_or(0.0, |c| c.wetness.get());
        let feels = match factor {
            f if f <= 0.0 => "Frozen",
            f if f < 0.9 => "Cold",
            f if f >= 2.0 => "Hot",
            f if f > 1.1 => "Warm",
            _ => "Normal",
        };
        let feels = text(&format!("EC_CraftLogicTooltip_Temperature{feels}"));
        row(layout, &format!("{}:", text("EC_CraftLogicTooltip_Temperature")), Some(&feels));
        if wetness > 0.0 {
            let wet = format!("{:.0}%", wetness * 100.0);
            row(layout, &format!("{}:", text("EC_CraftLogicTooltip_Wetness")), Some(&wet));
        }
        let rate = if wetness > 0.0 || factor <= 0.0 {
            let mut why = Vec::new();
            if factor <= 0.0 {
                why.push(text("EC_CraftLogicTooltip_TemperatureCold"));
            }
            if wetness > 0.0 {
                why.push(text("EC_CraftLogicTooltip_Wet"));
            }
            format!("{} ({})", text("EC_CraftLogicTooltip_Paused"), why.join(", "))
        } else {
            format!("{factor:.1}x")
        };
        row(layout, &format!("{}:", text("EC_CraftLogicTooltip_DryingRate")), Some(&rate));
    }

    /// `getStatusIconsForInputItem`: hot, frozen or wet.
    pub(crate) fn status_icons(&self, data: &Value) -> Value {
        if self.kind != ComponentType::DryingCraftLogic || self.crafts.borrow().is_empty() {
            return Value::Nil;
        }
        let factor = self.drying_factor();
        // As big as the letters of the game are.
        let scale = pz_ui::tooltip::ObjectTooltip::line_spacing() as f32 / 19.0;
        let size = if scale < 1.0 { 12 } else if scale < 2.0 { 24 } else { 48 };
        let wet = craft_arg(data).is_some_and(|c| c.wetness.get() > 0.0);
        let icons = [("hot", factor >= 1.35), ("frozen", factor <= 0.0), ("wet", wet)];
        let textures = icons.iter().filter(|(_, on)| *on).filter_map(|(name, _)| {
            let path = format!("media/ui/Entity/SlotStatus/{name}_{size}.png");
            let texture = pz_render::get_shared_texture_ref(&path).ok().flatten()?;
            Some(crate::bind_render::texture_value_ref(Some(&texture)))
        });
        list_value(textures.collect())
    }

    /// `getItemsInProgress()`: for each thing being made, how many of each kind
    /// went in.
    pub(crate) fn items_in_progress(&self) -> TableRef {
        let out = TableRef::new();
        let sm = crate::bind_registry::shared_script_manager();
        for craft in self.crafts.borrow().iter() {
            let counts = TableRef::new();
            for item in craft.inputs() {
                let Some(script) = sm.get_script(ScriptType::Item, &full_type(item)) else { continue };
                let script = script_value(Some(&script));
                let n = counts.rawget(&script).as_num().unwrap_or(0.0);
                counts.rawset(script, Value::Num(n + 1.0));
            }
            out.rawset(Value::Object(craft.clone()), Value::Table(counts));
        }
        out
    }

    /// `getOutputItems()` once it can start: how many of each kind come out.
    pub(crate) fn would_come_out(&self) -> TableRef {
        let out = TableRef::new();
        let sm = crate::bind_registry::shared_script_manager();
        for name in self.would_make.borrow().iter() {
            let Some(script) = sm.get_script(ScriptType::Item, name) else { continue };
            let script = script_value(Some(&script));
            let n = out.rawget(&script).as_num().unwrap_or(0.0);
            out.rawset(script, Value::Num(n + 1.0));
        }
        out
    }

    pub(crate) fn recipes(&self) -> &[ScriptRef] {
        &self.recipes
    }

    pub(crate) fn entity(&self) -> &str {
        &self.entity
    }

    pub(crate) fn current_recipe(&self) -> Option<ScriptRef> {
        let crafts = self.crafts.borrow();
        crafts.first().map(|c| c.recipe.clone()).or_else(|| self.chosen.borrow().clone())
    }

    pub(crate) fn choose(&self, recipe: Option<ScriptRef>) {
        *self.chosen.borrow_mut() = recipe;
        self.would_make.borrow_mut().clear();
    }
}

fn component(b: &ClassBuilder) {
    b.method("isValid", |c| Ok(c.push(true)));
    b.method("getGameEntity", |c| {
        let v = machine_arg(&c.arg(0))?.owner_value()?;
        Ok(c.push(v))
    });
}

fn logic(t: &mut Thread) {
    let b = &expose_class(t, CRAFT_LOGIC, Some(COMPONENT));
    component(b);
    type Get = fn(&Rc<Machine>) -> LuaResult<Value>;
    fn name(s: &Option<String>) -> Value {
        s.as_deref().map(Value::str).unwrap_or_default()
    }
    let getters: &[(&str, Get)] = &[
        ("getStartMode", |m| Ok(enum_value(START_MODE_CLASS, m.start_mode.name()))),
        ("isStartRequested", |m| Ok(Value::Bool(m.start.borrow().is_some()))),
        ("isStopRequested", |m| Ok(Value::Bool(m.stop.get()))),
        ("getRequestingPlayer", |m| Ok(m.start.borrow().clone().unwrap_or_default())),
        ("isDoAutomaticCraftCheck", |m| Ok(Value::Bool(m.check.get()))),
        ("getActiveCraftCount", |m| Ok(Value::from(m.crafts.borrow().len() as i32))),
        ("getInputsGroupName", |m| Ok(name(&m.inputs))),
        ("getOutputsGroupName", |m| Ok(name(&m.outputs))),
        ("getActionAnimOverride", |m| Ok(name(&m.anim))),
        ("getRecipeTagQuery", |m| Ok(name(&m.query))),
        ("getInputResources", |m| Ok(slots_value(m.input_slots()))),
        ("getOutputResources", |m| Ok(slots_value(m.output_slots()))),
        ("isRunning", |m| Ok(Value::Bool(!m.crafts.borrow().is_empty()))),
        ("getCurrentRecipe", |m| Ok(script_value(m.current_recipe().as_ref()))),
        ("getFreeOutputSlotCount", |m| Ok(Value::from(m.free_outputs()))),
        ("getAllInProgressCraftData", |m| {
            Ok(list_value(m.crafts.borrow().iter().map(|c| Value::Object(c.clone())).collect()))
        }),
        ("isNoContainerOrEmpty", |m| Ok(Value::Bool(m.crafts.borrow().is_empty()))),
        ("isFinished", |m| Ok(Value::Bool(m.crafts.borrow().iter().any(|c| c.progress() >= 1.0)))),
    ];
    for (name, get) in getters {
        b.method(name, move |c| {
            let v = get(&machine_arg(&c.arg(0))?)?;
            Ok(c.push(v))
        });
    }
    b.method("getRecipes", |c| {
        let m = machine_arg(&c.arg(0))?;
        let list = c.arg(1);
        if list.is_nil() {
            return Ok(c.push(script_list(&m.recipes)));
        }
        for recipe in &m.recipes {
            call_or(c.thread, &list, "add", &[script_value(Some(recipe))], Value::Nil)?;
        }
        Ok(c.push(list))
    });
    b.method("getProgress", |c| {
        let v = craft_arg(&c.arg(1)).map_or(0.0, Craft::progress);
        Ok(c.push(v))
    });
    b.method("setRecipe", |c| {
        let recipe = script_arg(&c.arg(1));
        machine_arg(&c.arg(0))?.choose(recipe);
        Ok(0)
    });
    b.method("getPossibleRecipe", |c| {
        let m = machine_arg(&c.arg(0))?;
        let chosen = m.chosen.borrow().clone();
        for recipe in chosen.iter().chain(&m.recipes) {
            if m.could_make(c.thread, recipe, &[])?.is_some() {
                return Ok(c.push(script_value(Some(recipe))));
            }
        }
        Ok(c.push(Value::Nil))
    });
    b.method("canStart", |c| {
        let (m, player) = (machine_arg(&c.arg(0))?, c.arg(1));
        let v = m.can_start(c.thread, &player, &[])?;
        Ok(c.push(v))
    });
    b.method("canStartWithInventoryItems", |c| {
        let (m, player) = (machine_arg(&c.arg(0))?, c.arg(1));
        let items = items_of(&c.arg(2))?;
        let v = m.can_start(c.thread, &player, &items)?;
        Ok(c.push(v))
    });
    b.method("willInputsAccommodate", |c| {
        let v = machine_arg(&c.arg(0))?.will_inputs_accommodate(&items_of(&c.arg(1))?);
        Ok(c.push(v))
    });
    // `start(player)`: at the next step, if it still can.
    for name in ["start", "sendStartRequest"] {
        b.method(name, |c| {
            let (m, player) = (machine_arg(&c.arg(0))?, c.arg(1));
            if m.can_start(c.thread, &player, &[])? {
                *m.start.borrow_mut() = Some(player);
            }
            Ok(0)
        });
    }
    for name in ["stop", "sendStopRequest"] {
        b.method(name, |c| {
            let (m, player) = (machine_arg(&c.arg(0))?, c.arg(1));
            let mine = m.start_mode != StartMode::Manual || m.is_using(&player)?;
            if !m.crafts.borrow().is_empty() && (mine || c.arg(2).truthy()) {
                m.stop.set(true);
            }
            Ok(0)
        });
    }
    b.method("sendCraftLogicSync", |_| Ok(0));

    // What is being made, asked for what the data of a recipe answers.
    let b = &expose_class(t, DATA, None);
    for name in [
        "getRecipe",
        "getAllInputItems",
        "getAllConsumedItems",
        "getAllRecordedConsumedItems",
        "getAllCreatedItems",
        "getAllKeepInputItems",
        "getAllDestroyInputItems",
        "getAllNotKeepInputItems",
        "getAllInputItemsWithFlag",
        "getFirstInputItemWithFlag",
        "getFirstInputFluidWithFlag",
        "getFirstCreatedItem",
        "getEatPercentage",
        "getVariableInputRatio",
        "getElapsedTime",
        "getModData",
    ] {
        b.method_unless::<super::super::logic::RecipeDataObject>(name, move |c| {
            let v = craft_answer(&c.arg(0), &c.arg(1), name)?;
            Ok(c.push(v))
        });
    }
}

/// What the data of a recipe answers, for one being made.
fn craft_answer(v: &Value, asked: &Value, name: &str) -> LuaResult<Value> {
    let craft = craft_arg(v).ok_or_else(|| wrong("CraftRecipeData"))?;
    let first = |items: &[ItemRef]| items.first().map_or(Ok(Value::Nil), try_item_value);
    match name {
        "getRecipe" => Ok(script_value(Some(&craft.recipe))),
        "getAllInputItems" => items_value(&craft.of_lines(|_| true)?),
        "getAllConsumedItems" | "getAllNotKeepInputItems" => items_value(&craft.of_lines(|i| !i.is_keep())?),
        "getAllRecordedConsumedItems" => {
            items_value(&craft.of_lines(|i| !i.is_keep() && !i.has_flag(InputFlag::DontRecordInput))?)
        }
        "getAllKeepInputItems" => items_value(&craft.of_lines(InputScript::is_keep)?),
        "getAllDestroyInputItems" => items_value(&craft.of_lines(InputScript::is_destroy)?),
        "getAllInputItemsWithFlag" | "getFirstInputItemWithFlag" => {
            let flag = super::super::logic::input_flag(asked)?;
            let items = craft.of_lines(|i| i.has_flag(flag))?;
            if name.starts_with("getAll") { items_value(&items) } else { first(&items) }
        }
        // (A machine takes its fluids from pipes, not from what goes in.)
        "getFirstInputFluidWithFlag" => Ok(Value::Nil),
        "getEatPercentage" => Ok(Value::Num(0.0)),
        "getAllCreatedItems" => items_value(&craft.made.borrow()),
        "getFirstCreatedItem" => first(&craft.made.borrow()),
        "getVariableInputRatio" => Ok(Value::Num(f64::from(craft.ratio))),
        "getElapsedTime" => Ok(Value::Num(craft.elapsed.get())),
        _ => Ok(Value::Table(craft.mod_data.clone())),
    }
}
