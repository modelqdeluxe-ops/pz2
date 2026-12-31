//! What Lua gets when it asks for a Java method this engine does not have
//! yet. The installed game says whether the method exists and what it
//! returns, so a menu that calls it goes on with a neutral answer (`false`,
//! 0, an empty text, an empty list, `nil`) in place of an error that would
//! take the whole menu down. The first call of each one is written to the
//! log, which is how the missing ones are found. The constants of the enums
//! are the installed game's too: a build that adds one has it here.
//!
//! Nothing of the game is kept here: the names are read from the user's
//! `projectzomboid.jar` when they are asked for.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use pz_classfile::class::{Constant, ACC_ENUM, ACC_FINAL, ACC_PUBLIC, ACC_STATIC, ACC_SYNTHETIC};
use pz_classfile::Jar;
use pz_kahlua::{LuaResult, NativeCall, NativeFunction, TableRef, Thread, Value};

use crate::expose::{enum_value, JavaEnum};

/// `LuaManager.GlobalObject`: its static methods are the global functions.
const GLOBALS: &str = "zombie.Lua.LuaManager$GlobalObject";
/// The one that gives Lua its classes.
const EXPOSER: &str = "zombie/Lua/LuaManager$Exposer";

thread_local! {
    /// The stand-ins Lua has called, as `Class.method`.
    static CALLED: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// `PZ_HEADLESS_MISSING=file` writes the list of them all to that file.
///
/// `PZ_HEADLESS_NO_STAND_INS=1`: Lua sees `nil` where a member is missing, so
/// a test script can ask an object for each of its members and list them.
fn hidden() -> bool {
    std::env::var_os("PZ_HEADLESS_NO_STAND_INS").is_some()
}

/// The missing methods called so far.
pub fn called() -> Vec<String> {
    CALLED.with(|c| c.borrow().iter().cloned().collect())
}

/// What a method answers when it is not there, by its Java return type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Nothing,
    False,
    Zero,
    Text,
    List,
    Table,
    Nil,
}

impl Answer {
    fn of(descriptor: &str) -> Answer {
        match descriptor.rsplit(')').next().unwrap_or("") {
            "V" => Answer::Nothing,
            "Z" | "Ljava/lang/Boolean;" => Answer::False,
            "B" | "S" | "I" | "J" | "F" | "D" => Answer::Zero,
            "Ljava/lang/String;" => Answer::Text,
            "Ljava/util/ArrayList;" | "Ljava/util/List;" | "Ljava/util/Collection;" => Answer::List,
            "Lse/krka/kahlua/vm/KahluaTable;" => Answer::Table,
            _ => Answer::Nil,
        }
    }

    fn push(self, c: &mut NativeCall<'_>) -> usize {
        match self {
            Answer::Nothing => 0,
            Answer::False => c.push(false),
            Answer::Zero => c.push(0),
            Answer::Text => c.push(""),
            Answer::List => c.push(crate::bind_java_util::list_value(Vec::new())),
            Answer::Table => c.push(TableRef::new()),
            Answer::Nil => c.push(Value::Nil),
        }
    }
}

fn stand_in(class: &str, method: &str, answer: Answer) -> Value {
    let name = format!("{}.{method}", crate::expose::simple_name(class));
    Value::Native(NativeFunction::new(method, move |c| {
        if CALLED.with(|s| s.borrow_mut().insert(name.clone())) {
            (c.thread.log)(&format!("Majestic Z: Lua ha llamado a {name}, que aun no esta hecho"));
        }
        Ok(answer.push(c))
    }))
}

/// The public members of one Java class, its parents' included.
#[derive(Default)]
struct Members {
    methods: HashMap<String, Value>,
    statics: HashMap<String, Value>,
    /// The static functions that are a parent's, and which parent.
    from: HashMap<String, String>,
}

struct Game {
    jar: Jar,
    classes: HashMap<String, Rc<Members>>,
}

impl Game {
    /// The classes `LuaManager.Exposer` names, which are those it exposes.
    fn exposed_by_the_game(&self) -> Vec<String> {
        let Ok(file) = pz_classfile::load_class(&self.jar, EXPOSER) else { return Vec::new() };
        file.pool
            .iter()
            .filter_map(|c| match c {
                Constant::Class(i) => file.utf8(*i).ok(),
                _ => None,
            })
            .filter(|name| name.starts_with("zombie/") && (!name.starts_with("zombie/Lua/") || self.is_enum(name)))
            .map(|name| name.replace('/', "."))
            .collect()
    }

    fn is_enum(&self, path: &str) -> bool {
        pz_classfile::load_class(&self.jar, path).is_ok_and(|f| f.access & ACC_ENUM != 0)
    }

    fn members(&mut self, class: &str) -> Rc<Members> {
        if let Some(m) = self.classes.get(class) {
            return m.clone();
        }
        let mut out = Members::default();
        let mut todo = vec![class.replace('.', "/")];
        let mut seen = 0;
        while let Some(name) = todo.pop() {
            seen += 1;
            if seen > 64 {
                break;
            }
            // Classes of Java itself are not in the game's jar.
            let Ok(file) = pz_classfile::load_class(&self.jar, &name) else { continue };
            for m in &file.methods {
                if m.access & ACC_PUBLIC == 0 || m.access & ACC_SYNTHETIC != 0 || m.name == "<clinit>" {
                    continue;
                }
                if m.name == "<init>" {
                    if seen == 1 {
                        out.statics.entry("new".into()).or_insert_with(|| stand_in(class, "new", Answer::Nil));
                    }
                    continue;
                }
                let group = if m.access & ACC_STATIC == 0 { &mut out.methods } else { &mut out.statics };
                if !group.contains_key(&m.name) {
                    if seen > 1 && m.access & ACC_STATIC != 0 {
                        out.from.insert(m.name.clone(), name.replace('/', "."));
                    }
                    group.insert(m.name.clone(), stand_in(class, &m.name, Answer::of(&m.descriptor)));
                }
            }
            // An enum's constants, those a newer build added included.
            if seen == 1 && file.access & ACC_ENUM != 0 {
                add_constants(class, &file.enum_constants(), &mut out.statics);
            }
            // Constants the compiler wrote into the class.
            let constant = ACC_PUBLIC | ACC_STATIC | ACC_FINAL;
            for f in file.fields.iter().filter(|f| f.access & constant == constant) {
                let value = match f.constant_value.and_then(|i| file.constant(i).ok()) {
                    Some(Constant::Integer(v)) if f.descriptor == "Z" => Value::Bool(*v != 0),
                    Some(Constant::Integer(v)) => Value::Num(f64::from(*v)),
                    Some(Constant::Long(v)) => Value::Num(*v as f64),
                    Some(Constant::Float(v)) => Value::Num(f64::from(*v)),
                    Some(Constant::Double(v)) => Value::Num(*v),
                    Some(Constant::String(i)) => file.utf8(*i).map_or(Value::Nil, Value::str),
                    _ => continue,
                };
                out.statics.entry(f.name.clone()).or_insert(value);
            }
            todo.extend(file.interfaces.iter().cloned());
            todo.extend(file.super_class.clone());
        }
        let out = Rc::new(out);
        self.classes.insert(class.to_string(), out.clone());
        out
    }
}

/// `class`'s constants, `values()` and `valueOf(name)`. The constants the
/// engine has are the engine's own.
fn add_constants(class: &str, names: &[&str], statics: &mut HashMap<String, Value>) {
    let leak = |s: &str| &*Box::leak(s.to_string().into_boxed_str());
    let class = leak(class);
    let constant = |(ordinal, name): (usize, &&str)| match enum_value(class, name) {
        Value::Nil => Value::Object(Rc::new(JavaEnum { class, name: leak(name), ordinal: ordinal as i32 })),
        ours => ours,
    };
    let all: Rc<Vec<(String, Value)>> =
        Rc::new(names.iter().enumerate().map(|c| (c.1.to_string(), constant(c))).collect());
    statics.extend(all.iter().cloned());
    let values = all.clone();
    statics.insert("values".into(), Value::Native(NativeFunction::new("values", move |c| {
        let list = TableRef::new();
        for (i, (_, v)) in values.iter().enumerate() {
            list.set_int(i as i64 + 1, v.clone());
        }
        Ok(c.push(list))
    })));
    statics.insert("valueOf".into(), Value::Native(NativeFunction::new("valueOf", move |c| {
        let name = c.arg(0);
        let found = all.iter().find(|(n, _)| matches!(&name, Value::Str(s) if **s == **n));
        Ok(c.push(found.map_or(Value::Nil, |(_, v)| v.clone())))
    })));
}

fn index_class(game: &RefCell<Game>, c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let (Value::Table(class), Value::Str(key)) = (c.arg(0), c.arg(1)) else { return Ok(c.push(Value::Nil)) };
    let Value::Str(name) = class.get_own(&Value::str("class")) else { return Ok(c.push(Value::Nil)) };
    let members = game.borrow_mut().members(&name);
    // Java's classes have their parents' static functions too.
    let ours = members.from.get(&*key).and_then(|parent| of_parent(c.thread.globals(), parent, &key));
    let found = ours.or_else(|| members.statics.get(&*key).cloned());
    Ok(c.push(found.unwrap_or(Value::Nil)))
}

/// The static function `key` this engine has in the class `parent`.
fn of_parent(env: &TableRef, parent: &str, key: &str) -> Option<Value> {
    let mut at = env.clone();
    for part in parent.split(['.', '$']) {
        at = at.get_own(&Value::str(part)).as_table()?.clone();
    }
    Some(at.get_own(&Value::str(key))).filter(|v| !v.is_nil())
}

/// The table Lua sees as the class, made as Kahlua does when it is not there.
fn class_table(env: &TableRef, class: &str) -> TableRef {
    let mut at = env.clone();
    for part in class.split(['.', '$']) {
        at = match at.get_own(&Value::str(part)) {
            Value::Table(next) => next,
            _ => {
                let next = TableRef::new();
                at.set_str(part, next.clone());
                next
            }
        };
    }
    if at.get_own(&Value::str("class")).is_nil() {
        at.set_str("class", Value::str(class));
        let simple = crate::expose::simple_name(class);
        if env.get_own(&Value::str(simple)).is_nil() {
            env.set_str(simple, at.clone());
        }
    }
    at
}

/// Whether an object of `class` has `name` here, its own or its parents'.
fn has_method(thread: &Thread, class: &str, name: &str) -> bool {
    let mut meta = thread.class_metatables.get_str(class);
    for _ in 0..32 {
        let Value::Table(m) = &meta else { return false };
        let Value::Table(methods) = m.get_str("__index") else { return false };
        if !methods.get_own(&Value::str(name)).is_nil() {
            return true;
        }
        meta = methods.metatable().map_or(Value::Nil, Value::Table);
    }
    false
}

/// Every member the installed game gives Lua and this engine does not, a
/// line each: the class, `global`, `static` or `method`, and the name.
fn missing(thread: &Thread, game: &mut Game) -> String {
    let mut lines = BTreeSet::new();
    let env = thread.globals();
    for (name, value) in &game.members(GLOBALS).statics {
        if value.is_function() && env.get_own(&Value::str(name)).is_nil() {
            lines.insert(format!("-\tglobal\t{name}\n"));
        }
    }
    for class in game.exposed_by_the_game() {
        let members = game.members(&class);
        for name in members.methods.keys().filter(|n| !has_method(thread, &class, n)) {
            lines.insert(format!("{class}\tmethod\t{name}\n"));
        }
        let mut at = Value::Table(env.clone());
        for part in class.split(['.', '$']) {
            at = at.as_table().map_or(Value::Nil, |t| t.get_own(&Value::str(part)));
        }
        let short = env.get_own(&Value::str(crate::expose::simple_name(&class)));
        let has = |t: &Value, name: &str| t.as_table().is_some_and(|t| !t.get_own(&Value::str(name)).is_nil());
        for name in members.statics.keys() {
            let parents = || members.from.get(name).and_then(|parent| of_parent(env, parent, name));
            if !has(&at, name) && !has(&short, name) && parents().is_none() {
                lines.insert(format!("{class}\tstatic\t{name}\n"));
            }
        }
    }
    lines.into_iter().collect()
}

/// The functions this engine has for the objects of a class.
fn methods_of(thread: &Thread, class: &str) -> Option<TableRef> {
    match thread.class_metatables.get_str(class) {
        Value::Table(meta) => meta.get_str("__index").as_table().cloned(),
        _ => None,
    }
}

/// An animal is a player to the game, which has its functions; here it is
/// only a character. Each one that is right for animals too is theirs, and
/// what needs somebody at the keyboard is answered neutrally.
fn animals_are_players(thread: &Thread, game: &mut Game) {
    use crate::bind_character_sim::{ISO_ANIMAL_CLASS, ISO_PLAYER_CLASS};
    let (Some(player), Some(animal)) = (methods_of(thread, ISO_PLAYER_CLASS), methods_of(thread, ISO_ANIMAL_CLASS)) else {
        return;
    };
    let theirs = game.members(ISO_ANIMAL_CLASS);
    for (name, method) in player.entries() {
        let (Some(name), Value::Native(method)) = (name.as_str().map(str::to_string), method) else { continue };
        let Some(Value::Native(neutral)) = theirs.methods.get(&name).cloned() else { continue };
        if has_method(thread, ISO_ANIMAL_CLASS, &name) {
            continue;
        }
        let one = NativeFunction::new(&name, move |c| (method.f)(c).or_else(|_| (neutral.f)(c)));
        animal.set_str(&name, Value::Native(one));
    }
}

/// A body is an object of the map to Lua, and is asked what one is asked: what
/// only those of the map can say here is answered neutrally for it, once and
/// for all, in place of an error that cuts the script short. What any of them
/// answers alike, a body does too: that its things may be taken, for one.
fn answers_for_who_moves(thread: &Thread, game: &mut Game) {
    use crate::bind_world_object::{LuaWorldObject, ISO_OBJECT};
    const MOVING: &str = crate::bind_dead_body::ISO_MOVING_OBJECT;
    let (Some(object), Some(moving)) = (methods_of(thread, ISO_OBJECT), methods_of(thread, MOVING)) else { return };
    let neutral = game.members(MOVING);
    for (name, method) in object.entries() {
        let (Some(name), Value::Native(method)) = (name.as_str().map(str::to_string), method) else { continue };
        let Some(Value::Native(neutral)) = neutral.methods.get(&name).cloned() else { continue };
        if !moving.get_own(&Value::str(&name)).is_nil() {
            continue;
        }
        let both = NativeFunction::new(&name, move |c| {
            let of_the_map = matches!(&c.arg(0), Value::Object(o) if o.as_any().is::<LuaWorldObject>());
            let said = (method.f)(c);
            if of_the_map || said.is_ok() { said } else { (neutral.f)(c) }
        });
        moving.set_str(&name, Value::Native(both));
    }
}

/// Fills what is missing of the classes and the globals exposed so far.
pub fn install(thread: &mut Thread, jar: Jar) {
    // The screens go on without what this engine does not have; the engine
    // turns the first off while the game is being played.
    thread.forgive.on = true;
    thread.forgive.name_missing = true;
    if hidden() {
        return;
    }
    let game = Rc::new(RefCell::new(Game { jar, classes: HashMap::new() }));
    if let Some(path) = std::env::var_os("PZ_HEADLESS_MISSING") {
        let list = missing(thread, &mut game.borrow_mut());
        if let Err(e) = std::fs::write(&path, list) {
            eprintln!("{}: {e}", path.to_string_lossy());
        }
    }

    answers_for_who_moves(thread, &mut game.borrow_mut());
    animals_are_players(thread, &mut game.borrow_mut());

    let globals = game.borrow_mut().members(GLOBALS);
    let env = thread.globals().clone();
    for (name, value) in &globals.statics {
        if value.is_function() && env.get_own(&Value::str(name)).is_nil() {
            env.set_str(name, value.clone());
        }
    }

    let known = crate::expose::exposed_classes();
    let mut classes = known.clone();
    classes.extend(game.borrow().exposed_by_the_game().into_iter().filter(|c| !known.contains(c)));

    let meta = TableRef::new();
    let of = game.clone();
    meta.set_str("__index", Value::Native(NativeFunction::new("__index", move |c| index_class(&of, c))));
    for class in classes {
        let at = class_table(&env, &class);
        if at.metatable().is_none() {
            at.set_metatable(Some(meta.clone()));
        }
    }

    thread.on_missing_member = Some(Box::new(move |class, key| {
        game.borrow_mut().members(class).methods.get(key).cloned()
    }));
}

#[cfg(test)]
mod tests;
