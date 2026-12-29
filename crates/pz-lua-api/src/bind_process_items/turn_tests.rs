use super::*;
use crate::bind_item_container::{add_item_type, container_of_value};
use crate::bind_item_picker::tests::{run, setup_with};
use pz_inventory::item::FoodData;
use pz_inventory::shared::ContainerRef;
use pz_inventory::ItemKind;
use pz_kahlua::Thread;

const MORE: &str = "
    item Stew { ItemType = base:food, HungerChange = -20, DaysFresh = 2, DaysTotallyRotten = 4, IsCookable = true,
        MinutesToCook = 10, MinutesToBurn = 30, }
    item Dough { ItemType = base:food, HungerChange = -10, IsCookable = true, MinutesToCook = 5, MinutesToBurn = 30,
        ReplaceOnCooked = Base.Bread, }
    item Bread { ItemType = base:food, HungerChange = -10, }
    item Candle { ItemType = base:drainable, UseDelta = 0.25, UseWhileUnequipped = true, TicksPerEquipUse = 100, }
    item Torch { ItemType = base:drainable, UseDelta = 0.1, DisappearOnUse = false, }
    item WetCloth { ItemType = base:normal, Wet = true, WetCooldown = 100, ItemWhenDry = Base.Rock, }";

struct World(Rc<RefCell<pz_core::game_time::GameTime>>);

impl World {
    fn new() -> (Self, Thread) {
        let t = setup_with(MORE);
        crate::bind_core::install_core(Default::default());
        let time = Rc::new(RefCell::new(pz_core::game_time::GameTime::default()));
        time.borrow_mut().time_of_day = 10.0;
        crate::bind_climate::install_game_time(time.clone());
        crate::bind_players::reset();
        crate::bind_world::set_cell(Some(pz_world::IsoCell::default()));
        MINUTE.with(|m| m.set(-1));
        (Self(time), t)
    }

    /// `n` minutes of the game, looked at once in each.
    fn minutes(&self, t: &mut Thread, n: i32) {
        for _ in 0..n {
            self.0.borrow_mut().time_of_day += 1.0 / 60.0 + 1e-5;
            pass(t, 0.8);
        }
    }
}

fn pass(t: &mut Thread, by: f32) {
    let errors = process_items(t, by);
    assert!(errors.is_empty(), "{errors:?}");
    crate::bind_world::look_at_world(|w| drop(w.cell.as_ref().unwrap().process_items.drain_remove()));
}

fn cupboard(t: &mut Thread, heat: f32) -> ContainerRef {
    let c = container_of_value(&run(t, "return ItemContainer.new('shelves', nil, nil)").unwrap()[0]).unwrap();
    c.borrow_mut().custom_temperature = heat;
    c
}

fn listed(item: &ItemRef) -> bool {
    crate::bind_world::look_at_world(|w| {
        w.cell.as_ref().unwrap().process_items.items.borrow().iter().flatten().any(|i| Rc::ptr_eq(i, item))
    })
}

fn food<R>(item: &ItemRef, f: impl FnOnce(&mut FoodData) -> R) -> R {
    match &mut item.borrow_mut().kind {
        ItemKind::Food(x) => f(x),
        _ => panic!("not food"),
    }
}

fn kinds(c: &ContainerRef) -> Vec<String> {
    c.borrow().items.iter().map(|i| i.borrow().type_.clone()).collect()
}

#[test]
fn stew_warms_cooks_and_burns() {
    let (w, mut t) = World::new();
    let stove = cupboard(&mut t, 2.0);
    let stew = add_item_type(&mut t, &stove, "Base.Stew").unwrap().unwrap();
    assert_eq!(food(&stew, |f| f.heat), 2.0, "it takes the heat of where it is made");
    food(&stew, |f| f.heat = 1.0);
    pass(&mut t, 0.8);
    assert!(listed(&stew), "what is put in a cupboard starts to change by itself");
    // Two thousandths for each thirtieth of a second.
    pass(&mut t, 160.0);
    let warm = food(&stew, |f| f.heat);
    assert!((warm - 1.2).abs() < 0.01, "{warm}");
    pass(&mut t, 1600.0);
    assert_eq!(food(&stew, |f| f.heat), 2.0, "never hotter than the fire");

    // 1.33 of cooking a minute.
    w.minutes(&mut t, 7);
    assert!(!food(&stew, |f| f.cooked));
    w.minutes(&mut t, 2);
    assert!(food(&stew, |f| f.cooked && !f.burnt));
    w.minutes(&mut t, 16);
    assert!(food(&stew, |f| f.burnt && !f.cooked));
    assert!(listed(&stew));
}

#[test]
fn away_from_the_fire_it_hardly_cooks() {
    let (w, mut t) = World::new();
    let table = cupboard(&mut t, 0.0);
    let stew = add_item_type(&mut t, &table, "Base.Stew").unwrap().unwrap();
    food(&stew, |f| f.heat = 2.5);
    w.minutes(&mut t, 10);
    let time = food(&stew, |f| f.cooking_time);
    assert!(time > 0.7 && time < 0.9, "a twentieth of it: {time}");
}

#[test]
fn dough_turns_into_bread() {
    let (w, mut t) = World::new();
    let oven = cupboard(&mut t, 2.0);
    let dough = add_item_type(&mut t, &oven, "Base.Dough").unwrap().unwrap();
    w.minutes(&mut t, 3);
    assert_eq!(kinds(&oven), ["Dough"]);
    w.minutes(&mut t, 2);
    assert_eq!(kinds(&oven), ["Bread"]);
    assert!(!listed(&dough));
}

#[test]
fn cold_food_that_does_not_cook_leaves_the_list() {
    let (_w, mut t) = World::new();
    let shelf = cupboard(&mut t, 0.0);
    let bread = add_item_type(&mut t, &shelf, "Base.Bread").unwrap().unwrap();
    let rock = add_item_type(&mut t, &shelf, "Base.Rock").unwrap().unwrap();
    for _ in 0..30 {
        pass(&mut t, 0.8);
    }
    assert!(!listed(&bread) && !listed(&rock));
}

#[test]
fn what_is_nowhere_cools_a_little_and_leaves_the_list() {
    let (_w, mut t) = World::new();
    let kind = pz_inventory::ItemTemplate::new(pz_inventory::ItemClass::Normal, "Base", "Rock");
    let mut rock = pz_inventory::InventoryItem::create(Rc::new(kind), 1);
    rock.item_heat = 1.0015;
    let rock = pz_inventory::shared::new_item(rock);
    crate::bind_world::look_at_world(|w| w.cell.as_ref().unwrap().process_items.add(Some(rock.clone()), false));
    pass(&mut t, 1.0);
    let heat = rock.borrow().item_heat;
    assert!((heat - 1.0005).abs() < 1e-5 && !listed(&rock), "{heat}");
}

#[test]
fn a_candle_burns_wherever_it_is() {
    let (_w, mut t) = World::new();
    let shelf = cupboard(&mut t, 0.0);
    let candle = add_item_type(&mut t, &shelf, "Base.Candle").unwrap().unwrap();
    assert_eq!(candle.borrow().uses, 4);
    let mut turn = turn::Turn::new(60.0, false);
    turn.burn(&mut t, &candle, Some(&shelf)).unwrap();
    assert_eq!(candle.borrow().uses, 4);
    turn.burn(&mut t, &candle, Some(&shelf)).unwrap();
    assert_eq!(candle.borrow().uses, 3);
    let mut turn = turn::Turn::new(300.0, false);
    turn.burn(&mut t, &candle, Some(&shelf)).unwrap();
    assert_eq!(kinds(&shelf), Vec::<String>::new(), "nothing is left of it");
}

#[test]
fn a_torch_put_away_goes_out() {
    let (_w, mut t) = World::new();
    let shelf = cupboard(&mut t, 0.0);
    let torch = add_item_type(&mut t, &shelf, "Base.Torch").unwrap().unwrap();
    {
        let mut i = torch.borrow_mut();
        i.can_be_activated = true;
        i.activated = true;
    }
    pass(&mut t, 0.8);
    assert!(!torch.borrow().activated);
    assert_eq!(torch.borrow().uses, 10);
}

#[test]
fn a_wet_cloth_dries_into_another() {
    let (_w, mut t) = World::new();
    let shelf = cupboard(&mut t, 0.0);
    let cloth = add_item_type(&mut t, &shelf, "Base.WetCloth").unwrap().unwrap();
    pass(&mut t, 60.0);
    assert!(listed(&cloth));
    assert_eq!(kinds(&shelf), ["WetCloth"]);
    pass(&mut t, 60.0);
    assert_eq!(kinds(&shelf), ["Rock"]);
    assert!(!listed(&cloth));
}

#[test]
fn the_lamp_of_a_gun_runs_down() {
    let part = |uses| {
        let kind = pz_inventory::ItemTemplate::new(pz_inventory::ItemClass::WeaponPart, "Base", "GunLight");
        let mut i = pz_inventory::InventoryItem::create(Rc::new(kind), 2);
        i.torch_cone = true;
        i.activated = true;
        i.uses = uses;
        i
    };
    let kind = pz_inventory::ItemTemplate::new(pz_inventory::ItemClass::Weapon, "Base", "Gun");
    let mut gun = pz_inventory::InventoryItem::create(Rc::new(kind), 1);
    gun.activated = true;
    let ItemKind::Weapon(w) = &mut gun.kind else { panic!() };
    w.attachments.push(part(1));
    let gun = pz_inventory::shared::new_item(gun);
    let uses = |gun: &ItemRef| match &gun.borrow().kind {
        ItemKind::Weapon(w) => w.attachments[0].uses,
        _ => panic!(),
    };
    let mut turn = turn::Turn::new(0.8, false);
    for (minute, left, on) in [(3, 1, true), (9, 1, true), (10, 0, true), (11, 0, false)] {
        turn.minute = minute;
        turn.weapon_lamp(&gun);
        assert_eq!((uses(&gun), gun.borrow().activated), (left, on), "minute {minute}");
    }
}

#[test]
fn a_long_list_shared_out_takes_the_same_time() {
    let (_w, mut t) = World::new();
    let shelf = cupboard(&mut t, 0.0);
    let cloths: Vec<ItemRef> = (0..LONG as i32 + 16).map(|_| add_item_type(&mut t, &shelf, "Base.WetCloth").unwrap().unwrap()).collect();
    let left = |c: &ItemRef| c.borrow().wet_cooldown;
    let before: Vec<f32> = cloths.iter().map(left).collect();
    for _ in 0..SHARE * 2 {
        pass(&mut t, 0.8);
    }
    for (cloth, before) in cloths.iter().zip(before) {
        let gone = before - left(cloth);
        // Sixteen passes: two turns of its share, the first perhaps short.
        assert!(gone > 0.8 * SHARE as f32 && gone <= 0.8 * 2.0 * SHARE as f32 + 1.0e-3, "{gone}");
    }
}
