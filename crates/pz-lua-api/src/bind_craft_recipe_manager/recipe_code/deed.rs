//! What the functions of the recipes work with: the data of the recipe just
//! made and who made it, asked by name as Lua would.

use crate::bind_items::{item_arg_value, try_item_value, ItemRef};
use crate::bind_java_util::JavaList;
use crate::item_tooltip::chr::static_field;
use pz_inventory::ItemClass;
use pz_kahlua::{LuaError, LuaResult, Thread, Value};
use pz_scripts::objects::entity::components::crafting::CraftRecipe;

pub(super) fn npe() -> LuaError {
    LuaError::Runtime { message: String::new(), class: "java.lang.NullPointerException" }
}

/// `list.getFirst()` of an empty list.
fn nothing() -> LuaError {
    LuaError::Runtime { message: String::new(), class: "java.util.NoSuchElementException" }
}

pub(super) fn first(items: &[ItemRef]) -> LuaResult<ItemRef> {
    items.first().cloned().ok_or_else(nothing)
}

pub(super) fn is(item: &ItemRef, class: ItemClass) -> bool {
    let c = item.borrow().template.class;
    c == class || (class == ItemClass::Clothing && c == ItemClass::AlarmClockClothing)
}

pub(super) fn tagged(item: &ItemRef, tag: &str) -> bool {
    item.borrow().has_tag(tag)
}

/// `item.is(ItemKey…)`: names without their module, which is `Base`.
pub(super) fn is_one_of(item: &ItemRef, names: &[&str]) -> bool {
    let full = item.borrow().get_full_type();
    full.strip_prefix("Base.").is_some_and(|n| names.contains(&n))
}

/// `new` of a type of the game.
pub(super) fn made(name: &str) -> LuaResult<ItemRef> {
    let full = if name.contains('.') { name.to_string() } else { format!("Base.{name}") };
    crate::bind_items::try_create_item(&full, 1.0)?.ok_or_else(npe)
}

/// `Rand.NextBool(n)`.
pub(super) fn one_in(n: i32) -> bool {
    pz_core::random::next(n) == 0
}

/// `Rand.NextInclusive(from, to)`.
pub(super) fn from_to(from: i32, to: i32) -> i32 {
    pz_core::random::next_range(from, to + 1)
}

pub(super) struct Deed<'a> {
    pub t: &'a mut Thread,
    pub data: Value,
    pub chr: Value,
}

impl Deed<'_> {
    /// `v.name(args)`; nobody answering is an error.
    pub fn ask(&mut self, v: &Value, name: &str, args: &[Value]) -> LuaResult<Value> {
        let f = self.t.table_get(v, &Value::str(name))?;
        if f.is_nil() {
            return Err(LuaError::runtime(format!("{} has no {name}", pz_kahlua::stdlib::java_class_name(v))));
        }
        let mut all = vec![v.clone()];
        all.extend_from_slice(args);
        self.t.call1(&f, &all)
    }

    pub fn of(&mut self, item: &ItemRef, name: &str) -> LuaResult<Value> {
        self.ask(&try_item_value(item)?, name, &[])
    }

    pub fn num(&mut self, item: &ItemRef, name: &str) -> LuaResult<f32> {
        Ok(self.of(item, name)?.as_num().unwrap_or(0.0) as f32)
    }

    pub fn yes(&mut self, item: &ItemRef, name: &str) -> LuaResult<bool> {
        Ok(self.of(item, name)?.truthy())
    }

    /// The text of an answer; none when empty.
    pub fn text(&mut self, item: &ItemRef, name: &str) -> LuaResult<Option<String>> {
        Ok(self.of(item, name)?.as_str().filter(|s| !s.is_empty()).map(str::to_string))
    }

    pub fn set(&mut self, item: &ItemRef, name: &str, to: impl Into<Value>) -> LuaResult<()> {
        self.ask(&try_item_value(item)?, name, &[to.into()]).map(drop)
    }

    /// `setX(getX() * by)`, `X` being what follows the first three letters.
    pub fn scale(&mut self, item: &ItemRef, what: &str, by: f32) -> LuaResult<()> {
        let now = self.num(item, &format!("get{what}"))?;
        self.set(item, &format!("set{what}"), f64::from(now * by))
    }

    pub fn condition(&mut self, item: &ItemRef, by: i32) {
        item.borrow_mut().condition += by;
    }

    /// The mod data of an item.
    pub fn notes(&mut self, item: &ItemRef) -> LuaResult<pz_kahlua::TableRef> {
        match self.of(item, "getModData")? {
            Value::Table(t) => Ok(t),
            _ => Err(npe()),
        }
    }

    fn list(&mut self, v: Value) -> LuaResult<Vec<ItemRef>> {
        let Value::Object(o) = v else { return Err(npe()) };
        let list = o.as_any().downcast_ref::<JavaList>().ok_or_else(npe)?;
        Ok(list.snapshot().iter().filter_map(item_arg_value).collect())
    }

    /// One of the lists of the data of the recipe.
    pub fn items(&mut self, name: &str) -> LuaResult<Vec<ItemRef>> {
        let data = self.data.clone();
        let list = self.ask(&data, name, &[])?;
        self.list(list)
    }

    pub fn used(&mut self) -> LuaResult<Vec<ItemRef>> {
        self.items("getAllConsumedItems")
    }

    pub fn kept(&mut self) -> LuaResult<Vec<ItemRef>> {
        self.items("getAllKeepInputItems")
    }

    pub fn created(&mut self) -> LuaResult<Vec<ItemRef>> {
        self.items("getAllCreatedItems")
    }

    pub fn used_of(&mut self, class: ItemClass) -> LuaResult<Vec<ItemRef>> {
        Ok(self.used()?.into_iter().filter(|i| is(i, class)).collect())
    }

    pub fn created_of(&mut self, class: ItemClass) -> LuaResult<Vec<ItemRef>> {
        Ok(self.created()?.into_iter().filter(|i| is(i, class)).collect())
    }

    pub fn used_tagged(&mut self, tag: &str) -> LuaResult<Vec<ItemRef>> {
        Ok(self.used()?.into_iter().filter(|i| tagged(i, tag)).collect())
    }

    pub fn used_named(&mut self, names: &[&str]) -> LuaResult<Vec<ItemRef>> {
        Ok(self.used()?.into_iter().filter(|i| is_one_of(i, names)).collect())
    }

    /// `getAllInputItemsWithFlag(flag)`.
    pub fn flagged(&mut self, flag: &str) -> LuaResult<Vec<ItemRef>> {
        let data = self.data.clone();
        let list = self.ask(&data, "getAllInputItemsWithFlag", &[Value::str(flag)])?;
        self.list(list)
    }

    pub fn first_flagged(&mut self, flag: &str) -> LuaResult<Option<ItemRef>> {
        Ok(self.flagged(flag)?.into_iter().next())
    }

    /// What the recipe says.
    pub fn recipe<R>(&mut self, read: impl FnOnce(&CraftRecipe) -> R) -> LuaResult<R> {
        let Value::Object(o) = self.recipe_value()? else { return Err(npe()) };
        let handle = o.as_any().downcast_ref::<crate::bind_scripts::ScriptHandle>().ok_or_else(npe)?;
        handle.read(read)
    }

    pub fn recipe_value(&mut self) -> LuaResult<Value> {
        let data = self.data.clone();
        self.ask(&data, "getRecipe", &[])
    }

    pub fn pocket(&mut self) -> LuaResult<Value> {
        let chr = self.chr.clone();
        if chr.is_nil() {
            return Err(npe());
        }
        self.ask(&chr, "getInventory", &[])
    }

    /// `addItemToCharacterInventory(character, item)`.
    pub fn give(&mut self, item: &ItemRef) -> LuaResult<()> {
        let pocket = self.pocket()?;
        self.ask(&pocket, "AddItem", &[try_item_value(item)?]).map(drop)
    }

    pub fn give_new(&mut self, name: &str) -> LuaResult<ItemRef> {
        let item = made(name)?;
        self.give(&item)?;
        Ok(item)
    }

    pub fn take(&mut self, item: &ItemRef) -> LuaResult<()> {
        let pocket = self.pocket()?;
        self.ask(&pocket, "Remove", &[try_item_value(item)?]).map(drop)
    }

    pub fn level(&mut self, perk: &str) -> LuaResult<i32> {
        let perk = static_field(self.t, "Perks", perk);
        self.level_in(perk)
    }

    pub fn level_in(&mut self, perk: Value) -> LuaResult<i32> {
        let chr = self.chr.clone();
        if chr.is_nil() {
            return Err(npe());
        }
        Ok(self.ask(&chr, "getPerkLevel", &[perk])?.as_num().unwrap_or(0.0) as i32)
    }

    pub fn has_trait(&mut self, name: &str) -> LuaResult<bool> {
        let chr = self.chr.clone();
        crate::item_tooltip::chr::has_trait(self.t, &chr, name)
    }

    /// `Translator.getText(key, args…)`.
    pub fn says(&mut self, key: &str, args: &[&str]) -> LuaResult<String> {
        let mut all = vec![Value::str(key)];
        all.extend(args.iter().map(|a| Value::str(a)));
        let v = self.global("getText", &all)?;
        Ok(v.as_str().unwrap_or(key).to_string())
    }

    /// A function of Lua, by its path.
    pub fn global(&mut self, path: &str, args: &[Value]) -> LuaResult<Value> {
        let f = crate::bind_item_container::function_object(self.t, path);
        if f.is_nil() {
            return Err(npe());
        }
        self.t.call1(&f, args)
    }

    /// Good news over the head of who made it.
    pub fn halo(&mut self, text: &str) -> LuaResult<()> {
        let chr = self.chr.clone();
        self.global("HaloTextHelper.addGoodText", &[chr, Value::str(text)]).map(drop)
    }

    /// How it looks in the inventory and on the floor.
    pub fn looks(&mut self, item: &ItemRef, texture: &str, on_floor: &str) -> LuaResult<()> {
        let texture = self.global("getTexture", &[Value::str(texture)])?;
        self.set(item, "setTexture", texture)?;
        self.set(item, "setWorldStaticModel", Value::str(on_floor))
    }

    /// `setColor(item, color)`.
    pub fn colour(&mut self, item: &ItemRef, rgb: [f32; 3]) {
        let mut i = item.borrow_mut();
        [i.color_red, i.color_green, i.color_blue] = rgb;
        i.col = [rgb[0], rgb[1], rgb[2], 1.0];
        i.custom_color = true;
        let worn = crate::bind_items::as_loot::is_clothing(&i);
        if let Some(visual) = i.visual.as_mut().filter(|_| worn) {
            visual.tint = Some(rgb);
        }
    }
}
