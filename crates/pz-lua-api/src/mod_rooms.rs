//! What a mod's function says about the rooms of a building, remembered.
//!
//! Several mods ask, for each square of the piece of map that comes in,
//! whether its building has a room called one of some names, and go over all
//! of its rooms each time: with the big buildings of a city that is a tenth
//! of a second for each piece. The rooms of a building do not change, so a
//! function that only looks at them says the same every time.
use pz_kahlua::compiler::{compile, OP_SETGLOBAL, OP_SETTABLE};
use pz_kahlua::value::Value;
use pz_kahlua::vm::Prototype;
use std::rc::Rc;

/// All that such a function may name: what reads the rooms and what compares
/// texts.
const LOOKS: [&str; 16] = [
    "getRooms", "size", "get", "getName", "string", "lower", "upper", "find", "match", "pcall", "ipairs", "tostring", "isEmpty", "table",
    "contains", "type",
];

/// The names go with their answers: another set of names is another question.
const ONCE: &str = "return function(building, names)
    local known = type(names) == 'table' and names.known_buildings or {}
    if type(names) == 'table' then names.known_buildings = known end
    local id = building and building.getIDString and building:getIDString()
    local answer = id and known[id]
    if answer == nil then
        answer = (function() end)(building, names)
        if id then known[id] = answer end
    end
    return answer
end";

fn only_looks(p: &Prototype) -> bool {
    p.code.iter().all(|op| !matches!(op & 63, OP_SETGLOBAL | OP_SETTABLE))
        && p.constants.iter().all(|c| match c {
            Value::Str(name) => LOOKS.contains(&&**name),
            _ => true,
        })
        && p.prototypes.iter().all(|inner| only_looks(inner))
}

fn asks_for_the_rooms(p: &Prototype) -> bool {
    p.constants.iter().any(|c| matches!(c, Value::Str(name) if &**name == "getRooms"))
        || p.prototypes.iter().any(|inner| asks_for_the_rooms(inner))
}

/// Makes the functions of `file` that only look at the rooms of a building
/// remember what they said of each one.
pub(crate) fn remember(file: &mut Prototype) {
    let (name, short, full) = (file.name.clone(), file.file.clone(), file.filename.clone());
    for p in &mut file.prototypes {
        if p.num_params != 2 || p.is_vararg || p.num_upvalues != 0 || !asks_for_the_rooms(p) || !only_looks(p) {
            continue;
        }
        let Ok(once) = compile(ONCE, name.as_deref(), short.as_deref(), full.as_deref()) else { continue };
        let Some(mut once) = once.prototypes.into_iter().next().and_then(Rc::into_inner) else { continue };
        if let Some(asks) = once.prototypes.first_mut() {
            *asks = p.clone();
            *p = Rc::new(once);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pz_kahlua::table::TableRef;
    use pz_kahlua::vm::{LuaClosure, Thread};

    const MOD: &str = "
        local NAMES, OTHERS = { 'barn', 'farm' }, { 'bank' }
        local function has(def, keys)
            if not def then return false end
            local rooms
            local ok = pcall(function() rooms = def:getRooms() end)
            if not ok or not rooms then return false end
            for i = 0, rooms:size() - 1 do
                local name = string.lower(rooms:get(i):getName())
                for j = 1, #keys do
                    if string.find(name, keys[j], 1, true) then return true end
                end
            end
            return false
        end
        local function counts(def, keys)
            asked = asked + 1
            return def:getRooms():size() > #keys
        end
        local function building(id, ...)
            local names, b = { ... }, {}
            function b.getIDString() return id end
            function b.getRooms()
                looked = looked + 1
                return {
                    size = function() return #names end,
                    get = function(_, i) return { getName = function() return names[i + 1] end } end,
                }
            end
            return b
        end
        looked, asked, said = 0, 0, ''
        local a, b = building('a', 'Hall', 'Barn'), building('b', 'Bank')
        for i = 1, 3 do
            for n = 1, 2 do
                local d = n == 1 and a or b
                said = said .. tostring(has(d, NAMES)) .. ' ' .. tostring(has(d, OTHERS)) .. ' '
                counts(d, NAMES)
            end
            said = said .. tostring(has(nil, NAMES)) .. ' '
        end
        known = #NAMES";

    fn run(remembers: bool) -> (String, f64, f64, f64) {
        let env = TableRef::new();
        let mut thread = Thread::new(env.clone());
        pz_kahlua::stdlib::install(&mut thread, None).unwrap();
        let mut file = compile(MOD, Some("a.lua"), Some("a.lua"), Some("/x/mods/a/a.lua")).unwrap();
        if remembers {
            remember(&mut file);
        }
        thread.pcall(&Value::Closure(LuaClosure::new(Rc::new(file), env.clone())), &[]).unwrap();
        let number = |name: &str| match env.get_str(name) {
            Value::Num(n) => n,
            other => panic!("{name}: {other:?}"),
        };
        let said = match env.get_str("said") {
            Value::Str(s) => s.to_string(),
            other => panic!("{other:?}"),
        };
        (said, number("looked"), number("asked"), number("known"))
    }

    #[test]
    fn it_says_the_same_and_looks_once_at_each_building() {
        let (said, looked, asked, names) = run(false);
        let (now_said, now_looked, now_asked, now_names) = run(true);
        assert_eq!(said, now_said);
        // Two buildings and two sets of names; the one that also counts goes
        // on doing it every time.
        assert_eq!((looked, now_looked), (18.0, 10.0));
        assert_eq!((asked, now_asked), (6.0, 6.0));
        assert_eq!((names, now_names), (2.0, 2.0));
    }
}
