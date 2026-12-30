//! What Lua orders an animal that lives in the copy of who hosts: it is
//! told there, and there it is done.

use std::cell::RefCell;

use super::ask::with_live;
use super::globals::BEHAVIOR_CLASS;
use super::*;
use crate::expose::ClassBuilder;

/// Something an order is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    Nil,
    Bool(bool),
    Number(f64),
    Text(String),
    Square(i32, i32, i32),
    /// A player: 0 the one of this copy, or where they are among the others.
    Person(u8),
    /// By `getAnimalID()`.
    Animal(i32),
    /// The first of its class on a square.
    Object(i32, i32, i32, String),
}

/// `animal:what(args)`, or that of its behaviour.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub animal: i32,
    pub behavior: bool,
    pub what: String,
    pub args: Vec<Told>,
}

impl Asked {
    /// With the players named by `place`, which gives the place in one copy
    /// of who has another here and the other way round.
    pub fn with_people(mut self, place: impl Fn(u8) -> u8) -> Self {
        for a in &mut self.args {
            if let Told::Person(p) = a {
                *p = place(*p);
            }
        }
        self
    }
}

/// What an animal decides or does by itself.
const ANIMAL: [&str; 8] = [
    "pathToLocation", "pathToCharacter", "pathToTrough", "fleeTo", "forceWanderNow", "stopAllMovementNow", "killed",
    "alertOtherAnimals",
];
const BEHAVIOR: [&str; 7] = [
    "callToHutch", "forceFleeFromChr", "goAttack", "wanderIdle", "checkBehavior", "forceEatFromMom", "resetBehaviorAction",
];

thread_local! {
    static ASKED: RefCell<Vec<Asked>> = const { RefCell::new(Vec::new()) };
}

pub fn orders_for_the_host() -> Vec<Asked> {
    ASKED.with(|a| std::mem::take(&mut *a.borrow_mut()))
}

fn told(v: &Value) -> Told {
    match v {
        Value::Bool(b) => return Told::Bool(*b),
        Value::Num(n) => return Told::Number(*n),
        Value::Str(s) => return Told::Text(s.to_string()),
        Value::Object(_) => {}
        _ => return Told::Nil,
    }
    if let Some((x, y, z)) = crate::bind_world::square_coords(v) {
        return Told::Square(x, y, z);
    }
    if let Value::Object(o) = v {
        if let Some(chr) = o.as_any().downcast_ref::<CharacterObject>() {
            let animal = chr.0.try_borrow().ok().and_then(|c| Some(c.animal_fields()?.animal.animal_id));
            let is = |p: Option<LuaGameCharacterRef>| p.is_some_and(|p| Rc::ptr_eq(&p, &chr.0));
            let person = || (0..crate::bind_players::SEATS).find(|i| is(if *i == 0 { crate::bind_players::player(0) } else { crate::bind_players::other(*i) }));
            return animal.map(Told::Animal).or_else(|| person().map(|i| Told::Person(i as u8))).unwrap_or(Told::Nil);
        }
    }
    let Some(object) = crate::bind_world_object::object_from_value(v) else { return Told::Nil };
    let class = object.object.try_borrow().map(|o| o.kind.native_class_name().to_string());
    match (class, live_animals::view::position(&object.object)) {
        (Ok(class), Some((x, y, z))) => Told::Object(x, y, z, class),
        _ => Told::Nil,
    }
}

fn value(t: &Told) -> Value {
    match t {
        Told::Nil => Value::Nil,
        Told::Bool(b) => Value::Bool(*b),
        Told::Number(n) => Value::Num(*n),
        Told::Text(s) => Value::str(s),
        Told::Square(x, y, z) => crate::bind_world::square_value(*x, *y, *z),
        Told::Person(0) => crate::bind_players::player(0).map_or(Value::Nil, |p| character_value(&p)),
        Told::Person(i) => crate::bind_players::other(usize::from(*i)).map_or(Value::Nil, |p| character_value(&p)),
        Told::Animal(id) => with_live(|live| live.by_animal_id(*id)).map_or(Value::Nil, |a| character_value(&a)),
        Told::Object(x, y, z, class) => crate::bind_world::look_at_world(|w| {
            let square = w.cell.as_ref()?.get_grid_square(*x, *y, *z)?;
            let square = square.try_borrow().ok()?;
            let is = |o: &pz_world::IsoObjectRef| o.try_borrow().is_ok_and(|o| o.kind.native_class_name() == class);
            let object = square.objects.iter().map(|o| o.ref_handle()).find(is)?;
            crate::bind_world::square_queries::square_object_value(&object, (*x, *y, *z)).ok()
        })
        .unwrap_or(Value::Nil),
    }
}

/// Does here what was asked in the copy of a guest.
pub fn ask_there(thread: &mut Thread, asked: &Asked) -> LuaResult<()> {
    let names: &[&str] = if asked.behavior { &BEHAVIOR } else { &ANIMAL };
    let Some(name) = names.iter().find(|n| **n == asked.what) else { return Ok(()) };
    let Some(animal) = with_live(|live| live.by_animal_id(asked.animal)) else { return Ok(()) };
    let mut on = character_value(&animal);
    if asked.behavior {
        on = method(thread, &on, "getBehavior", &[])?;
    }
    let args: Vec<Value> = asked.args.iter().take(8).map(value).collect();
    method(thread, &on, name, &args).map(|_| ())
}

/// The methods of [`ANIMAL`] and [`BEHAVIOR`] go to who hosts when the
/// animal lives there.
pub(super) fn register(thread: &mut Thread, animal: &ClassBuilder) {
    let behavior = expose_class(thread, BEHAVIOR_CLASS, None);
    let all = ANIMAL.iter().map(|n| (animal, *n, false)).chain(BEHAVIOR.iter().map(|n| (&behavior, *n, true)));
    for (class, name, is_behavior) in all {
        let here = class.methods.get_own(&Value::str(name));
        class.method(name, move |c| {
            let args: Vec<Value> = (0..c.nargs()).map(|i| c.arg(i)).collect();
            if crate::shared_world::is_guest() {
                let of = if is_behavior { globals::behavior_of(c)? } else { animal_of(c)? };
                let there = of.try_borrow().ok().filter(|a| a.is_puppet()).and_then(|a| Some(a.animal_fields()?.animal.animal_id));
                if let Some(animal) = there {
                    let args = args.iter().skip(1).map(told).collect();
                    ASKED.with(|a| a.borrow_mut().push(Asked { animal, behavior: is_behavior, what: name.to_string(), args }));
                    return Ok(c.push(false));
                }
            }
            let results = c.thread.call(&here, &args)?;
            Ok(results.into_iter().map(|v| c.push(v)).sum())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_order_is_a_method_that_exists() {
        let mut lua = crate::expose_clash_tests::all_bindings();
        let t = &mut lua.thread;
        let animal = expose_class(t, ISO_ANIMAL_CLASS, None);
        let behavior = expose_class(t, BEHAVIOR_CLASS, None);
        for (class, names) in [(&animal, &ANIMAL[..]), (&behavior, &BEHAVIOR[..])] {
            for name in names {
                assert!(!class.methods.get_own(&Value::str(name)).is_nil(), "{name}");
            }
        }
    }
}
