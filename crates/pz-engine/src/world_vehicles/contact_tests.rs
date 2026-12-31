//! A car in the middle of the synthetic horde.

use super::tests::add_test_sedan;
use super::*;
use crate::horde_tests::{Horde, CENTRE};
use pz_vehicles::jmath::Vector3f;
use pz_world::{IsoObject, ObjectKind, ObjectSlot};

/// The horde of `count`, with a car a little west of the middle and the
/// player in it when `seated`.
fn street(count: usize, seated: bool) -> (Horde, VehicleRef) {
    let mut h = Horde::new(count);
    add_test_sedan(&pz_lua_api::bind_registry::shared_script_manager());
    pz_lua_api::register_all(&mut h.lua);
    let sb = Rc::new(RefCell::new(pz_sandbox::SandboxOptions::default()));
    h.world.vehicles_runtime = Some(WorldVehicles::init(
        &h.dir,
        &h.lua,
        &sb,
        None,
        h.world.sprites.clone(),
        Rc::new(RefCell::new(None)),
        (0, 0, 40, 40),
        (4, 4, 13),
    ));
    // The options here have no `PlayerDamageFromCrash`.
    env::set_sandbox(env::SandboxVehicle { player_damage_from_crash: true, ..env::sandbox() });
    let v = BaseVehicle::new();
    v.set_script_name("Base.TestSedan");
    v.set_position(CENTRE - 8.0, CENTRE, 0.0);
    let at = ((CENTRE - 8.0) as i32, CENTRE as i32);
    {
        let mut st = v.st_mut();
        st.square = Some((at.0, at.1, 0));
        st.current = Some((at.0, at.1, 0));
        st.chunk = Some((at.0 / 8, at.1 / 8));
        let mut t = pz_vehicles::jmath::Transform::default();
        t.set_identity();
        // It looks east.
        t.set_rotation(&pz_vehicles::jmath::Quaternionf::rotation_xyz(0.0, std::f32::consts::FRAC_PI_2, 0.0));
        st.jni_transform = t;
    }
    pz_vehicles::lua::with_thread(&mut h.lua.thread, || manager::add_to_world(&v));
    if seated {
        let player = pz_lua_api::bind_players::player(0).unwrap();
        assert!(pz_lua_api::bind_vehicles::seats::enter(&v, 0, &player));
    }
    v.engine_do_running();
    assert!(v.id() >= 0 && v.has_controller(), "a car in the world");
    assert!(v.is_engine_running());
    assert!(manager::cell_contains(&v));
    (h, v)
}

fn drive(v: &VehicleRef, east_kmh: f32) {
    v.st_mut().jni_linear_velocity = Vector3f::new(east_kmh / 3.6, 0.0, 0.0);
    v.set_speed_kmh(east_kmh);
}

fn stand(h: &mut Horde, i: usize, x: f32, y: f32) -> i32 {
    let z = &mut h.world.zombies[i];
    (z.vars.x, z.vars.y, z.vars.next_x, z.vars.next_y) = (x, y, x, y);
    z.path.current_square = Some((x as i32, y as i32, 0));
    z.id
}

#[test]
fn a_fast_car_kills_who_stands_in_front_and_nobody_else() {
    let (mut h, v) = street(3, true);
    let front = stand(&mut h, 0, v.x() + 2.1, v.y() + 0.1);
    let beside = stand(&mut h, 1, v.x(), v.y() + 3.5);
    stand(&mut h, 2, CENTRE + 30.0, CENTRE);
    drive(&v, 80.0);
    let sim = FrameSim::capture();
    h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
    let hit = h.world.zombies.iter().find(|z| z.id == front);
    assert!(hit.is_none_or(|z| z.is_dead()), "80 km/h leaves nobody alive");
    let safe = h.world.zombies.iter().find(|z| z.id == beside).expect("it was not in the way");
    assert_eq!(safe.health, 2.0);
    assert!(v.blood_intensity("Front") > 0.0);
    assert!(!v.st().impulses_from_hit_objects.is_empty(), "the car brakes on it");
    let player = pz_lua_api::bind_players::player(0).unwrap();
    assert_eq!(player.borrow().zombie_kills, 1);
    // These zombies were never dressed: nothing to leave behind.
    assert!(h.world.errors.iter().all(|e| e.contains("IsoZombie.wornItems")), "{:?}", h.world.errors);
}

#[test]
fn a_slow_car_pushes_and_then_waits_before_it_hits_again() {
    let (mut h, v) = street(1, true);
    let id = stand(&mut h, 0, v.x() + 2.1, v.y() + 0.1);
    drive(&v, 9.0);
    let sim = FrameSim::capture();
    h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
    let health = h.world.zombies.iter().find(|z| z.id == id).unwrap().health;
    assert!(health < 2.0 && health > 1.0, "{health}");
    h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
    let z = h.world.zombies.iter().find(|z| z.id == id).unwrap();
    assert_eq!(z.health, health, "the same blow counts once");
    assert!(z.vars.stagger_back);
}

#[test]
fn a_parked_car_hurts_nobody() {
    let (mut h, v) = street(1, false);
    let id = stand(&mut h, 0, v.x() + 2.1, v.y());
    let sim = FrameSim::capture();
    for _ in 0..5 {
        h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
    }
    assert_eq!(h.world.zombies.iter().find(|z| z.id == id).unwrap().health, 2.0);
}

#[test]
fn nobody_walks_through_a_parked_car() {
    let (mut h, v) = street(1, false);
    let player = pz_lua_api::bind_players::player(0).unwrap();
    // As when its chunk loads.
    let known = pz_lua_api::bind_world::with_world(|w| {
        pz_vehicles::cell_link::add_to_chunk(w.cell.as_mut().unwrap(), &v, ((CENTRE as i32 - 8) / 8, CENTRE as i32 / 8))
    });
    assert!(known, "the car is in its chunk");
    // It looks east: they walk north against one side of it, and past it.
    stand(&mut h, 0, v.x() - 0.6, v.y() + 4.0);
    {
        let mut p = player.borrow_mut();
        p.vars.no_clip = false;
        p.path.collidable = true;
        (p.vars.x, p.vars.y, p.vars.next_x, p.vars.next_y) = (v.x() + 0.4, v.y() + 4.0, v.x() + 0.4, v.y() + 4.0);
        p.path.current_square = Some((p.vars.x as i32, p.vars.y as i32, 0));
    }
    h.world.zombies[0].path.collidable = true;
    let sim = FrameSim::capture();
    let side = {
        let p = v.poly_plus_radius();
        p.y1.max(p.y2).max(p.y3).max(p.y4)
    };
    assert!(side > v.y() + 0.5 && side < v.y() + 2.5, "{side} of {}", v.y());
    for _ in 0..80 {
        player.borrow_mut().vars.next_y -= 0.08;
        h.world.zombies[0].vars.next_y -= 0.08;
        h.world.postupdate_characters(&mut h.lua, &sim).unwrap();
        h.world.update_pathfinding();
    }
    let (p, z) = (player.borrow().vars.y, h.world.zombies[0].vars.y);
    for (who, y) in [("the player", p), ("the zombie", z)] {
        assert!(y < side + 0.5, "{who} got to the car: {y} of {side}");
        assert!(y > side - 0.1, "and {who} not into it: {y} of {side}");
    }
    let known = h.world.pathfind.as_ref().unwrap().service().world().vehicle_count();
    assert_eq!(known, 1, "the paths go round it");
    assert!(h.world.errors.is_empty(), "{:?}", h.world.errors);
}

#[test]
fn a_bush_slows_the_car_and_breaks_when_the_car_is_fast() {
    let (mut h, v) = street(1, true);
    let sprites = h.world.sprites.clone().unwrap();
    let bush = {
        let mut m = sprites.borrow_mut();
        let i = m.add_sprite("bush", 900);
        m.sprites[i].name = Some("bush".into());
        let (tables, alias) = (m.tables.clone(), m.alias.clone());
        let names = [("CarSlowFactor", "8"), ("HitByCar", ""), ("MinimumCarSpeedDmg", "20")];
        for (k, val) in names {
            m.sprites[i].properties.set(&tables, &alias, k, val, true);
        }
        i
    };
    let at = ((v.x() + 1.5) as i32, v.y() as i32);
    let id = with_world(|w| {
        let sq = w.cell.as_ref().unwrap().get_grid_square(at.0, at.1, 0).unwrap();
        let mut sq = sq.borrow_mut();
        let id = sq.new_object_id();
        sq.objects.push(ObjectSlot::new(IsoObject::new(id, ObjectKind::Object, Some(bush))));
        id
    });
    let there = || with_world(|w| w.cell.as_ref().unwrap().get_grid_square(at.0, at.1, 0).unwrap().borrow().object_index(id).is_some());
    let sim = FrameSim::capture();
    drive(&v, 10.0);
    h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
    assert_eq!(v.st().breaking_slow_factor, 31.0);
    assert!(there(), "too slow to break it");
    // One it is in already is not hit again, however fast it goes.
    drive(&v, 60.0);
    h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
    assert!(there(), "it is in it");
    // A blow at 60 takes off a third of it: the second one ends it.
    for stands in [true, false] {
        drive(&v, 0.0);
        h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
        assert_eq!(v.st().breaking_slow_factor, 0.0, "still, nothing holds it");
        drive(&v, 60.0);
        h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
        assert_eq!(there(), stands);
    }
    h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
    assert_eq!(v.st().breaking_slow_factor, 0.0, "and slows nobody any more");
}

#[test]
fn a_crash_hurts_who_sits_in_the_car() {
    let (mut h, v) = street(1, true);
    let player = pz_lua_api::bind_players::player(0).unwrap();
    let health = |p: &pz_lua_api::bind_character_sim::LuaGameCharacterRef| -> f32 {
        p.borrow().body_damage.parts.iter().map(|b| b.health).sum()
    };
    let before = health(&player);
    v.crash(90.0, true);
    let sim = FrameSim::capture();
    h.world.vehicle_contacts(&mut h.lua, &sim).unwrap();
    assert!(health(&player) < before);
    assert!(h.world.errors.is_empty(), "{:?}", h.world.errors);
}

#[test]
fn the_player_goes_where_the_car_goes() {
    let (mut h, v) = street(1, true);
    let player = pz_lua_api::bind_players::player(0).unwrap();
    assert_eq!(local_player_seat(0).map(|(v, s)| (v.id(), s)), Some((v.id(), 0)));
    let sim = FrameSim::capture();
    for _ in 0..3 {
        h.world.update_characters(&mut h.lua, &sim).unwrap();
        h.world.update_vehicles(&mut h.lua, &sim).unwrap();
    }
    let p = player.borrow();
    assert!((p.vars.x - v.x()).abs() < 1.5 && (p.vars.y - v.y()).abs() < 1.5);
    assert!(p.environment.in_vehicle);
    assert!(h.world.errors.is_empty(), "{:?}", h.world.errors);
}

const DRY: sounds::Around = sounds::Around { rain: 0.0, indoors: &|_| false, ground: &|_| 7 };

#[test]
fn the_engine_and_the_horn_sound_while_they_are_on() {
    let (_h, v) = street(1, true);
    let mut sounds = sounds::VehicleSounds::default();
    v.st_mut().sound_horn_on = true;
    let ears = [(v.x(), v.y())];
    let heard = sounds.update(&[v.clone()], &ears, vec![], &DRY, 0.1);
    assert_eq!(heard.len(), 1, "the zombies hear the horn");
    assert_eq!(sounds.playing_on(v.id()), ["VehicleEngineDefault", "VehicleHornTest"]);
    assert!(sounds.update(&[v.clone()], &ears, vec![], &DRY, 0.1).is_empty(), "once a second");
    // The horn is heard from farther than the engine.
    sounds.update(&[v.clone()], &[(v.x() + 300.0, v.y())], vec![], &DRY, 0.1);
    assert_eq!(sounds.playing_on(v.id()), ["VehicleHornTest"]);
    assert!(sounds.update(&[v.clone()], &[(v.x() + 600.0, v.y())], vec![], &DRY, 0.1).is_empty());
    assert!(sounds.playing_on(v.id()).is_empty(), "far away nothing plays");
}

/// The start of an engine is in its own sound, in most: a second one over
/// it never ended.
#[test]
fn an_engine_that_starts_is_not_heard_twice() {
    let (_h, v) = street(1, true);
    assert_eq!(sounds::engine(&v, "engineSound start").unwrap().plays.as_deref(), Some("VehicleStarted"));
    super::tests::add_test_car(&pz_lua_api::bind_registry::shared_script_manager(), "TestCoupe", "engine = Car, engineStart = Car, engineTurnOff = Car,");
    v.set_script("Base.TestCoupe");
    for what in ["engineSound start", "engineSound turnOff"] {
        assert_eq!(sounds::engine(&v, what).unwrap().plays, None, "{what}");
    }
    assert_eq!(sounds::engine(&v, "engineSound fail noPower").unwrap().plays.as_deref(), Some("VehicleIgnitionFailDefault"));
    assert_eq!(sounds::engine(&v, "engineSound broken").unwrap().plays.as_deref(), Some("VehicleEngineFailureDamage"));
    assert_eq!(sounds::engine(&v, "worldSound 8"), None);
    // While it starts, its sound plays already.
    v.engine_do_starting_success();
    let mut sounds = sounds::VehicleSounds::default();
    sounds.update(&[v.clone()], &[(v.x(), v.y())], vec![], &DRY, 0.1);
    assert_eq!(sounds.playing_on(v.id()), ["Car"]);
}

#[test]
fn an_engine_sounds_as_good_as_it_is() {
    let (_h, v) = street(1, true);
    let of = |v: &VehicleRef| sounds::values(v, &[0.0, 0.0, 0.0, 0.0, 9.0, 0.0, 0.0, 0.0, 0.0, 0.0], &DRY);
    if let Some(engine) = v.engine_part() {
        engine.set_condition(85);
        assert_eq!(of(&v)[1], 85.0);
    } else {
        assert_eq!(of(&v)[1], 0.0, "without an engine it is the worst");
    }
    v.st_mut().wheel_info.iter_mut().for_each(|w| w.skid_info = 1.0);
    assert_eq!((of(&v)[4], of(&v)[6]), (7.0, 0.0));
    v.st_mut().wheel_info[0].skid_info = 0.754;
    v.st_mut().wheel_info[1].steering = -0.337;
    assert_eq!((of(&v)[6], of(&v)[8]), (0.25, 0.33));
}

/// Opening the inventory asks for the car nearby while the map is being
/// read, and the car asks the map about its squares: that closed the game
/// on entering a world.
#[test]
fn lua_finds_the_car_next_to_the_player() {
    let (mut h, v) = street(1, false);
    let player = pz_lua_api::bind_players::player(0).unwrap();
    h.lua.thread.globals().set_str("who", pz_lua_api::bind_character_sim::character_value(&player));
    h.lua.thread.globals().set_str("car", pz_vehicles::lua::vehicle_value(&v));
    v.st_mut().target_alpha = [1.0; 4];
    // The street hands over a car that its piece of the map does not list.
    pz_lua_api::bind_world::with_world(|w| {
        pz_vehicles::cell_link::add_to_chunk(w.cell.as_mut().unwrap(), &v, ((CENTRE as i32 - 8) / 8, CENTRE as i32 / 8))
    });
    let chunk = pz_kahlua::stdlib::load_string(
        "near = who:getNearVehicle(); useable = who:getUseableVehicle(); square = car:getSquare(); same = near == car",
        Some("near"), h.lua.thread.globals().clone()).unwrap();
    let mut found = 0;
    // Never straight along a side of the car: the original finds nothing
    // on a line parallel to one.
    for (dx, dy, fx, fy) in [(0.0, -2.5, 0.1, 0.99), (0.0, 2.5, 0.1, -0.99), (-3.5, 0.0, 0.99, 0.1), (3.5, 0.0, -0.99, 0.1), (0.0, -2.5, 0.1, -0.99)] {
        {
            let mut p = player.borrow_mut();
            (p.vars.x, p.vars.y) = (v.x() + dx, v.y() + dy);
            (p.vars.forward_x, p.vars.forward_y) = (fx, fy);
        }
        h.lua.thread.pcall(&chunk, &[]).unwrap_or_else(|(e, _)| panic!("{}", pz_kahlua::exec::java_value_of(&e)));
        found += u32::from(h.lua.thread.globals().get_str("same").truthy());
        assert!(!h.lua.thread.globals().get_str("square").is_nil());
    }
    assert!(found >= 1, "the player looked at the car from four sides");
}

/// Whoever breaks the window of a car does it while the map is lent to the
/// blow, and a car without that glass weighs its wheels on the ground again:
/// it looked at the map then, failed, and the glass was never heard.
#[test]
fn a_window_that_breaks_is_heard() {
    #[derive(Default)]
    struct Heard(RefCell<Vec<String>>);
    impl VehicleEvents for Heard {
        fn vehicle_event(&self, _: &BaseVehicle, what: &str) {
            self.0.borrow_mut().push(what.to_string());
        }
    }
    let (_h, v) = street(1, false);
    let part = v.part_by_id("HeadlightLeft").unwrap();
    part.st_mut().window = Some(pz_vehicles::part::VehicleWindow { openable: true, open: false, open_delta: 0.0 });
    part.set_condition(60);
    let heard = Rc::new(Heard::default());
    env::set_events(heard.clone());
    pz_lua_api::bind_world::with_world(|_| {
        part.set_inventory_item(None, 0);
        part.hit_window();
    });
    assert_eq!(part.condition(), 0);
    assert_eq!(*heard.0.borrow(), ["VehicleWindowSmash", "worldSound 10"]);
    assert_eq!(sounds::once("VehicleWindowSmash"), Some("VehicleWindowSmash"));
    // The wheels are looked at again with the map back.
    assert!(v.st().bullet_stats_later);
    v.update_bullet_stats();
    assert!(!v.st().bullet_stats_later);
}
