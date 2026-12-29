//! The way to play chosen in the launcher: the menu opens where its own
//! buttons would have led.

use std::cell::RefCell;

use pz_kahlua::Value;
use pz_lua_api::LuaManager;

/// How they are called on the command line; the first ones are the game's.
pub const MODES: [&str; 8] = ["Apocalypse", "Outbreak", "Rising", "Extinction", "Sandbox", "Challenges", "Host", "Join"];

thread_local! {
    static CHOSEN: RefCell<Option<(String, bool)>> = const { RefCell::new(None) };
}

/// Opens the menu in `mode` (one of [`MODES`]) the first time there is one.
pub fn choose(mode: String) {
    CHOSEN.with(|c| *c.borrow_mut() = Some((mode, false)));
}

/// Gives 0 while the menu is not ready, 1 once the button of a new game is
/// pressed, and 2 when there is nothing left to do.
const OPENS: &str = "
    local mode, pressed = ...
    local main = MainScreen and MainScreen.instance
    if not main or main.delay > 0 then return 0 end
    if mode == 'Host' or mode == 'Join' then
        if CuarentenaRed then CuarentenaRed.muestra(mode == 'Host' and 'HOSPEDAR' or 'UNIRSE') end
        return 2
    end
    local solo = main.soloScreen
    if not solo or not main.survivalOption then return 2 end
    if not pressed then
        MainScreen.onMenuItemMouseDownMainMenu(main.survivalOption, 0, 0)
    end
    -- The first time the game offers its tutorial instead, and goes on after a no.
    if not solo:isVisible() then return 1 end
    for _, panel in ipairs(solo.panels) do
        if panel.data and panel.data.mode == mode then
            solo:onItemClick(panel, 0, 0)
            solo:clickPlay()
            break
        end
    end
    return 2";

/// Each frame of the menu.
pub(crate) fn turn(lua: &mut LuaManager) {
    let Some((mode, pressed)) = CHOSEN.with(|c| c.borrow_mut().take()) else { return };
    let done = pz_kahlua::stdlib::load_string(OPENS, Some("chosen mode"), lua.thread.globals().clone())
        .map_err(|e| e.to_string())
        .and_then(|f| lua.thread.pcall_ex(&f, &[Value::str(&mode), Value::Bool(pressed)]).map_err(|(_, _, e)| e.to_string()));
    match done.as_ref().map(|values| values.first()) {
        Ok(Some(Value::Num(n))) if *n < 2.0 => CHOSEN.with(|c| *c.borrow_mut() = Some((mode, *n > 0.0))),
        Ok(_) => {}
        Err(e) => eprintln!("El modo «{mode}» no se ha podido abrir desde el launcher: {e}"),
    }
}

/// What comes after the menu is not to come back to it.
pub(crate) fn forget() {
    CHOSEN.with(|c| *c.borrow_mut() = None);
}
