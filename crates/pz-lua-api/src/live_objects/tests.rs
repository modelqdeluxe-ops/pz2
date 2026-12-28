use super::*;
use crate::bind_character_sim::CharacterObject;
use pz_inventory::template::{ItemClass, ItemTemplate};
use pz_kahlua::stdlib::{self, load_string};
use pz_kahlua::TableRef;
use pz_world::objects::{IsoGenerator, IsoLightSwitch, IsoObject};
use pz_world::{IsoCell, IsoChunk, IsoGridSquare, IsoSpriteManager};

/// A map of one chunk with a floor, and the bindings.
fn world() -> Thread {
    pz_world::object_slot::install_object_observer(Some(crate::component_gc::observe_object));
    let mut t = Thread::new(TableRef::new());
    stdlib::install(&mut t, None).unwrap();
    crate::bind_java_util::register(&mut t);
    crate::bind_globals::register(&mut t);
    crate::bind_misc_classes::register(&mut t, None);
    let events = crate::events::EventManager::register(t.globals(), "Events", crate::events::EVENT_NAMES);
    crate::bind_world::register_with_events(&mut t, events.clone());
    crate::bind_world_object::register_classes(&mut t);
    crate::bind_fire::register(&mut t, Some(events));
    crate::bind_fire::install_fire_manager(None);
    crate::bind_items::register(&mut t);
    super::register(&mut t);
    reset();
    crate::bind_world::power::install_sandbox(Some(crate::bind_world::power::tests::options()));
    let tables = pz_world::sprite::test_tables();
    let floor = tables.flag.solidfloor;
    let sprites = Rc::new(RefCell::new(IsoSpriteManager::new(tables)));
    crate::bind_sprites::install_sprite_manager(Some(sprites));
    let mut cell = IsoCell::default();
    let mut chunk = IsoChunk::new(1, 2);
    for x in 0..8 {
        for y in 0..8 {
            let mut square = IsoGridSquare::new(8 + x, 16 + y, 0);
            square.objects.push(IsoObject::new(0, ObjectKind::Object, None).into());
            square.properties.set_flag(floor);
            chunk.set_square(x, y, 0, Some(square.into()));
        }
    }
    cell.chunks.insert((1, 2), chunk);
    crate::bind_world::set_cell(Some(cell));
    crate::bind_map_objects::install_tile_placement(Some(Rc::new(|_, (x, y, z), tile| {
        if let crate::bind_map_objects::PlacedTile::Existing { object, .. } = tile {
            let square = crate::bind_world::look_at_world(|w| w.cell.as_ref()?.get_grid_square(x, y, z));
            square.unwrap().borrow_mut().objects.push(pz_world::ObjectSlot::retain(&object));
        }
        Ok(Value::Nil)
    })));
    crate::bind_world::set_meta_grid(Some(pz_world::IsoMetaGrid::blank(0, 0, 0, 0)));
    t
}

fn leave() {
    reset();
    crate::bind_world::set_cell(None);
    crate::bind_world::power::install_sandbox(None);
    crate::bind_map_objects::install_tile_placement(None);
    crate::bind_world::set_meta_grid(None);
    pz_world::object_slot::install_object_observer(None);
    crate::bind_sprites::install_sprite_manager(None);
}

fn run(t: &mut Thread, code: &str) -> Vec<Value> {
    let f = load_string(code, Some("live_objects_test"), t.globals().clone()).unwrap();
    t.pcall(&f, &[]).unwrap_or_else(|(e, trace)| panic!("{e:?}\n{trace}"))
}

fn put(kind: ObjectKind, (x, y, z): (i32, i32, i32)) -> IsoObjectRef {
    crate::bind_world::look_at_world(|w| {
        let square = w.cell.as_ref()?.get_grid_square(x, y, z)?;
        let mut body = IsoObject::new(7, kind, None);
        body.replace_square(Some(&square), &mut pz_entity::RetiredComponents::new());
        let slot = pz_world::ObjectSlot::new(body);
        let handle = slot.ref_handle();
        square.borrow_mut().objects.push(slot);
        Some(handle)
    })
    .unwrap()
}

#[test]
fn an_oven_warms_up_slowly_and_cools_down() {
    let mut heat = 0.0;
    for _ in 0..60 {
        heat = stove::warmed(heat, true, 200.0, 0.8, false);
    }
    assert!(heat > 12.0 && heat < 18.0, "{heat} after a second");
    for _ in 0..60 * 120 {
        heat = stove::warmed(heat, true, 200.0, 0.8, false);
    }
    assert_eq!(heat, 200.0);
    let hot = heat;
    heat = stove::warmed(heat, false, 200.0, 0.8, false);
    assert!(heat < hot && heat > 199.0);
    // A microwave does not wait.
    assert_eq!(stove::warmed(0.0, true, 100.0, 0.8, true), 100.0);
    assert_eq!(stove::warmed(100.0, false, 100.0, 0.8, true), 0.0);
}

#[test]
fn consumption_is_told_without_trailing_zeros() {
    assert_eq!(generator::per_hour(0.02), "0.02 L/h");
    assert_eq!(generator::per_hour(0.0), "0 L/h");
    assert_eq!(generator::per_hour(0.12345), "0.1235 L/h");
}

#[test]
fn hours_that_went_back_start_again() {
    assert_eq!(check_hours(-1.0, 5.0), 5.0);
    assert_eq!(check_hours(9.0, 5.0), 5.0);
    assert_eq!(check_hours(3.0, 5.0), 3.0);
}

#[test]
fn a_generator_powers_what_is_near_it_until_it_is_off() {
    let mut t = world();
    let object = put(
        ObjectKind::Generator(IsoGenerator { fuel: 5.0, condition: 100, connected: true, ..Default::default() }),
        (9, 17, 0),
    );
    t.globals().set_str("gen", object_value(&object).unwrap());
    let out = run(&mut t, r#"
        local far, near = getCell():getGridSquare(15, 23, 0), getCell():getGridSquare(10, 18, 0)
        local before = near:haveElectricity()
        gen:setActivated(true)
        local on = near:haveElectricity() and far:haveElectricity()
        gen:setActivated(false)
        return before, on, near:haveElectricity()
    "#);
    let told: Vec<bool> = out.iter().map(Value::truthy).collect();
    assert_eq!(told, [false, true, false]);
    leave();
}

#[test]
fn a_lamp_lights_with_a_bulb_and_a_battery_only() {
    let mut t = world();
    let lamp = IsoLightSwitch {
        can_be_modified: true,
        use_battery: true,
        has_battery: true,
        power: 1.0,
        bulb_item: Some("Base.LightBulb".into()),
        ..Default::default()
    };
    let object = put(ObjectKind::LightSwitch(lamp), (9, 17, 0));
    t.globals().set_str("lamp", object_value(&object).unwrap());
    let out = run(&mut t, "return lamp:canSwitchLight(), lamp:toggle(), lamp:toggle()");
    let told: Vec<bool> = out.iter().map(Value::truthy).collect();
    assert_eq!(told, [true, true, false]);
    if let ObjectKind::LightSwitch(l) = &mut object.borrow_mut().kind {
        l.power = 0.0;
    }
    let out = run(&mut t, "return lamp:canSwitchLight(), lamp:toggle()");
    assert!(!out[0].truthy() && !out[1].truthy());
    leave();
}

fn bomb(t: &Thread, name: &str) -> pz_inventory::shared::ItemRef {
    let mut item = pz_inventory::InventoryItem::create(Rc::new(ItemTemplate::new(ItemClass::Weapon, "Base", name)), 0);
    if let pz_inventory::item::ItemKind::Weapon(w) = &mut item.kind {
        w.max_range = 10.0;
    }
    let item = Rc::new(RefCell::new(item));
    t.globals().set_str("weapon", crate::bind_items::item_value(&item));
    item
}

#[test]
fn a_bomb_waits_for_its_seconds_and_is_gone() {
    let mut t = world();
    bomb(&t, "PipeBombTriggered");
    let out = run(&mut t, r#"
        local square = getCell():getGridSquare(11, 19, 0)
        bomb = IsoTrap.new(nil, weapon, getCell(), square)
        bomb:setTimerBeforeExplosion(2)
        square:AddTileObject(bomb)
        return bomb:getItem():getType(), square:getObjects():size()
    "#);
    assert_eq!(out[0].as_str().as_deref(), Some("PipeBombTriggered"));
    assert_eq!(out[1].as_num(), Some(2.0));
    let object = crate::bind_world_object::object_from_value(&t.globals().get_str("bomb")).unwrap().object.clone();
    let left = |o: &IsoObjectRef| trap::trap(o, |tr| tr.timer_before_explosion).unwrap();
    let mut frames = 0;
    while left(&object) > 0 && frames < 1000 {
        assert!(update(&mut t, &object).unwrap());
        frames += 1;
    }
    let second = 48.0 / multiplier();
    assert!((frames as f32 - 2.0 * second).abs() < 3.0, "{frames} frames, {second} a second");
    leave();
}

#[test]
fn a_thrown_bottle_comes_down_where_it_was_aimed() {
    let mut t = world();
    let item = bomb(&t, "Molotov");
    let sm = crate::bind_registry::shared_script_manager();
    let mut by = crate::bind_character_sim::LuaGameCharacter::new(&sm, pz_characters::character::CharacterKind::Player);
    (by.vars.x, by.vars.y, by.vars.z) = (9.5, 17.5, 0.0);
    let by = Rc::new(RefCell::new(by));
    assert!(CharacterObject::try_new(&by).is_ok());
    thrown::launch(&item, &by, Some((13.5, 17.5)));
    let mut last = in_the_air()[0].1;
    let mut frames = 0;
    while let Some((_, at)) = in_the_air().first().cloned() {
        last = at;
        thrown::update(&mut t).unwrap();
        frames += 1;
        assert!(frames < 2000);
    }
    assert!((last[0] - 13.0).abs() < 1.2 && (last[1] - 17.0).abs() < 1.2, "{last:?}");
    leave();
}
