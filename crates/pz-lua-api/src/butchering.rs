//! What is left of an animal: the corpse the butcher works on, the item it
//! is carried as and how it looks (`AnimalVisual`). The hook is in
//! [`crate::live_objects::hook`].

use std::any::Any;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use pz_characters::pz_animals::look::AnimalLook;
use pz_inventory::shared::ItemRef;
use pz_inventory::InventoryItem;
use pz_kahlua::value::LuaObject;
use pz_kahlua::{LuaError, LuaResult, NativeCall, Thread, Value};
use pz_world::object_mod_data::LiveModData;
use pz_world::save::visual::{CorpseVisual, DeadBodyRef, IsoDeadBody};

use crate::bind_character_sim::{character_value, LuaGameCharacterRef};
use crate::bind_dead_body::{dead_body_of, dead_body_value, ISO_DEAD_BODY};
use crate::bind_character_sim::ISO_ANIMAL_CLASS;
use crate::bind_iso_animal::full_name;
use crate::bind_world_object::borrowed;
use crate::expose::{expose_class, int_arg, num_arg, str_arg, ClassBuilder};
use crate::live_animals;

const ANIMAL_VISUAL: &str = "zombie.core.skinnedmodel.visual.AnimalVisual";

fn runtime(e: impl std::fmt::Display) -> LuaError {
    LuaError::runtime(e.to_string())
}

// ---- the corpse ----

/// `IsoDeadBody.setAnimalData(died)`: Lua writes in the corpse what can be
/// taken from it, and it keeps the name the animal went by.
pub fn fill_body(thread: &mut Thread, animal: &LuaGameCharacterRef, body: &DeadBodyRef) -> LuaResult<()> {
    let (table, name) = {
        let a = animal.try_borrow().map_err(|_| borrowed("IsoAnimal"))?;
        let Some(f) = a.animal_fields() else { return Ok(()) };
        let mut b = body.try_borrow_mut().map_err(|_| borrowed("IsoDeadBody"))?;
        (b.install_runtime_mod_data().map_err(runtime)?, full_name(&f.animal))
    };
    let fill = thread.globals().get_str("setAnimalBodyData");
    if !fill.is_nil() {
        thread.call1(&fill, &[character_value(animal), Value::Table(table)])?;
    }
    if let Some(corpse) = body.try_borrow_mut().map_err(|_| borrowed("IsoDeadBody"))?.animal.as_mut() {
        corpse.custom_name = name;
    }
    Ok(())
}

/// Moves the corpse, and with it the square it is on.
fn place(body: &DeadBodyRef, to: impl FnOnce(&mut (f32, f32, f32))) -> LuaResult<()> {
    let square = |(x, y, z): (f32, f32, f32)| (x.floor() as i32, y.floor() as i32, z.floor() as i32);
    let (old, new) = {
        let b = body.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?;
        let old = (b.base.x, b.base.y, b.base.z);
        let mut new = old;
        to(&mut new);
        (old, new)
    };
    let moves = square(old) != square(new);
    let was_there = moves && crate::carrying::take_up(body)?;
    {
        let mut b = body.try_borrow_mut().map_err(|_| borrowed("IsoDeadBody"))?;
        (b.base.x, b.base.y, b.base.z) = new;
    }
    if was_there {
        crate::lua_zombies::put_down(square(new), body);
    }
    Ok(())
}

/// `changeRotStage(stage)`: as if it had died that rotten.
fn rot(b: &mut IsoDeadBody, stage: i32) {
    let at_death = std::mem::replace(&mut b.animal_rot_stage_at_death, stage);
    match &mut b.visual {
        CorpseVisual::Animal { rot_stage, .. } => *rot_stage = (i32::from(*rot_stage) - at_death + stage) as i8,
        CorpseVisual::Human(_) => b.zombie_rot_stage_at_death = stage,
    }
}

/// `getInvIcon()`: the picture of the corpse as rotten as it is.
fn icon(b: &IsoDeadBody) -> String {
    let (CorpseVisual::Animal { rot_stage, .. }, Some(a)) = (&b.visual, &b.animal) else { return String::new() };
    match rot_stage {
        -1 | 0 => a.inv_icon.clone(),
        1 => format!("{}Rotten", a.inv_icon),
        _ => b.skel_inv_icon.clone(),
    }
}

/// `getAnimalGenome()`: the genes it was born with.
fn genes(b: &IsoDeadBody) -> Value {
    let genes = b.animal.iter().flat_map(|a| &a.genome).map(|g| {
        crate::bind_iso_animal::gene_value(pz_characters::pz_animals::AnimalGene::from_save(g))
    });
    crate::bind_java_util::list_value(genes.collect())
}

fn dead_bodies(thread: &mut Thread) {
    let b = &expose_class(thread, ISO_DEAD_BODY, None);
    fn on<R>(c: &NativeCall<'_>, f: impl FnOnce(&mut IsoDeadBody) -> R) -> LuaResult<R> {
        let body = this(c)?;
        let mut body = body.try_borrow_mut().map_err(|_| borrowed("IsoDeadBody"))?;
        Ok(f(&mut body))
    }
    fn this(c: &NativeCall<'_>) -> LuaResult<DeadBodyRef> {
        dead_body_of(&c.arg(0)).ok_or_else(|| LuaError::runtime("expected IsoDeadBody receiver"))
    }
    let get = |name: &'static str, f: fn(&mut IsoDeadBody) -> Value| {
        b.method(name, move |c| {
            let v = on(c, f)?;
            Ok(c.push(v))
        });
    };
    let of_animal = |name: &'static str, f: fn(&pz_world::save::visual::AnimalCorpse) -> Value| {
        b.method(name, move |c| {
            let v = on(c, |b| b.animal.as_ref().map(f))?;
            Ok(c.push(v.unwrap_or_default()))
        });
    };
    fn breed(b: &mut IsoDeadBody) -> Value {
        b.install_runtime_mod_data().map(|t| t.get_str("AnimalBreed")).unwrap_or_default()
    }
    of_animal("getAnimalType", |a| Value::str(&a.animal_type));
    of_animal("getAnimalSize", |a| Value::Num(f64::from(a.size)));
    of_animal("getCustomName", |a| Value::str(&a.custom_name));
    of_animal("getAnimalGeneticDisorder", |a| {
        crate::bind_java_util::list_value(a.disorders.iter().map(|d| Value::str(d)).collect())
    });
    get("getAnimalGenome", |b| genes(b));
    get("getBreed", breed);
    get("getCarcassName", |b| {
        let breed = breed(b);
        let kind = b.animal.as_ref().map(|a| a.animal_type.as_str()).unwrap_or_default();
        match breed.as_str().filter(|b| !b.is_empty() && !kind.is_empty()) {
            Some(breed) => Value::from(format!("{kind}{breed}")),
            None => Value::str(""),
        }
    });
    get("getInvIcon", |b| Value::from(icon(b)));
    get("hasAnimalParts", |b| b.says("parts").into());
    get("isAnimalSkeleton", |b| b.says("skeleton").into());
    get("isSkinRemoved", |b| b.says("skinned").into());
    b.method("setModData", |c| {
        let table = c.arg(1).as_table().cloned();
        on(c, |b| {
            b.base.mod_data = None;
            b.runtime_mod_data = table.map(LiveModData);
        })?;
        Ok(0)
    });
    b.method("setX", |c| {
        let v = num_arg(c, 1) as f32;
        place(&this(c)?, |p| p.0 = v)?;
        Ok(0)
    });
    b.method("setY", |c| {
        let v = num_arg(c, 1) as f32;
        place(&this(c)?, |p| p.1 = v)?;
        Ok(0)
    });
    b.method("setZ", |c| {
        let v = num_arg(c, 1) as f32;
        place(&this(c)?, |p| p.2 = v)?;
        Ok(0)
    });
    b.method("changeRotStage", |c| {
        let (body, stage) = (this(c)?, int_arg(c, 1));
        if stage > 4 {
            crate::carrying::take_up(&body)?;
        } else {
            on(c, |b| rot(b, stage))?;
        }
        Ok(0)
    });
    // `becomeCorpseItem(remote)`: the item, once the corpse is off its
    // square.
    b.method("becomeCorpseItem", |c| {
        let body = this(c)?;
        let Some(item) = crate::carrying::item_with(&body)? else { return Ok(c.push(Value::Nil)) };
        if crate::carrying::take_up(&body)? {
            crate::bind_character_sim::fire_event(c.thread, "OnContainerUpdate", &[dead_body_value(&body)]);
        }
        Ok(c.push(crate::bind_items::item_value(&item)))
    });
    b.method("getAnimalVisual", |c| {
        let body = this(c)?;
        let animal = body.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?.animal.is_some();
        Ok(c.push(if animal { visual_value(Owner::Dead(body)) } else { Value::Nil }))
    });
}

// ---- the item ----

thread_local! {
    /// The item each corpse was last made into (`createdCorpseItem`) and
    /// the corpse each item was last opened as (`deadBodyObject`).
    static PAIRS: RefCell<Vec<(Weak<RefCell<IsoDeadBody>>, Weak<RefCell<InventoryItem>>)>> = const { RefCell::new(Vec::new()) };
}

pub fn reset() {
    PAIRS.with(|p| p.borrow_mut().clear());
}

/// The item made of `body` before, while somebody has it.
pub(crate) fn made_of(body: &DeadBodyRef) -> Option<ItemRef> {
    PAIRS.with(|p| p.borrow().iter().find(|(b, _)| b.as_ptr() == Rc::as_ptr(body)).and_then(|(_, i)| i.upgrade()))
}

pub(crate) fn belong(body: &DeadBodyRef, item: &ItemRef) {
    PAIRS.with(|p| {
        let mut p = p.borrow_mut();
        p.retain(|(b, i)| b.strong_count() > 0 && i.strong_count() > 0 && i.as_ptr() != Rc::as_ptr(item));
        p.push((Rc::downgrade(body), Rc::downgrade(item)));
    });
}

/// `getItem()` of an animal's corpse: name, picture, weight, age and what
/// is left to take from it.
pub(crate) fn dress_item(body: &IsoDeadBody, item: &ItemRef) -> LuaResult<()> {
    let Some(a) = &body.animal else {
        if body.is_skeleton() {
            let mut i = item.borrow_mut();
            (i.actual_weight, i.weight, i.custom_weight) = (7.0, 7.0, true);
        }
        return Ok(());
    };
    let bones = body.says("skeleton");
    let picture = if bones { &body.skel_inv_icon } else { &a.inv_icon };
    let texture = |name: &str| pz_render::get_shared_texture_ref(name).map_err(|e| LuaError::runtime(format!("{e:?}")));
    // Without pictures (the tests) an item is only its data.
    if item.borrow().textures.live_slot().is_some() {
        let whole = texture(picture)?;
        if whole.is_some() {
            pz_inventory::item_texture::set_texture_ref(item, whole.as_ref()).map_err(runtime_host)?;
        }
        let rotten = texture(&format!("{}Rotten", a.inv_icon))?.or(whole);
        pz_inventory::item_texture::set_rotten_texture_ref(item, rotten.as_ref()).map_err(runtime_host)?;
    }
    let table = match &body.runtime_mod_data {
        Some(LiveModData(table)) => Some(pz_inventory::moddata::live_to_archive(table).map_err(runtime)?),
        None => body.base.mod_data.clone(),
    };
    let death_age = match &body.runtime_mod_data {
        Some(LiveModData(table)) => table.get_str("deathAge").as_num(),
        None => None,
    };
    let stage = match &body.visual {
        CorpseVisual::Animal { rot_stage, .. } => *rot_stage,
        CorpseVisual::Human(_) => -1,
    };
    let mut i = item.borrow_mut();
    if let Some(table) = table {
        let copy = pz_inventory::moddata::adopt_archive(&table).map_err(runtime)?;
        for (key, value) in copy.try_entries().map_err(|_| borrowed("the corpse's mod data"))? {
            if let Some(key) = key.as_str() {
                i.set_mod_data_value(key, Some(value)).map_err(runtime)?;
            }
        }
    }
    let name = if bones { "IGUI_Item_AnimalSkeleton" } else { "IGUI_Item_AnimalCorpse" };
    i.name = crate::item_tooltip::tr_args(name, &[&a.custom_name]);
    i.custom_name = true;
    (i.actual_weight, i.weight, i.custom_weight) = (a.weight, a.weight, true);
    if let pz_inventory::item::ItemKind::Food(food) = &mut i.kind {
        let (off, gone) = (food.off_age as f32, food.off_age_max as f32);
        food.age = match death_age {
            _ if stage == 1 => gone,
            Some(hours) if hours > 24.0 => off,
            _ => 0.0,
        };
    }
    Ok(())
}

fn runtime_host(e: pz_entity::runtime_load::RuntimeHostError) -> LuaError {
    LuaError::runtime(format!("{e:?}"))
}

fn items(thread: &mut Thread) {
    let b = &expose_class(thread, "zombie.inventory.InventoryItem", None);
    // `deadBodyObject`: the corpse inside.
    b.method("getDeadBodyObject", |c| {
        let item = crate::bind_world_object::item_argument(&c.arg(0))?;
        let known = PAIRS.with(|p| {
            let p = p.borrow();
            p.iter().find(|(_, i)| i.as_ptr() == Rc::as_ptr(&item)).and_then(|(b, _)| b.upgrade())
        });
        let body = known.or_else(|| {
            let body = crate::carrying::body_in(&item.borrow())?;
            Some(Rc::new(RefCell::new(body)))
        });
        let Some(body) = body else { return Ok(c.push(Value::Nil)) };
        belong(&body, &item);
        // Lua holds it for as long as it needs it.
        Ok(c.push(dead_body_value(&body)))
    });
    let b = &expose_class(thread, "zombie.inventory.types.Food", None);
    let says = |b: &ClassBuilder, name: &'static str, key: &'static str| {
        b.method(name, move |c| {
            let item = crate::bind_world_object::item_argument(&c.arg(0))?;
            let v = item.borrow().mod_data_value(key).map_err(runtime)?;
            let v = matches!(v, Some(Value::Bool(true))) || v.is_some_and(|v| v.as_str() == Some("true"));
            Ok(c.push(v))
        });
    };
    says(b, "hasAnimalParts", "parts");
    says(b, "isAnimalSkeleton", "skeleton");
}

// ---- AnimalVisual ----

#[derive(Clone)]
enum Owner {
    Alive(LuaGameCharacterRef),
    Dead(DeadBodyRef),
}

struct LuaAnimalVisual(Owner);

impl LuaObject for LuaAnimalVisual {
    fn class_name(&self) -> &str {
        ANIMAL_VISUAL
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn super_classes(&self) -> &[&'static str] {
        &["zombie.core.skinnedmodel.visual.BaseVisual"]
    }
}

fn visual_value(owner: Owner) -> Value {
    Value::Object(Rc::new(LuaAnimalVisual(owner)))
}

impl Owner {
    fn of(v: &Value) -> Option<Owner> {
        let Value::Object(o) = v else { return None };
        o.as_any().downcast_ref::<LuaAnimalVisual>().map(|v| v.0.clone())
    }

    /// The skin's name and `animalRotStage`.
    fn get(&self) -> LuaResult<(String, i8)> {
        match self {
            Owner::Alive(a) => {
                let a = a.try_borrow().map_err(|_| borrowed("IsoAnimal"))?;
                let f = a.animal_fields();
                Ok(f.map(|f| (f.animal.skin_texture_name.clone().unwrap_or_default(), f.animal.rot_stage)).unwrap_or_default())
            }
            Owner::Dead(b) => match &b.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?.visual {
                CorpseVisual::Animal { skin_texture_name, rot_stage } => Ok((skin_texture_name.clone(), *rot_stage)),
                CorpseVisual::Human(_) => Ok((String::new(), -1)),
            },
        }
    }

    fn set(&self, skin: String, stage: i8) -> LuaResult<()> {
        match self {
            Owner::Alive(a) => {
                if let Some(f) = a.try_borrow_mut().map_err(|_| borrowed("IsoAnimal"))?.animal_fields_mut() {
                    f.animal.skin_texture_name = Some(skin).filter(|s| !s.is_empty());
                    f.animal.rot_stage = stage;
                }
            }
            Owner::Dead(b) => {
                if let CorpseVisual::Animal { skin_texture_name, rot_stage } =
                    &mut b.try_borrow_mut().map_err(|_| borrowed("IsoDeadBody"))?.visual
                {
                    (*skin_texture_name, *rot_stage) = (skin, stage);
                }
            }
        }
        Ok(())
    }

    fn says(&self, key: &str) -> LuaResult<bool> {
        Ok(match self {
            Owner::Alive(a) => a.try_borrow().map_err(|_| borrowed("IsoAnimal"))?.says(key),
            Owner::Dead(b) => b.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?.says(key),
        })
    }

    /// The kind and the texture its breed rots into.
    fn kind(&self) -> LuaResult<(String, String)> {
        Ok(match self {
            Owner::Alive(a) => {
                let a = a.try_borrow().map_err(|_| borrowed("IsoAnimal"))?;
                let animal = a.animal_fields().map(|f| &f.animal);
                let rotten = animal.and_then(|a| a.breed()).and_then(|b| b.rotten_texture.clone());
                (animal.and_then(|a| a.animal_type.clone()).unwrap_or_default(), rotten.unwrap_or_default())
            }
            Owner::Dead(b) => {
                let b = b.try_borrow().map_err(|_| borrowed("IsoDeadBody"))?;
                (b.animal.as_ref().map(|a| a.animal_type.clone()).unwrap_or_default(), b.rotten_texture.clone())
            }
        })
    }

    /// `getSkinTexture()`.
    fn skin(&self) -> LuaResult<String> {
        let ((skin, rot_stage), (kind, rotten)) = (self.get()?, self.kind()?);
        let look = AnimalLook {
            kind: &kind,
            skin: &skin,
            rotten: &rotten,
            rot_stage,
            corpse: matches!(self, Owner::Dead(_)),
            skeleton: false,
            skinned: self.says("skinned")?,
            headless: false,
            fleece: false,
        };
        let live = live_animals::current();
        let shown = live.as_ref().and_then(|l| l.defs.def(&kind)).map(|def| look.skin(def).to_string());
        Ok(shown.unwrap_or(skin))
    }
}

fn visuals(thread: &mut Thread) {
    let b = &expose_class(thread, ANIMAL_VISUAL, None);
    fn this(c: &NativeCall<'_>) -> LuaResult<Owner> {
        Owner::of(&c.arg(0)).ok_or_else(|| LuaError::runtime("Expected an AnimalVisual"))
    }
    b.method("copyFrom", |c| {
        let (skin, stage) = Owner::of(&c.arg(1)).map_or(Ok((String::new(), -1)), |o| o.get())?;
        this(c)?.set(skin, stage)?;
        Ok(0)
    });
    b.method("clear", |c| {
        this(c)?.set(String::new(), -1)?;
        Ok(0)
    });
    b.method("setSkinTextureName", |c| {
        let owner = this(c)?;
        let (_, stage) = owner.get()?;
        owner.set(str_arg(c, 1).map(|s| s.to_string()).unwrap_or_default(), stage)?;
        Ok(0)
    });
    b.method("getSkinTexture", |c| {
        let skin = this(c)?.skin()?;
        Ok(c.push(if skin.is_empty() { Value::Nil } else { Value::from(skin) }))
    });
    b.method("getAnimalType", |c| {
        let (kind, _) = this(c)?.kind()?;
        Ok(c.push(Value::from(kind)))
    });
    for (name, key) in [("isSkinRemoved", "skinned"), ("isSkeleton", "skeleton")] {
        b.method(name, move |c| {
            let v = this(c)?.says(key)?;
            Ok(c.push(v))
        });
    }
    let b = &expose_class(thread, ISO_ANIMAL_CLASS, None);
    b.method("getAnimalVisual", |c| {
        let animal = crate::bind_character_sim::chr_from_value(&c.arg(0)).ok_or_else(|| LuaError::runtime("Expected an IsoAnimal"))?;
        Ok(c.push(visual_value(Owner::Alive(animal))))
    });
}

pub(crate) fn register(thread: &mut Thread) {
    dead_bodies(thread);
    items(thread);
    visuals(thread);
}

#[cfg(test)]
mod tests {
    use super::*;
    use pz_kahlua::TableRef;
    use pz_world::save::visual::AnimalCorpse;

    fn carcass() -> DeadBodyRef {
        let mut b = IsoDeadBody::for_tests(3.5, 4.5, 0.0);
        b.was_zombie = false;
        b.visual = CorpseVisual::Animal { skin_texture_name: "Coat".into(), rot_stage: 0 };
        b.skel_inv_icon = "Bones".into();
        b.animal = Some(AnimalCorpse {
            animal_type: "cow".into(),
            size: 1.5,
            genome: Vec::new(),
            disorders: vec!["dwarf".into()],
            custom_name: "Daisy".into(),
            corpse_item: String::new(),
            weight: 80.0,
            inv_icon: "Cow".into(),
            shadow: [0.0; 3],
        });
        Rc::new(RefCell::new(b))
    }

    #[test]
    fn lua_works_on_what_is_left_of_an_animal() {
        let mut t = Thread::new(TableRef::new());
        pz_kahlua::stdlib::install(&mut t, None).unwrap();
        crate::bind_java_util::register(&mut t);
        crate::bind_character_sim::register_shared(&mut t);
        crate::bind_dead_body::register(&mut t);
        crate::carrying::register(&mut t);
        register(&mut t);
        let (body, other) = (carcass(), carcass());
        t.globals().set_str("body", dead_body_value(&body));
        t.globals().set_str("other", dead_body_value(&other));
        let code = r#"
            local function same(a, b) if a ~= b then error(tostring(a) .. " is not " .. tostring(b)) end end
            same(body:getAnimalType(), "cow")
            same(body:getAnimalSize(), 1.5)
            same(body:getWeight(), 80)
            same(body:getCustomName(), "Daisy")
            same(body:getAnimalGeneticDisorder():get(0), "dwarf")
            same(body:getCarcassName(), "")
            local data = { AnimalBreed = "angus", parts = true }
            body:setModData(data)
            same(body:getModData(), data)
            same(body:getCarcassName(), "cowangus")
            same(body:hasAnimalParts(), true)
            data.parts = nil
            same(body:hasAnimalParts(), false)
            same(body:isAnimalSkeleton(), false)
            data.skeleton = "true"
            same(body:isAnimalSkeleton(), true)
            same(body:getInvIcon(), "Cow")
            body:changeRotStage(1)
            same(body:getInvIcon(), "CowRotten")
            body:changeRotStage(2)
            same(body:getInvIcon(), "Bones")
            other:getAnimalVisual():setSkinTextureName("Spots")
            body:getAnimalVisual():copyFrom(other:getAnimalVisual())
            same(body:getAnimalVisual():getSkinTexture(), "Spots")
            same(body:getInvIcon(), "Cow")
            body:setZ(0.25)
            same(body:getZ(), 0.25)
        "#;
        let f = pz_kahlua::stdlib::load_string(code, Some("butchering_test"), t.globals().clone()).unwrap();
        t.pcall(&f, &[]).unwrap_or_else(|(e, trace)| panic!("{e:?}\n{trace}"));
        assert_eq!(body.borrow().animal_rot_stage_at_death, 2);
    }
}
