//! Build 42.22 `zombie.entity.components.fluids.Fluid` and
//! `zombie.iso.objects.IsoBarricade`.

use crate::bind_java_util::JavaList;
use crate::bind_misc_classes::color_value_of;
use crate::bind_world_object::{object_from_value, ISO_OBJECT};
use crate::expose::{expose_class, JavaEnum};
use pz_entity::{FluidInfo, FluidRef, Lookup};
use pz_kahlua::value::LuaObject;
use pz_kahlua::{LuaError, LuaResult, NativeCall, Thread, Value};
use pz_scripts::objects::definitions::{FluidCategory, FluidDefinitionScript, FluidType, PoisonEffect};
use pz_scripts::ScriptType;
use pz_world::objects::{IsoBarricade as WorldBarricade, ObjectKind};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub const FLUID_CLASS: &str = "zombie.entity.components.fluids.Fluid";
const FLUID_TYPE_CLASS: &str = "zombie.entity.components.fluids.FluidType";
const FLUID_CATEGORY_CLASS: &str = "zombie.entity.components.fluids.FluidCategory";
pub const ISO_BARRICADE_CLASS: &str = "zombie.iso.objects.IsoBarricade";

pub const MAX_PLANKS: i32 = 4;
pub const PLANK_HEALTH: i32 = 1000;
pub const METAL_BAR_HEALTH: i32 = 3000;
pub const METAL_HEALTH: i32 = 5000;
pub const METAL_HEALTH_DAMAGED: i32 = 2500;

/// The static fields of `Fluid`: a field's name and the fluid's own.
const STATIC_FLUIDS: [(&str, FluidType); 27] = [
    ("Water", FluidType::Water),
    ("TaintedWater", FluidType::TaintedWater),
    ("Petrol", FluidType::Petrol),
    ("Alcohol", FluidType::RubbingAlcohol),
    ("PoisonPotent", FluidType::PoisonPotent),
    ("Beer", FluidType::Beer),
    ("Whiskey", FluidType::Whiskey),
    ("SodaPop", FluidType::SodaPop),
    ("Coffee", FluidType::Coffee),
    ("Tea", FluidType::Tea),
    ("Wine", FluidType::Wine),
    ("Bleach", FluidType::Bleach),
    ("Blood", FluidType::Blood),
    ("Honey", FluidType::Honey),
    ("Mead", FluidType::Mead),
    ("Acid", FluidType::Acid),
    ("SpiffoJuice", FluidType::SpiffoJuice),
    ("SecretFlavoring", FluidType::SecretFlavoring),
    ("CarbonatedWater", FluidType::CarbonatedWater),
    ("CleaningLiquid", FluidType::CleaningLiquid),
    ("CowMilk", FluidType::CowMilk),
    ("SheepMilk", FluidType::SheepMilk),
    ("AnimalBlood", FluidType::AnimalBlood),
    ("AnimalGrease", FluidType::AnimalGrease),
    ("Dye", FluidType::Dye),
    ("HairDye", FluidType::HairDye),
    ("AnimalMilk", FluidType::AnimalMilk),
];

/// A `Fluid`. All it knows is which one it is: the rest is in the game's
/// scripts, read when it is asked.
struct LuaFluid {
    fluid: FluidRef,
    name: String,
}

impl LuaObject for LuaFluid {
    fn class_name(&self) -> &str {
        FLUID_CLASS
    }
    fn to_lua_string(&self) -> String {
        self.name.clone()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

thread_local! {
    /// One object per fluid: Lua compares them with `==`.
    static FLUIDS: RefCell<HashMap<String, Value>> = RefCell::new(HashMap::new());
}

type FluidScript = Rc<RefCell<FluidDefinitionScript>>;

/// The fluids the scripts define, in the order they were read, with the
/// name `Fluid.Get` knows each by.
fn defined() -> Vec<(FluidRef, FluidScript)> {
    let sm = crate::bind_registry::shared_script_manager();
    let of = |script: FluidScript| {
        let fluid = {
            let script = script.borrow();
            match script.fluid_type() {
                FluidType::Modded => FluidRef::Modded(script.fluid_type_string()?.to_string()),
                kind => FluidRef::of(kind),
            }
        };
        Some((fluid, script))
    };
    sm.get_all::<FluidDefinitionScript>(ScriptType::FluidDefinition).into_iter().filter_map(of).collect()
}

fn info(fluid: &FluidRef) -> Option<FluidInfo> {
    let env = crate::bind_items::item_env();
    match env.entity()?.fluid_by_name(&fluid.name()) {
        Lookup::Found(info) => Some(info),
        _ => None,
    }
}

fn fluid_arg(c: &NativeCall<'_>, i: usize) -> LuaResult<FluidRef> {
    fluid_ref_of(&c.arg(i)).ok_or_else(|| LuaError::runtime("expected a Fluid"))
}

/// `f` on the script of the fluid the call is about.
fn script_of<R>(c: &NativeCall<'_>, f: impl FnOnce(&FluidDefinitionScript) -> R) -> LuaResult<Option<R>> {
    let script = crate::bind_item_name::fluid_script(&fluid_arg(c, 0)?);
    Ok(script.map(|s| f(&s.borrow())))
}

/// `Fluid.getAllFluids()` the filter of a recipe's line lets through: those
/// it names, and of the categories it names.
pub(crate) fn fluids_of_line(any: bool, names: &[String], categories: &[String]) -> Vec<Value> {
    let allowed = |fluid: &FluidRef, script: &FluidDefinitionScript| {
        let name = fluid.name();
        (names.is_empty() || names.iter().any(|n| n.eq_ignore_ascii_case(&name)))
            && (categories.is_empty()
                || script.categories().iter().any(|c| categories.iter().any(|n| n == c.name())))
    };
    let fluids = defined().into_iter().filter(|(fluid, script)| any || allowed(fluid, &script.borrow()));
    fluids.map(|(fluid, _)| fluid_of_ref(&fluid)).collect()
}

/// The fluid a `Fluid`, a `FluidType` or a name stands for.
pub(crate) fn fluid_ref_of(v: &Value) -> Option<FluidRef> {
    match v {
        Value::Str(s) => {
            let fluid = FluidRef::named(s);
            crate::bind_fluid_container::moves::is_registered(&fluid.name()).then_some(fluid)
        }
        Value::Object(o) => match o.as_any().downcast_ref::<LuaFluid>() {
            Some(fl) => Some(fl.fluid.clone()),
            None => o
                .as_any()
                .downcast_ref::<JavaEnum>()
                .filter(|e| e.class == FLUID_TYPE_CLASS)
                .map(|e| FluidRef::named(e.name)),
        },
        _ => None,
    }
}

/// The `Fluid` object of a fluid.
pub(crate) fn fluid_of_ref(fluid: &FluidRef) -> Value {
    let name = fluid.name();
    let object = |name: String| Value::Object(Rc::new(LuaFluid { fluid: fluid.clone(), name }));
    FLUIDS.with(|all| all.borrow_mut().entry(name.clone()).or_insert_with(|| object(name)).clone())
}

/// A `FluidCategory` or its name.
pub(crate) fn fluid_category(v: &Value) -> Option<FluidCategory> {
    let name = match v {
        Value::Str(s) => s.to_string(),
        Value::Object(o) => {
            o.as_any().downcast_ref::<JavaEnum>().filter(|e| e.class == FLUID_CATEGORY_CLASS)?.name.to_string()
        }
        _ => return None,
    };
    FluidCategory::ALL.iter().copied().find(|cat| cat.name().eq_ignore_ascii_case(&name))
}

pub(crate) fn reset_session_handles() {}

pub fn register(thread: &mut Thread) {
    register_fluid(thread);
    register_iso_barricade(thread);
}

fn register_fluid(thread: &mut Thread) {
    let fl = expose_class(thread, FLUID_CLASS, Some("java.lang.Object"));
    for (name, kind) in STATIC_FLUIDS {
        fl.field(name, fluid_of_ref(&FluidRef::of(kind)));
    }

    fl.static_fn("Get", |c| {
        let fluid = match &c.arg(0) {
            Value::Str(name) => {
                let known = crate::bind_fluid_container::moves::is_registered(name);
                known.then(|| FluidRef::named(name))
            }
            other => fluid_ref_of(other),
        };
        Ok(c.push(fluid.map_or(Value::Nil, |f| fluid_of_ref(&f))))
    });
    fl.static_fn("getAllFluids", |c| {
        let all = fluids_of_line(true, &[], &[]);
        Ok(c.push(Value::Object(Rc::new(JavaList::new(all)))))
    });
    fl.static_fn("getAllFluidItemsDebug", |c| {
        Ok(c.push(Value::Object(Rc::new(JavaList::new(Vec::new())))))
    });
    fl.static_fn("FluidsInitialized", |c| Ok(c.push(true)));
    fl.static_fn("Reset", |_c| Ok(0));

    fl.method("isVanilla", |c| {
        let v = script_of(c, |s| s.is_vanilla())?.unwrap_or(false);
        Ok(c.push(v))
    });
    for name in ["toString", "getFluidTypeString"] {
        fl.method(name, |c| {
            let name = fluid_arg(c, 0)?.name();
            Ok(c.push(Value::str(&name)))
        });
    }
    fl.method("getFluidType", |c| {
        let kind = match fluid_arg(c, 0)? {
            FluidRef::Type(id) => pz_entity::fluids::fluid_type_from_id(id).unwrap_or(FluidType::None),
            FluidRef::Modded(_) => FluidType::Modded,
        };
        let class = c.thread.globals().get_str("FluidType");
        let v = match class.as_table().map(|t| t.get_str(kind.name())) {
            Some(v) if !v.is_nil() => v,
            _ => Value::Object(Rc::new(JavaEnum {
                class: FLUID_TYPE_CLASS,
                name: kind.name(),
                ordinal: FluidType::ALL.iter().position(|k| *k == kind).unwrap_or(0) as i32,
            })),
        };
        Ok(c.push(v))
    });
    fl.method("getColor", |c| {
        let [r, g, b, a] = info(&fluid_arg(c, 0)?).map_or([1.0; 4], |i| i.color);
        Ok(c.push(color_value_of(r, g, b, a)))
    });
    fl.method("isCategory", |c| {
        let v = match fluid_category(&c.arg(1)) {
            Some(k) => script_of(c, |s| s.categories().contains(&k))?.unwrap_or(false),
            None => false,
        };
        Ok(c.push(v))
    });
    fn shown(c: &NativeCall<'_>) -> LuaResult<String> {
        let key = script_of(c, |s| s.display_name().to_string())?;
        Ok(key.map_or("<unknown_fluid>".to_string(), |k| crate::bind_item_name::fluid_text(&k)))
    }
    for name in ["getDisplayName", "getTranslatedName"] {
        fl.method(name, |c| {
            let v = shown(c)?;
            Ok(c.push(Value::str(&v)))
        });
    }
    fl.method("getTranslatedNameLower", |c| {
        let v = shown(c)?.to_lowercase();
        Ok(c.push(Value::str(&v)))
    });
    fl.method("canBlendWith", |c| {
        let (one, other) = (fluid_arg(c, 0)?, fluid_arg(c, 1)?);
        let v = pz_entity::factory::can_blend_with(&one, info(&one).as_ref(), &other, info(&other).as_ref());
        Ok(c.push(v))
    });
    fl.method("isPoisonous", |c| {
        let v = script_of(c, |s| s.poison_max_effect() != PoisonEffect::None)?.unwrap_or(false);
        Ok(c.push(v))
    });
    fl.method("getProperties", |c| {
        let v = crate::bind_fluid_container::moves::fluid_properties(&fluid_arg(c, 0)?);
        Ok(c.push(v))
    });
    fl.method("getScript", |c| {
        let v = match crate::bind_item_name::fluid_script(&fluid_arg(c, 0)?) {
            Some(script) => {
                crate::bind_scripts::script_value(Some(&pz_scripts::ScriptRef::from_shared(script)))
            }
            None => Value::Nil,
        };
        Ok(c.push(v))
    });
}

fn with_barricade<R>(v: &Value, f: impl FnOnce(&WorldBarricade) -> R) -> LuaResult<R> {
    let obj = object_from_value(v)
        .ok_or_else(|| LuaError::runtime("expected IsoBarricade receiver"))?;
    let body = obj
        .object
        .try_borrow()
        .map_err(|_| LuaError::runtime("IsoBarricade borrowed"))?;
    match &body.kind {
        ObjectKind::Barricade(b) => Ok(f(b)),
        _ => Err(LuaError::runtime("receiver is not an IsoBarricade")),
    }
}

fn register_iso_barricade(thread: &mut Thread) {
    let bar = expose_class(thread, ISO_BARRICADE_CLASS, Some(ISO_OBJECT));

    bar.field("MAX_PLANKS", Value::Num(MAX_PLANKS as f64));
    bar.field("PLANK_HEALTH", Value::Num(PLANK_HEALTH as f64));
    bar.field("METAL_BAR_HEALTH", Value::Num(METAL_BAR_HEALTH as f64));
    bar.field("METAL_HEALTH", Value::Num(METAL_HEALTH as f64));
    bar.field("METAL_HEALTH_DAMAGED", Value::Num(METAL_HEALTH_DAMAGED as f64));

    bar.method("getObjectName", |c| Ok(c.push("Barricade")));
    bar.method("getNumPlanks", |c| {
        let n = with_barricade(&c.arg(0), |b| {
            b.plank_health.iter().filter(|&&h| h > 0).count() as i32
        })?;
        Ok(c.push(n))
    });
    bar.method("canAddPlank", |c| {
        let ok = with_barricade(&c.arg(0), |b| {
            b.metal_health <= 0
                && b.metal_bar_health <= 0
                && b.plank_health.iter().any(|&h| h <= 0)
        })?;
        Ok(c.push(ok))
    });
    bar.method("isMetal", |c| {
        let v = with_barricade(&c.arg(0), |b| b.metal_health > 0)?;
        Ok(c.push(v))
    });
    bar.method("isMetalBar", |c| {
        let v = with_barricade(&c.arg(0), |b| b.metal_bar_health > 0)?;
        Ok(c.push(v))
    });
    bar.method("isBlockVision", |c| {
        let v = with_barricade(&c.arg(0), |b| {
            b.metal_health > 0 || b.plank_health.iter().filter(|&&h| h > 0).count() >= 3
        })?;
        Ok(c.push(v))
    });
    bar.method("isDestroyed", |c| {
        let v = with_barricade(&c.arg(0), |b| {
            b.metal_health <= 0
                && b.metal_bar_health <= 0
                && b.plank_health.iter().all(|&h| h <= 0)
        })?;
        Ok(c.push(v))
    });
    bar.method("getHealth", |c| {
        let h = with_barricade(&c.arg(0), |b| {
            if b.metal_health > 0 {
                b.metal_health
            } else if b.metal_bar_health > 0 {
                b.metal_bar_health
            } else {
                b.plank_health.iter().copied().sum()
            }
        })?;
        Ok(c.push(h))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pz_kahlua::{stdlib, TableRef};

    /// What a fluid is comes from the scripts: here two of the game's own
    /// kinds and one nobody knows.
    fn scripts() -> pz_scripts::ScriptManager {
        let sm = pz_scripts::ScriptManager::new();
        sm.parse_script(
            pz_scripts::ScriptLoadMode::Init,
            "module Base {
                fluid Water { r = 0.1, g = 0.2, b = 0.9, DisplayName = Agua,
                    Categories { Beverage, Water, } }
                fluid Bleach { r = 1, g = 1, b = 1, DisplayName = Lejia,
                    Categories { Hazardous, }
                    Poison { maxEffect = Extreme, minAmount = 0.1, diluteRatio = 0.25, } }
                fluid Lemonade { r = 1, g = 1, b = 0, DisplayName = Limonada,
                    Categories { Beverage, } }
            }",
        )
        .unwrap();
        let base = sm.get_module("Base").unwrap();
        base.bucket(ScriptType::FluidDefinition).load_scripts(&sm, pz_scripts::ScriptLoadMode::Init);
        sm
    }

    #[test]
    fn fluid_and_iso_barricade_lua() {
        reset_session_handles();
        crate::bind_registry::install_script_manager(Rc::new(scripts()));
        let mut t = Thread::new(TableRef::new());
        stdlib::install(&mut t, None).unwrap();
        crate::bind_java_util::register(&mut t);
        crate::bind_misc_classes::register(&mut t, None);
        crate::bind_world_object::register_classes(&mut t);
        register(&mut t);

        let src = r#"
            local function assert(v, msg)
                if not v then error(msg or "assertion failed") end
            end

            assert(Fluid.Petrol ~= nil and Fluid.AnimalMilk ~= nil)
            assert(Fluid.Alcohol:getFluidTypeString() == "RubbingAlcohol")
            assert(Fluid.Water:getFluidTypeString() == "Water")
            assert(Fluid.Water:getDisplayName() == 'Agua', Fluid.Water:getDisplayName())
            assert(Fluid.Water:isPoisonous() == false and Fluid.Bleach:isPoisonous() == true, 'poison')
            assert(Fluid.Water:getScript() ~= nil and Fluid.Petrol:getScript() == nil, 'script')
            assert(Fluid.Petrol:getDisplayName() == '<unknown_fluid>')
            local all = Fluid.getAllFluids()
            assert(all:size() == 3, 'three')
            local found = {}
            for i=0,all:size()-1 do found[all:get(i):getFluidTypeString()] = all:get(i) end
            assert(found.Water == Fluid.Water and found.Lemonade ~= nil, 'the same object')
            assert(Fluid.FluidsInitialized() == true)

            assert(IsoBarricade.MAX_PLANKS == 4)
            assert(IsoBarricade.PLANK_HEALTH == 1000)
            assert(IsoBarricade.METAL_HEALTH == 5000)
        "#;
        let f = stdlib::load_string(src, Some("fluid_barricade"), t.globals().clone()).unwrap();
        t.pcall(&f, &[]).unwrap();

        let names = |v: Vec<Value>| v.iter().map(|v| fluid_ref_of(v).unwrap().name()).collect::<Vec<_>>();
        let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(names(fluids_of_line(false, &words(&["Bleach"]), &[])), ["Bleach"]);
        assert_eq!(names(fluids_of_line(false, &[], &words(&["Water"]))), ["Water"]);
        assert_eq!(names(fluids_of_line(false, &words(&["Lemonade"]), &words(&["Water"]))), Vec::<String>::new());
    }
}
