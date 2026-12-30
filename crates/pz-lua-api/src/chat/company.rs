//! Talking to those who play on other computers, in the game's own chat
//! window (`ISChat`).

use super::{with_chat_manager, ChatResult};
use pz_kahlua::{LuaResult, Thread, Value};
use crate::bind_character_sim::LuaGameCharacterRef;
use crate::hud::text_draw::{add_batched_draw, TextDrawHorizontal, TextDrawObject};
use pz_render::Rgba;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The names over the heads of those who play on other computers, and the
/// text each was last made for.
type Names = [Option<(String, Rc<RefCell<TextDrawObject>>)>; crate::bind_players::SEATS];

/// Something somebody has said.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    /// Which chat (`ChatType.getValue`).
    pub chat: i32,
    pub author: String,
    pub text: String,
    /// Only for one.
    pub to: Option<String>,
    /// Where: what is not shouted is not heard from far.
    pub at: Option<(f32, f32)>,
}

thread_local! {
    static SAID: RefCell<Vec<Said>> = const { RefCell::new(Vec::new()) };
    static NAMES: RefCell<Names> = const { RefCell::new([const { None }; crate::bind_players::SEATS]) };
    static COMMANDS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static OPENING: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn say(said: Said) {
    SAID.with(|s| s.borrow_mut().push(said));
}

/// What was said here, for the others.
pub fn take_said() -> Vec<Said> {
    SAID.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

/// The lines that began with a bar, for who keeps the server.
pub fn take_commands() -> Vec<String> {
    COMMANDS.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

/// `isClient()` is only true while the chat window asks.
pub(crate) fn is_opening() -> bool {
    OPENING.with(Cell::get)
}

/// Opens the chat window for a world with others, once.
pub fn opens(thread: &mut Thread, name: &str) -> LuaResult<()> {
    if with_chat_manager(|m| m.is_working()) {
        return Ok(());
    }
    let window = thread.globals().get_str("ISChat");
    if window.as_table().is_none() {
        return Ok(());
    }
    let create = thread.table_get(&window, &Value::str("createChat"))?;
    OPENING.with(|o| o.set(true));
    let made = thread.call1(&create, &[]);
    OPENING.with(|o| o.set(false));
    made?;
    with_chat_manager(|m| {
        m.is_called(name);
        m.gets_company()?;
        m.is_called(name);
        ChatResult::Ok(())
    })?;
    super::fire_pending_events(thread);
    Ok(())
}

/// Somebody else says something here.
pub fn hears(thread: &mut Thread, said: &Said) -> LuaResult<()> {
    with_chat_manager(|m| if m.is_working() { m.hears(said) } else { Ok(()) })?;
    super::fire_pending_events(thread);
    Ok(())
}

pub fn is_open() -> bool {
    with_chat_manager(|m| m.is_working())
}

/// The game itself says something, in the server's chat.
pub fn tells(thread: &mut Thread, text: &str) -> LuaResult<()> {
    super::ChatBase::forget_speakers();
    with_chat_manager(|m| if m.is_working() { m.show_server_chat_message(text) } else { Ok(()) })?;
    super::fire_pending_events(thread);
    Ok(())
}

/// `renderlast()` of somebody who plays elsewhere, at `place`: what they say
/// and their name.
pub fn render_last(place: usize, chr: &LuaGameCharacterRef, x: i32, y: i32) {
    let name = chr.try_borrow().ok().and_then(|c| c.username().map(str::to_string)).unwrap_or_default();
    let text = NAMES.with(|n| {
        let mut n = n.borrow_mut();
        let slot = n.get_mut(place)?;
        if slot.as_ref().is_none_or(|(told, _)| *told != name) {
            let mut text = TextDrawObject::new(255, 255, 255, true, true, true, true, true, true);
            text.read_string(&name);
            *slot = Some((name, Rc::new(RefCell::new(text))));
        }
        slot.as_ref().map(|(_, t)| t.clone())
    });
    let Some(text) = text else { return };
    let y = y - text.borrow().get_height();
    add_batched_draw(&text, TextDrawHorizontal::Center, f64::from(x), f64::from(y), Rgba(1.0, 1.0, 1.0, 1.0), true);
    super::characters::render_last(chr, x, y, false, false);
}

/// A turn of what they say: it goes away after a while.
pub fn turn() {
    for i in 0..crate::bind_players::SEATS {
        if let Some(chr) = crate::bind_players::other(i) {
            super::characters::chat_element(&chr).borrow_mut().update();
        }
    }
}

/// A line of the chat window that starts with a bar and is no chat:
/// `/players` is what those who play understand of a server's.
pub(crate) fn command(thread: &mut Thread, line: &str) -> LuaResult<()> {
    if line.trim() != "/players" {
        if crate::shared_world::is_guest() {
            COMMANDS.with(|c| c.borrow_mut().push(line.trim().to_string()));
            return Ok(());
        }
        return tells(thread, &format!("Unknown command {}", line.trim()));
    }
    let names: Vec<String> = crate::bind_players::everyone()
        .filter_map(|p| p.try_borrow().ok()?.username().map(|n| format!(" <LINE> - {n}")))
        .collect();
    tells(thread, &format!("Players connected ({}):{}", names.len(), names.concat()))
}
