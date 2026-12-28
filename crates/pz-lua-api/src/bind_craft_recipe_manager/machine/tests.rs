use super::*;
use pz_entity::context::BasicContext;
use pz_entity::factory::{create_from_script, EntityKind, FactoryInput, FactoryRng};
use pz_inventory::dictionary::{DictionaryInfo, WorldDictionary};
use pz_inventory::factory::ScriptItems;
use pz_scripts::ScriptManager;
use pz_world::{ObjectKind, ObjectSlot};

const SCRIPTS: &str = "module Base {
    item Herb { DisplayName = Herb, ItemType = base:normal, Weight = 0.1, }
    item HerbDry { DisplayName = HerbDry, ItemType = base:normal, Weight = 0.1, }
    item Hide { DisplayName = Hide, ItemType = base:normal, Weight = 0.1, }
    item HideDry { DisplayName = HideDry, ItemType = base:normal, Weight = 0.1, }
    craftRecipe DryHerb { time = 48, Tags = TestRack, inputs { item variable[1:20] [Base.Herb], } outputs { item variable[1:20] Base.HerbDry, } }
    craftRecipe DryHide { time = 48, Tags = TestRack, inputs { item 1 [Base.Hide], } outputs { item 1 Base.HideDry, } }
    entity Rack {
        component Resources {
            group ins { Item@Input@3, }
            group outs { Item@Output@3@StackAny, }
        }
        component DryingCraftLogic { Recipes = TestRack, StartMode = Manual, inputGroup = ins, outputGroup = outs, }
    }
}";

struct NoRandom;
impl FactoryRng for NoRandom {
    fn next_int(&mut self, _: i32) -> i32 {
        0
    }
    fn next_float(&mut self, min: f32, _: f32) -> f32 {
        min
    }
}

fn scripts() -> Rc<ScriptManager> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pz-machine-{}-{n}", std::process::id()));
    std::fs::create_dir_all(dir.join("media/scripts")).unwrap();
    std::fs::write(dir.join("media/scripts/test.txt"), SCRIPTS).unwrap();
    let sm = ScriptManager::new();
    sm.enable_texture_capture();
    let _ = sm.registries.get("item_type").unwrap().borrow_mut().register_id("base:normal", true);
    sm.statics.items.borrow_mut().constants.insert("item_type", "NORMAL", "base:normal");
    sm.load(&pz_fs::GameFs::new(dir.clone()), &[]).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    sm.get_module("Base").unwrap().bucket(ScriptType::Item).load_scripts(&sm, pz_scripts::ScriptLoadMode::Init);
    sm.post_world_dictionary_init();
    Rc::new(sm)
}

/// A thread, and a rack of the script above with nothing in it.
fn rack() -> (Thread, IsoObjectRef) {
    reset();
    let sm = scripts();
    crate::bind_registry::install_script_manager(sm.clone());
    let mut t = Thread::new(TableRef::new());
    pz_kahlua::stdlib::install(&mut t, None).unwrap();
    crate::bind_java_util::register(&mut t);
    crate::bind_items::register(&mut t);
    crate::bind_items::install_item_env(Rc::new(crate::bind_items::GameItemEnv::new(None)));

    let mut dictionary = WorldDictionary::new();
    for (i, name) in ["Herb", "HerbDry", "Hide", "HideDry"].iter().enumerate() {
        let id = i as i16 + 1;
        let script = sm.find_item(name, true).unwrap().downcast::<pz_scripts::objects::items::Item>().unwrap();
        script.borrow_mut().entity.set_registry_id(id).unwrap();
        dictionary.items.insert(
            id,
            DictionaryInfo {
                registry_id: id,
                module_name: "Base".into(),
                name: name.to_string(),
                full_type: format!("Base.{name}"),
                mod_id: "pz-vanilla".into(),
                is_modded: false,
                exists_as_vanilla: true,
                obsolete: false,
                removed: false,
                mod_overrides: None,
            },
        );
    }
    install_items(Some(Rc::new(ScriptItems::new(&sm, dictionary, &Default::default()))));
    warm(20.0);

    let object = ObjectSlot::new(IsoObject::new(1, ObjectKind::Object, None)).ref_handle();
    let script = sm.get_script(ScriptType::Entity, "Base.Rack").unwrap().downcast::<GameEntityScript>().unwrap();
    let ctx = BasicContext::default();
    let values = create_from_script(
        &script.borrow(),
        "Base.Rack",
        EntityKind::IsoObject { multi_square_master: true },
        &mut FactoryInput { ctx: &ctx, rng: &mut NoRandom, dictionary: &|_, _| None },
    );
    object.borrow_mut().components =
        pz_inventory::item_components::ItemComponents::from_values_unowned(values).map_err(|e| e.error).unwrap();
    (t, object)
}

fn warm(degrees: f32) {
    let time = crate::bind_climate::shared_game_time();
    time.borrow_mut().climate.vars.floats[pz_core::weather::manager::FLOAT_TEMPERATURE].final_value = degrees;
}

fn put(slot: &Slot, name: &str, count: usize) {
    for _ in 0..count {
        let item = crate::bind_items::try_create_item(&format!("Base.{name}"), 1.0).unwrap().unwrap();
        assert!(slot.accepts(&item), "{name}");
        slot.items.borrow_mut().push(item);
    }
}

fn held(slot: &Slot) -> Vec<String> {
    slot.items.borrow().iter().map(full_type).collect()
}

/// Asks for it to start, past whose hands are on it.
fn start(t: &mut Thread, m: &Rc<Machine>) {
    *m.start.borrow_mut() = Some(Value::Nil);
    m.tick(t).unwrap();
}

#[test]
fn herbs_put_on_the_rack_dry_with_time_and_come_out_dried() {
    let (mut t, object) = rack();
    let m = machine_of(&object).unwrap().unwrap();
    assert_eq!((m.input_slots().len(), m.output_slots().len(), m.recipes.len()), (1, 1, 2));
    let (ins, outs) = (m.input_slots()[0].clone(), m.output_slots()[0].clone());
    put(&ins, "Herb", 2);
    // One slot holds one kind of thing, and no more than fits.
    let hide = crate::bind_items::try_create_item("Base.Hide", 1.0).unwrap().unwrap();
    assert!(!ins.accepts(&hide));

    assert!(!m.is_busy());
    start(&mut t, &m);
    assert!(held(&ins).is_empty());
    assert_eq!(m.crafts.borrow()[0].outputs, ["Base.HerbDry", "Base.HerbDry"]);
    assert_eq!(m.free_outputs(), 1);
    // 48 seconds of the game at 20 degrees: twenty steps, and what twenty
    // times 2.4 lacks to be 48.
    for _ in 0..19 {
        m.tick(&mut t).unwrap();
    }
    assert!((m.crafts.borrow()[0].progress() - 0.95).abs() < 1e-6);
    for _ in 0..2 {
        m.tick(&mut t).unwrap();
        assert_eq!(m.crafts.borrow().len(), 1);
    }
    m.tick(&mut t).unwrap();
    assert!(m.crafts.borrow().is_empty());
    assert_eq!(held(&outs), ["Base.HerbDry", "Base.HerbDry"]);
    assert_eq!(m.free_outputs(), 1);
}

#[test]
fn cold_stops_it_heat_speeds_it_and_rain_has_to_dry_first() {
    assert_eq!([-5.0, 0.0, 10.0, 20.0, 40.0, 50.0].map(factor_at), [0.0, 0.0, 0.25, 1.0, 2.0, 2.0]);
    assert_eq!(dried(10.0, 0.0, 1.0, 0.0), (12.4, 0.0));
    assert_eq!(dried(10.0, 0.0, 2.0, 0.0), (14.8, 0.0));
    let (elapsed, wet) = dried(10.0, 0.0, 1.0, 1.0);
    assert!(elapsed == 10.0 && (wet - 0.0024).abs() < 1e-12);
    // It drips before it goes on.
    assert_eq!(dried(10.0, 0.5, 1.0, 0.0).0, 10.0);
    assert_eq!(dried(10.0, 0.0001, 1.0, 0.0), (12.4, 0.0));
    assert_eq!(dried(10.0, 1.0, 0.0, 0.0), (10.0, 1.0));

    let (mut t, object) = rack();
    let m = machine_of(&object).unwrap().unwrap();
    put(&m.input_slots()[0], "Hide", 1);
    start(&mut t, &m);
    warm(-3.0);
    for _ in 0..50 {
        m.tick(&mut t).unwrap();
    }
    assert_eq!(m.crafts.borrow()[0].elapsed.get(), 0.0);
}

#[test]
fn what_is_drying_is_saved_and_the_time_away_counts() {
    let (mut t, object) = rack();
    let m = machine_of(&object).unwrap().unwrap();
    put(&m.input_slots()[0], "Herb", 3);
    start(&mut t, &m);
    m.crafts.borrow()[0].mod_data.set_str("mine", 7.0);
    for _ in 0..5 {
        m.tick(&mut t).unwrap();
    }
    put(&m.input_slots()[0], "Hide", 1);
    // As the map keeps it, twice: what is read is written the same.
    let mut again = m.clone();
    for _ in 0..2 {
        again.write().unwrap();
        assert!(is_making(&object).unwrap());
        MACHINES.with(|list| list.borrow_mut().clear());
        again = machine_of(&object).unwrap().unwrap();
        assert!(!Rc::ptr_eq(&again, &m));
    }
    assert_eq!(held(&again.input_slots()[0]), ["Base.Hide"]);
    {
        let crafts = again.crafts.borrow();
        assert_eq!(crafts.len(), 1);
        assert!((crafts[0].elapsed.get() - 12.0).abs() < 1e-9);
        assert_eq!(crafts[0].applied[0].len(), 3);
        assert_eq!(crafts[0].outputs, ["Base.HerbDry"; 3]);
        assert_eq!(crafts[0].mod_data.get_str("mine").as_num(), Some(7.0));
    }
    // An hour later, at twenty degrees, it is dry.
    let seen = again.seen.get().unwrap();
    again.seen.set(Some(seen - 1.0));
    again.catch_up(&mut t).unwrap();
    assert_eq!(again.crafts.borrow()[0].progress(), 1.0);
    again.tick(&mut t).unwrap();
    assert_eq!(held(&again.output_slots()[0]), ["Base.HerbDry"; 3]);
}

#[test]
fn stopping_gives_back_what_went_in_and_breaking_it_empties_it() {
    let (mut t, object) = rack();
    let m = machine_of(&object).unwrap().unwrap();
    let ins = m.input_slots()[0].clone();
    put(&ins, "Herb", 2);
    start(&mut t, &m);
    m.stop.set(true);
    m.tick(&mut t).unwrap();
    assert!(m.crafts.borrow().is_empty());
    assert_eq!(held(&ins), ["Base.Herb", "Base.Herb"]);

    start(&mut t, &m);
    put(&ins, "Hide", 1);
    let all: Vec<String> = take_everything(&object).unwrap().iter().map(full_type).collect();
    assert_eq!(all, ["Base.Herb", "Base.Herb", "Base.Hide"]);
    assert!(held(&ins).is_empty() && m.crafts.borrow().is_empty());
}

#[test]
fn it_does_not_start_without_room_nor_with_what_it_does_not_take() {
    let (mut t, object) = rack();
    let m = machine_of(&object).unwrap().unwrap();
    let (ins, outs) = (m.input_slots()[0].clone(), m.output_slots()[0].clone());
    start(&mut t, &m);
    assert!(m.crafts.borrow().is_empty(), "nothing in it");
    put(&outs, "HideDry", 2);
    put(&ins, "Herb", 2);
    start(&mut t, &m);
    assert!(m.crafts.borrow().is_empty(), "two do not fit");
    outs.items.borrow_mut().clear();
    // Two of what is to be made at once: both, side by side.
    start(&mut t, &m);
    put(&ins, "Hide", 1);
    start(&mut t, &m);
    assert_eq!(m.crafts.borrow().len(), 2);
    assert_eq!(m.free_outputs(), 0);
    assert!(m.is_mixed());
}

/// What a corpse or a mannequin carried as an item has with it.
#[test]
fn what_is_saved_inside_an_item_comes_back() {
    use pz_inventory::shared::SharedContainer;
    let _rack = rack();
    let inside = SharedContainer::new(7, "mannequin").into_ref();
    let herb = crate::bind_items::try_create_item("Base.Herb", 1.0).unwrap().unwrap();
    inside.borrow_mut().items.push(herb);
    let mut w = pz_inventory::io::Writer::new();
    let back = SharedContainer::new(8, "mannequin").into_ref();
    crate::bind_items::with_factory_env(|env, _| {
        assert_eq!(env.registry_id("Base.Herb"), 1);
        pz_inventory::shared_save::save_container_ref(&inside, &mut w, env).unwrap();
        let mut r = pz_inventory::io::Reader::new(&w.buf);
        pz_inventory::shared_load::load_container_ref(&back, &mut r, pz_world::save::WORLD_VERSION, env).unwrap();
    });
    let names: Vec<String> = back.borrow().items.iter().map(|i| i.borrow().get_full_type()).collect();
    assert_eq!(names, ["Base.Herb"]);
}
