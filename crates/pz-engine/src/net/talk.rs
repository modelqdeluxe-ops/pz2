//! Who is in the game and what they say to each other.

use std::cell::RefCell;

use pz_lua_api::bind_players::{self, MAX_PLAYERS};
use pz_lua_api::chat::company::{self, Said};
use pz_lua_api::LuaManager;

use super::wire::Wire;

impl Wire for Said {
    fn put(&self, out: &mut Vec<u8>) {
        (self.chat, self.author.clone(), self.text.clone()).put(out);
        (self.to.clone(), self.at).put(out);
    }
    fn get(from: &mut &[u8]) -> Option<Self> {
        let (chat, author, text) = Wire::get(from)?;
        let (to, at) = Wire::get(from)?;
        Some(Said { chat, author, text, to, at })
    }
}

/// The longest line of the chat window.
const LONGEST: usize = 800;

/// What `who` says, by the name the game knows them by.
pub(super) fn said_by(who: &str, mut said: Said) -> Said {
    said.author = who.to_string();
    if let Some((end, _)) = said.text.char_indices().nth(LONGEST) {
        said.text.truncate(end);
    }
    said
}

/// Two people of the same name could not be told apart.
pub(super) fn name_apart(name: &str, taken: &[String]) -> String {
    let name: String = name.chars().filter(|c| !c.is_control() && !"<>[]\"".contains(*c)).take(32).collect();
    let name = if name.trim().is_empty() { "Superviviente".to_string() } else { name.trim().to_string() };
    let free = |n: &String| !taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    let numbered = (2..).map(|n| format!("{name}{n}"));
    std::iter::once(name.clone()).chain(numbered).find(free).unwrap_or(name)
}

thread_local! {
    /// The names of those who were here.
    static HERE: RefCell<[Option<String>; MAX_PLAYERS]> = const { RefCell::new([const { None }; MAX_PLAYERS]) };
}

pub(super) fn forget() {
    HERE.with(|h| *h.borrow_mut() = Default::default());
}

pub(crate) fn in_spanish() -> bool {
    let core = pz_lua_api::bind_core::shared_core();
    let language = core.borrow().get_option_language_name();
    ["ES", "AR"].contains(&language.as_str())
}

/// The chat window is open, everybody has their name, and who comes and goes
/// is told.
pub(super) fn turn(lua: &mut LuaManager, name: &str) {
    let Some(me) = bind_players::player(0) else { return };
    if me.borrow().username() != Some(name) {
        me.borrow_mut().set_username(Some(name));
    }
    super::fault("La ventana de charla", company::opens(&mut lua.thread, name));
    company::turn();
    let now: [Option<String>; MAX_PLAYERS] =
        std::array::from_fn(|i| bind_players::other(i).and_then(|o| o.borrow().username().map(str::to_string)));
    let before = HERE.with(|h| h.replace(now.clone()));
    for (now, before) in now.iter().zip(&before) {
        let (who, comes) = match (now, before) {
            (Some(who), None) => (who, true),
            (None, Some(who)) => (who, false),
            _ => continue,
        };
        let text = match (in_spanish(), comes) {
            (true, true) => format!("{who} ha entrado en la partida."),
            (true, false) => format!("{who} ha salido de la partida."),
            (false, true) => format!("{who} has joined the game."),
            (false, false) => format!("{who} has left the game."),
        };
        super::fault("La ventana de charla", company::tells(&mut lua.thread, &text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_shares_a_name() {
        let taken = ["Ana".to_string(), "ana2".to_string()];
        assert_eq!(name_apart("ana", &taken), "ana3");
        assert_eq!(name_apart(" Luis <b>\n", &taken), "Luis b");
        assert_eq!(name_apart("  ", &[]), "Superviviente");
    }

    #[test]
    fn what_is_said_travels() {
        let said = Said { chat: 3, author: "otro".into(), text: "ñ".repeat(900), to: None, at: Some((1.0, 2.0)) };
        let said = said_by("Ana", said);
        assert_eq!((said.author.as_str(), said.text.chars().count()), ("Ana", LONGEST));
        let mut out = Vec::new();
        said.put(&mut out);
        assert_eq!(Said::get(&mut &out[..]), Some(said));
    }
}
