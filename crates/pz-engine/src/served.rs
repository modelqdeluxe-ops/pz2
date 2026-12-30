//! A world that nobody plays in this computer, kept for those who come to it
//! from others: `--serve-world FOLDER`. See `docs/SERVIDOR.md`.
//!
//! It is the same world with the same host ([`crate::net::host`]); there is
//! no window, no card, no sound and no player here. Who watches over it
//! (`pz-keeper`) writes orders to it, one in each line, and reads what
//! it says in the lines that begin with `@`.

pub use pz_keeper::plan;

pub(crate) mod describe;

use std::cell::RefCell;
use std::io::BufRead;
use std::sync::mpsc::{channel, Receiver};

use pz_lua_api::LuaManager;

use crate::net::house::House;

/// What it can be told while it runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Save,
    /// Saves, and leaves its databases as they are then where they can be
    /// copied while the world goes on.
    Copy,
    Stop,
    /// To all who play.
    Say(String),
    Kick { name: String, why: String },
    /// Out, and never again.
    Ban { name: String, why: String },
    /// An option of the sandbox, from now on.
    Rule { name: String, value: String },
    /// The plan or the lists have changed: they are read again.
    Again,
}

impl Order {
    /// `order<TAB>what`.
    pub fn parse(line: &str) -> Option<Self> {
        let (order, what) = line.trim_end_matches(['\r', '\n']).split_once('\t').unwrap_or((line.trim(), ""));
        let two = || what.split_once('\t').map_or((what, ""), |two| two);
        Some(match order {
            "guarda" => Self::Save,
            "copia" => Self::Copy,
            "apaga" => Self::Stop,
            "di" if !what.is_empty() => Self::Say(what.into()),
            "echa" if !what.is_empty() => Self::Kick { name: two().0.into(), why: two().1.into() },
            "veta" if !what.is_empty() => Self::Ban { name: two().0.into(), why: two().1.into() },
            "regla" if !what.is_empty() => Self::Rule { name: two().0.into(), value: two().1.into() },
            "relee" => Self::Again,
            _ => return None,
        })
    }
}

/// The orders that come by the entry. Whoever watches is gone when it ends,
/// and then it stops too, with everything saved.
pub fn orders() -> Receiver<Order> {
    let (tell, orders) = channel();
    let listens = move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            match Order::parse(&line) {
                Some(order) => {
                    if tell.send(order).is_err() {
                        return;
                    }
                }
                None => eprintln!("No es una orden: {line}"),
            }
        }
        let _ = tell.send(Order::Stop);
    };
    if let Err(e) = std::thread::Builder::new().name("ordenes".into()).stack_size(64 << 10).spawn(listens) {
        eprintln!("No se pueden escuchar las ordenes: {e}");
    }
    orders
}

/// A line for who watches: `@what<TAB>word<TAB>word…`.
pub fn say(what: &str, words: &[&str]) {
    use std::io::Write;
    let mut line = format!("@{what}");
    for word in words {
        line.push('\t');
        line.extend(word.chars().map(|c| if c.is_control() { ' ' } else { c }));
    }
    line.push('\n');
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(line.as_bytes()).and_then(|()| out.flush());
}

thread_local! {
    static RULES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    /// Those that are given from inside the game.
    static OWN: RefCell<Vec<Order>> = const { RefCell::new(Vec::new()) };
    static HOUSE: RefCell<Option<House>> = const { RefCell::new(None) };
}

pub(crate) fn orders_itself(order: Order) {
    OWN.with(|o| o.borrow_mut().push(order));
}

pub(crate) fn own_orders() -> Vec<Order> {
    OWN.with(|o| std::mem::take(&mut *o.borrow_mut()))
}

/// Who may come and who rules, for when the world opens.
pub(crate) fn set_house(house: House) {
    HOUSE.with(|h| *h.borrow_mut() = Some(house));
}

pub(crate) fn house() -> Option<House> {
    HOUSE.with(|h| h.borrow().clone())
}

/// The rules the world is to go by, over those it was saved with.
pub fn set_rules(rules: Vec<(String, String)>) {
    RULES.with(|r| *r.borrow_mut() = rules);
}

/// Puts the rules in the options of a world that has just been read.
pub(crate) fn rule(sandbox: &mut pz_sandbox::SandboxOptions) {
    RULES.with(|r| {
        for (name, value) in r.borrow().iter() {
            if !follow(sandbox, name, value) {
                eprintln!("No hay ninguna regla que se llame {name}");
            }
        }
    });
}

fn follow(sandbox: &mut pz_sandbox::SandboxOptions, name: &str, value: &str) -> bool {
    let Some(option) = sandbox.option_by_name_mut(name) else { return false };
    option.config.parse(value);
    true
}

/// A rule that changes while the world runs; gives what it is now.
pub(crate) fn rule_changes(lua: &mut LuaManager, name: &str, value: &str) -> Option<String> {
    let sandbox = crate::iso_world::sandbox(lua)?;
    let mut sandbox = sandbox.borrow_mut();
    if !follow(&mut sandbox, name, value) {
        return None;
    }
    if let pz_kahlua::Value::Table(vars) = lua.thread.globals().get_str("SandboxVars") {
        sandbox.to_lua(&vars);
    }
    sandbox.option_by_name(name).map(|o| o.config.get_value_as_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_are_understood() {
        assert_eq!(Order::parse("guarda\r\n"), Some(Order::Save));
        assert_eq!(Order::parse("di\tHola a todos"), Some(Order::Say("Hola a todos".into())));
        assert_eq!(Order::parse("echa\tAna\tpor insultar"), Some(Order::Kick { name: "Ana".into(), why: "por insultar".into() }));
        assert_eq!(Order::parse("echa\tAna"), Some(Order::Kick { name: "Ana".into(), why: String::new() }));
        assert_eq!(Order::parse("echa"), None);
        assert_eq!(Order::parse("otra cosa"), None);
    }
}
