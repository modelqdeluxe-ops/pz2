//! Who may come to a server and who rules in it: the lists of its folder.

use std::path::{Path, PathBuf};

use super::messages::why;
use crate::served::plan::{self, is_in, names, Plan};
use crate::served::Order;

/// Everybody who has come: their name and what tells that it is them.
const KNOWN: &str = "conocidos.txt";

#[derive(Clone)]
pub struct House {
    folder: PathBuf,
    name: String,
    room: usize,
    only_allowed: bool,
    allowed: Vec<String>,
    banned: Vec<String>,
    admins: Vec<String>,
    /// What everybody reads when they come in.
    greeting: String,
    known: Vec<(String, String)>,
}

/// What is kept of a key: with it nobody can come as them.
fn mark(key: &str) -> String {
    // FNV-1a, twice from another start: not to hide it from who has the
    // folder, only not to have it lying around.
    let one = |start: u64| key.bytes().fold(start, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{:016x}{:016x}", one(0xcbf2_9ce4_8422_2325), one(0x9e37_79b9_7f4a_7c15))
}

impl House {
    pub fn new(folder: &Path, plan: &Plan) -> Self {
        let known = names(&folder.join(KNOWN)).iter().filter_map(|l| l.split_once('\t')).map(|(n, m)| (n.to_string(), m.to_string())).collect();
        let mut house = Self { folder: folder.to_path_buf(), name: String::new(), room: 0, only_allowed: false, allowed: Vec::new(), banned: Vec::new(), admins: Vec::new(), greeting: String::new(), known };
        house.read_again(plan);
        house
    }

    pub fn read_again(&mut self, plan: &Plan) {
        self.name = plan.name.trim().to_string();
        self.room = plan.players.min(super::ROOM as u32) as usize;
        self.only_allowed = plan.only_allowed;
        self.allowed = names(&self.folder.join(plan::ALLOWED));
        self.banned = names(&self.folder.join(plan::BANNED));
        self.admins = names(&self.folder.join(plan::ADMINS));
        self.greeting = plan.welcome.trim().to_string();
    }

    pub fn greeting(&self) -> Option<&str> {
        Some(self.greeting.as_str()).filter(|g| !g.is_empty())
    }

    /// What the server is called.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn room(&self) -> usize {
        self.room
    }

    pub fn rules(&self, name: &str) -> bool {
        is_in(&self.admins, name)
    }

    /// Whether who says that is called `name` may come, or why not.
    pub(super) fn may_come<'a>(&mut self, name: &str, key: &str, mut here: impl Iterator<Item = &'a str>) -> Result<(), u8> {
        if is_in(&self.banned, name) {
            return Err(why::BANNED);
        }
        if self.only_allowed && !is_in(&self.allowed, name) && !self.rules(name) {
            return Err(why::NOT_IN_THE_LIST);
        }
        let mark = mark(key);
        match self.known.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some((_, known)) if *known != mark => return Err(why::NAME),
            Some(_) => {}
            None => {
                self.known.push((name.to_string(), mark));
                let all: String = self.known.iter().map(|(n, m)| format!("{n}\t{m}\n")).collect();
                if let Err(e) = plan::whole(&self.folder.join(KNOWN), all.as_bytes()) {
                    eprintln!("{KNOWN}: {e}");
                }
            }
        }
        // The same one twice, from two copies of the game.
        if here.any(|n| n.eq_ignore_ascii_case(name)) {
            return Err(why::NAME);
        }
        Ok(())
    }
}

/// A line of who rules, as the server is told it from the launcher.
pub(super) fn obeys(line: &str) -> String {
    let line = line.trim_start_matches('/');
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let rest = rest.trim();
    // A name with spaces goes between quotes.
    let who = || match rest.strip_prefix('"').and_then(|r| r.split_once('"')) {
        Some((name, why)) => (name.to_string(), why.trim().to_string()),
        None => rest.split_once(' ').map_or((rest.to_string(), String::new()), |(n, w)| (n.to_string(), w.to_string())),
    };
    let (order, answer) = match word {
        "save" | "guardar" => (Order::Save, "Guardando el mundo."),
        "quit" | "apagar" => (Order::Stop, "El servidor se apaga."),
        "servermsg" | "aviso" if !rest.is_empty() => (Order::Say(rest.trim_matches('"').to_string()), ""),
        "kick" | "echar" if !rest.is_empty() => {
            let (name, why) = who();
            (Order::Kick { name, why }, "Hecho.")
        }
        "ban" | "vetar" if !rest.is_empty() => {
            let (name, why) = who();
            (Order::Ban { name, why }, "Hecho.")
        }
        _ => return "Puedes usar: /players, /save, /servermsg \"texto\", /kick \"nombre\" motivo, /ban \"nombre\" motivo, /quit".into(),
    };
    crate::served::orders_itself(order);
    answer.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_name_is_of_who_came_with_it() {
        let folder = std::env::temp_dir().join(format!("casa-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(plan::BANNED), "Malo\n").unwrap();
        std::fs::write(folder.join(plan::ALLOWED), "Ana\n\nluis\n").unwrap();
        let mut plan = Plan::default();
        let mut house = House::new(&folder, &plan);
        let nobody = || std::iter::empty();
        assert_eq!(house.may_come("Ana", "a", nobody()), Ok(()));
        assert_eq!(house.may_come("ana", "b", nobody()), Err(why::NAME));
        assert_eq!(house.may_come("malo", "c", nobody()), Err(why::BANNED));
        assert_eq!(house.may_come("Ana", "a", ["Ana"].into_iter()), Err(why::NAME));
        // It is known the next time too.
        plan.only_allowed = true;
        let mut house = House::new(&folder, &plan);
        assert_eq!(house.may_come("Ana", "b", nobody()), Err(why::NAME));
        assert_eq!(house.may_come("Ana", "a", nobody()), Ok(()));
        assert_eq!(house.may_come("Luis", "d", nobody()), Ok(()));
        assert_eq!(house.may_come("Eva", "e", nobody()), Err(why::NOT_IN_THE_LIST));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
