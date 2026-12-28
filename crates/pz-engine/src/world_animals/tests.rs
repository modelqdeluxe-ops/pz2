use std::rc::Rc;

use pz_characters::character::state::action::ActionGroup;
use pz_characters::pz_animals::{Animal, AnimalDefinitionTables, NewAnimal};
use pz_lua_api::bind_character_sim::LuaGameCharacterRef;
use pz_lua_api::live_animals::settle;
use pz_scripts::objects::models::ModelScript;
use pz_scripts::{ScriptLoadMode, ScriptObject, ScriptRef};
use pz_world::save::visual::{CorpseVisual, DeadBodyRef};
use pz_world::square_mutation::DoorTables;

use super::chunk_of;
use crate::horde_tests::{anim_set_of, mesh, skinning, Horde, Phases, CENTRE};
use crate::iso_world::IsoWorld;

const DEFINITIONS: &str = r#"
AnimalGenomeDefinitions = { genes = { fertility = { minValue = 0.9, maxValue = 0.95, forcedValues = true } },
                            geneticDisorder = { none = true } }
AnimalTracksDefinitions = { animallist = {} }
MigrationGroupDefinitions = {}
AnimalDefinitions = { animals = {
  goat = { group = "goat", animset = "goat", bodyModel = "TestGoat", female = true,
    minSize = 0.5, maxSize = 1, minWeight = 20, maxWeight = 40, collisionSize = 0.3, animalSize = 0.3,
    turnDelta = 0.65, baseDmg = 0.5, hungerMultiplier = 0.01, thirstMultiplier = 0.01, idleTypeNbr = 1,
    minAge = 200, maxAgeGeriatric = 1000, wanderMul = 40, carcassItem = "Base.CorpseGoat",
    stages = { goat = { ageToGrow = 200 } },
    breeds = { brown = { texture = "Goat_Brown", rottenTexture = "Goat_Rotten", invIconFemaleDead = "Item_GoatDead" } },
    genes = { "fertility" } } } }
"#;

const STATES: [&str; 6] = ["idle", "walk", "pathfind", "alerted", "onground", "hitreaction"];

fn goats_move() -> ActionGroup {
    let to = |state: &str, conditions: &str| {
        format!("<transition><transitionTo>{state}</transitionTo><conditions>{conditions}</conditions></transition>")
    };
    let path = to("pathfind", "<isTrue>bpathfind</isTrue>");
    let walk = to("walk", "<isTrue>bmoving</isTrue><isFalse>bpathfind</isFalse>");
    let idle = to("idle", "<isFalse>bmoving</isFalse><isFalse>bpathfind</isFalse>");
    ActionGroup::from_xml(
        "goat",
        Some("<actiongroup><initial>idle</initial></actiongroup>"),
        &[
            ("idle", &[("p.xml", &path), ("w.xml", &walk)]),
            ("walk", &[("p.xml", &path), ("i.xml", &idle)]),
            ("pathfind", &[("w.xml", &walk), ("i.xml", &idle)]),
        ],
    )
}

/// A flat world with the player in the middle, and goats that can live in
/// it.
pub(super) fn farm() -> Horde {
    let mut h = Horde::new(0);
    h.world.init_designation_registry().unwrap();
    let f = pz_kahlua::stdlib::load_string(DEFINITIONS, Some("animals"), h.lua.thread.globals().clone()).unwrap();
    h.lua.thread.pcall(&f, &[]).unwrap();
    let defs = AnimalDefinitionTables::load(h.lua.thread.globals()).unwrap();
    assert!(defs.def("goat").is_some_and(|d| d.breed_by_name("brown").is_some()));
    h.world.animal_defs = Some(Rc::new(defs));
    let sm = pz_lua_api::bind_registry::shared_script_manager();
    sm.parse_script(ScriptLoadMode::Init, "module Base {} ").unwrap();
    let mut script = ModelScript::new();
    script.base.set_module(&sm.get_module("Base").unwrap());
    script.init_load_pp(&sm, "TestGoat");
    script.name = Some("TestGoat".into());
    script.mesh_name = Some("Skinned/TestGoat".into());
    script.is_static = false;
    sm.add_runtime_script(ScriptRef::new(script)).unwrap();
    let models = h.world.models.as_mut().unwrap();
    let states = STATES.map(|s| (s, if matches!(s, "walk" | "pathfind") { "Walk" } else { "Idle" }));
    models.test_assets().insert_test_animal("Skinned/TestGoat", anim_set_of("goat", &states), skinning(), mesh());
    h.world.models.as_mut().unwrap().ensure_animal_definitions(h.lua.thread.globals());
    h.world.action_groups.insert(goats_move());
    let tables = pz_world::save::SaveTables::from_text("bloodBodyParts=17\n0:IsoObject\n1:Animal\n").unwrap();
    h.world.save_tables = Some(tables);
    h.world.door_tables = Some(Rc::new(DoorTables { x_offset: Default::default(), y_offset: Default::default() }));
    h.world.init_animals(false);
    pz_lua_api::bind_sprites::install_sprite_manager(h.world.sprites.clone());
    h
}

fn new_goat(world: &IsoWorld, x: f32, y: f32) -> NewAnimal {
    let live = world.animals.as_ref().unwrap().live();
    let breed = live.defs.def("goat").unwrap().breeds[0].clone();
    settle::with_env(live, -5, None, |env| Animal::construct("goat", Some(&breed), (x, y, 0.0), env))
        .unwrap()
        .expect("a world")
        .unwrap()
}

pub(super) fn add_goat(h: &mut Horde, x: f32, y: f32) -> LuaGameCharacterRef {
    let new = new_goat(&h.world, x, y);
    let live = h.world.animals.as_ref().unwrap().live().clone();
    let id = h.world.new_object_id();
    let goat = settle::embody(&live, new, id).unwrap();
    live.enters(goat.clone());
    goat
}

pub(super) fn animal_id(a: &LuaGameCharacterRef) -> i32 {
    a.borrow().animal_fields().unwrap().animal.animal_id
}

pub(super) fn alive(h: &Horde) -> usize {
    h.world.animals.as_ref().unwrap().live().len()
}

fn bodies() -> Vec<DeadBodyRef> {
    pz_lua_api::bind_world::with_world(|w| {
        let cell = w.cell.as_ref().unwrap();
        let mut out = Vec::new();
        for y in 0..160 {
            for x in 0..160 {
                if let Some(sq) = cell.get_grid_square(x, y, 0) {
                    out.extend(sq.borrow().static_moving.iter().cloned());
                }
            }
        }
        out
    })
}

#[test]
fn a_goat_wanders_and_gets_hungry() {
    let mut h = farm();
    let goat = add_goat(&mut h, CENTRE + 5.5, CENTRE + 0.5);
    let start = (goat.borrow().vars.x, goat.borrow().vars.y);
    let mut p = Phases::default();
    let mut states = std::collections::BTreeSet::new();
    let mut furthest = 0.0f32;
    for _ in 0..1800 {
        h.frame(&mut p);
        let g = goat.borrow();
        states.insert(g.state.action_context.current_state_name());
        furthest = furthest.max((g.vars.x - start.0).hypot(g.vars.y - start.1));
    }
    println!("states {states:?} furthest {furthest} errors {:?}", h.world.errors.first());
    assert_eq!(alive(&h), 1);
    assert_eq!(h.world.errors.first(), None);
    assert!(furthest > 0.5, "it never moved ({furthest})");
}

#[test]
fn animals_come_and_go_with_their_chunk() {
    let mut h = farm();
    let goat = add_goat(&mut h, CENTRE + 5.5, CENTRE + 0.5);
    let id = animal_id(&goat);
    let chunk = chunk_of(CENTRE + 5.5, CENTRE + 0.5);
    drop(goat);
    h.world.animals_chunk_added(chunk.0, chunk.1);
    assert_eq!(alive(&h), 1);
    h.world.animals_chunk_removed(chunk.0, chunk.1);
    assert_eq!(alive(&h), 0);
    assert_eq!(h.world.animals.as_ref().unwrap().population().animals.len(), 1);
    h.world.animals_chunk_added(chunk.0, chunk.1);
    let live = h.world.animals.as_ref().unwrap().live().list();
    assert_eq!(live.len(), 1);
    assert_eq!(animal_id(&live[0]), id);
    assert_eq!((live[0].borrow().vars.x, live[0].borrow().vars.y), (CENTRE + 5.5, CENTRE + 0.5));
    assert_eq!(h.world.errors.first(), None);
}

#[test]
fn a_saved_animal_is_there_the_next_time() {
    let mut h = farm();
    let goat = add_goat(&mut h, CENTRE + 5.5, CENTRE + 0.5);
    {
        let mut g = goat.borrow_mut();
        let a = &mut g.animal_fields_mut().unwrap().animal;
        a.custom_name = Some("Gertrudis".into());
    }
    let id = animal_id(&goat);
    let chunk = chunk_of(CENTRE + 5.5, CENTRE + 0.5);
    h.world.save_animals(&crate::sim::FrameSim::capture());
    assert!(h.dir.join("apop/apop_0_0.bin").exists());
    // Another session.
    drop(goat);
    h.world.init_animals(false);
    assert_eq!(alive(&h), 0);
    h.world.animals_chunk_added(chunk.0, chunk.1);
    let live = h.world.animals.as_ref().unwrap().live().list();
    assert_eq!(live.len(), 1);
    let g = live[0].borrow();
    let a = &g.animal_fields().unwrap().animal;
    assert_eq!((a.animal_id, a.custom_name.as_deref()), (id, Some("Gertrudis")));
    assert!(g.animal_fields().unwrap().initialized);
    assert_eq!(h.world.errors.first(), None);
}

#[test]
fn a_dead_animal_leaves_its_carcass() {
    let mut h = farm();
    let goat = add_goat(&mut h, CENTRE + 5.5, CENTRE + 0.5);
    let id = goat.borrow().id;
    h.world.animals_become_corpses_for_tests(&mut h.lua, vec![id]);
    assert_eq!(alive(&h), 0);
    let bodies = bodies();
    assert_eq!(bodies.len(), 1);
    let b = bodies[0].borrow();
    let a = b.animal.as_ref().expect("an animal's body");
    assert_eq!((a.animal_type.as_str(), a.corpse_item.as_str()), ("goat", "Base.CorpseGoat"));
    assert_eq!(a.inv_icon, "Item_GoatDead");
    assert_eq!(b.rotten_texture, "Goat_Rotten");
    assert!(matches!(&b.visual, CorpseVisual::Animal { skin_texture_name, .. } if skin_texture_name == "Goat_Brown"));
    assert_eq!(h.world.errors.first(), None);
}

#[test]
fn an_attack_hurts_the_player_once() {
    use pz_characters::character::animal::hurt::AnimalAttack;
    let mut h = farm();
    let player = pz_lua_api::bind_players::player(0).unwrap();
    let id = player.borrow().id;
    let before = player.borrow().health;
    let live = h.world.animals.as_ref().unwrap().live().clone();
    let attack = AnimalAttack { damage: 1.0, from: (CENTRE + 1.0, CENTRE), attacker: 900, knocks_down: false, lacerates: false };
    live.attacks.borrow_mut().push((id, attack));
    add_goat(&mut h, CENTRE + 5.5, CENTRE + 0.5);
    let mut p = Phases::default();
    h.frame(&mut p);
    assert!(live.attacks.borrow().is_empty());
    assert_eq!(player.borrow().vars.attacked_by, Some(900));
    let p = player.borrow();
    println!("health {before} -> {}, parts {:?}", p.health, p.body_damage.parts.iter().map(|p| p.health).collect::<Vec<_>>());
    assert_eq!(p.body_damage.parts.iter().filter(|p| p.health < 100.0).count(), 1);
}

#[test]
fn a_fault_with_everybody_lent_leaves_everybody_where_they_were() {
    let mut h = farm();
    add_goat(&mut h, CENTRE + 3.5, CENTRE + 0.5);
    let live = h.world.live_animals().unwrap();
    let player = pz_lua_api::bind_players::player(0).unwrap();
    let (id, was) = (player.borrow().id, h.world.zombies.len());
    crate::guard::contain_in_this_test();
    let ran = crate::guard::part("prueba", || {
        let _prey = h.world.lend_prey();
        h.world.lend_players(&[player.clone()]);
        assert!(!player.borrow().is_player());
        panic!("a medias");
    });
    assert!(ran.is_none());
    h.world.call_back_lent();
    assert!(player.borrow().is_player() && player.borrow().id == id);
    assert_eq!(h.world.zombies.len(), was);
    assert_eq!(live.list().len(), 1);
    assert!(live.list()[0].borrow().is_animal());
}

/// An animal walks as far as its clip takes it, no more, and does not
/// change its mind in every frame.
#[test]
fn a_goat_goes_at_the_pace_of_its_walk() {
    let mut h = farm();
    let goat = add_goat(&mut h, CENTRE + 5.5, CENTRE + 0.5);
    let mut p = Phases::default();
    let (mut furthest, mut changes, mut state) = (0.0f32, 0, String::new());
    for _ in 0..900 {
        let before = (goat.borrow().vars.x, goat.borrow().vars.y);
        h.frame(&mut p);
        let g = goat.borrow();
        furthest = furthest.max((g.vars.x - before.0).hypot(g.vars.y - before.1));
        let now = g.state.action_context.current_state_name();
        changes += i32::from(now != state);
        state = now;
    }
    assert!(furthest > 0.005, "it never walked");
    // Its clip goes 1 a second, the world 1.6 times that.
    assert!(furthest < 1.6 / 60.0 * 1.3, "{furthest} in a frame");
    assert!(changes < 20, "{changes} changes of state in 15 seconds");
}

#[test]
fn an_egg_hatches_in_the_nest_and_the_hutch_gets_dirty() {
    use pz_world::objects::{HutchMaster, HutchRuntime, IsoHutch, NestBox, ObjectKind};
    let mut h = farm();
    let live = h.world.animals.as_ref().unwrap().live().clone();
    let egg = |hours| {
        let kind = pz_inventory::ItemTemplate::new(pz_inventory::ItemClass::Food, "Base", "Egg");
        let mut egg = pz_inventory::InventoryItem::create(Rc::new(kind), 7);
        let pz_inventory::ItemKind::Food(f) = &mut egg.kind else { panic!() };
        f.fertilized = true;
        f.egg = Some(pz_inventory::item::EggData {
            time_to_hatch: hours,
            fertilized_time: 0,
            animal_hatch: "goat".into(),
            animal_hatch_breed: "brown".into(),
            genome: Vec::new(),
            mother_id: 3,
        });
        pz_inventory::SavedItem::Item(Box::new(egg))
    };
    let master = HutchMaster {
        nest_boxes: vec![NestBox { eggs: vec![egg(1), egg(2)], animal: None }],
        ..Default::default()
    };
    let kind = ObjectKind::Hutch(Box::new(IsoHutch { linked_x: 0, linked_y: 0, linked_z: 0, master: Some(master) }));
    let mut body = pz_world::IsoObject::new(0, kind, None);
    let rules = pz_kahlua::TableRef::new();
    rules.set_str("maxAnimals", pz_kahlua::Value::Num(5.0));
    let definition = Some(pz_world::object_mod_data::LiveModData(rules));
    body.hutch_runtime = Some(Box::new(HutchRuntime { definition, ..Default::default() }));
    let square = pz_lua_api::bind_world::with_world(|w| w.cell.as_ref().unwrap().get_grid_square(80, 80, 0)).unwrap();
    body.replace_square(Some(&square), &mut pz_entity::RetiredComponents::new());
    let hutch = pz_world::ObjectSlot::new(body).ref_handle();
    let look = || match &hutch.borrow().kind {
        ObjectKind::Hutch(h) => {
            let m = h.master.as_ref().unwrap();
            (m.nest_boxes[0].eggs.len(), m.animals.len(), m.hutch_dirt)
        }
        _ => panic!(),
    };
    let hour = |h: &mut Horde| {
        live.hutch_hour.set(-1);
        settle::hutch_hour(&mut h.lua.thread, &live, std::slice::from_ref(&hutch), || 900);
    };
    hour(&mut h);
    assert_eq!(look(), (1, 1, 0.0), "the kid is inside, not outside");
    hour(&mut h);
    let (eggs, kids, dirt) = look();
    assert_eq!((eggs, kids), (0, 2));
    assert!(dirt > 1.0 && dirt < 1.3, "{dirt}");
}
