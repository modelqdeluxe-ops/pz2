//! To host and to join from the game's own menu.
//!
//! The menu of the installed game has both entries, for screens that talk to
//! servers this engine has not. Here they open one of ours: who hosts says
//! with what password, and the next game they open is open to others; who
//! joins says where, and once the game has come goes on as with any saved
//! one, with the game's own screens to make a character if there is none.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::PathBuf;

use pz_kahlua::{TableRef, Value};
use pz_lua_api::expose::{bool_arg, global, int_arg, str_arg};
use pz_lua_api::LuaManager;
use pz_network::door::Door;

use super::guest::{Guest, Stage};
use super::{Plan, PORT};

const MENU: &str = include_str!("lobby_menu.txt");

/// What was written the last time, kept for the next.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Written {
    address: String,
    password: String,
    name: String,
    port: u16,
}

impl Default for Written {
    fn default() -> Self {
        Self { address: String::new(), password: String::new(), name: String::new(), port: PORT }
    }
}

impl Written {
    fn read(text: &str) -> Self {
        let mut out = Self::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let value = value.trim();
            match key.trim() {
                "address" => out.address = value.into(),
                "password" => out.password = value.into(),
                "name" => out.name = value.into(),
                "port" => out.port = value.parse().unwrap_or(PORT),
                _ => {}
            }
        }
        out
    }

    fn text(&self) -> String {
        let mut out = String::new();
        let Self { address, password, name, port } = self;
        for (key, value) in [("address", address), ("password", password), ("name", name)] {
            let _ = writeln!(out, "{key}={}", value.replace(['\n', '\r'], " "));
        }
        let _ = writeln!(out, "port={port}");
        out
    }
}

#[derive(Default)]
struct Lobby {
    /// Who is being asked to let us in.
    joining: Option<Guest>,
    /// Why the last try, or the last game, ended.
    ended: Option<String>,
    /// What was asked for to join, until the game begins.
    asked: Option<Plan>,
}

thread_local! {
    static LOBBY: RefCell<Lobby> = RefCell::default();
}

fn folder() -> PathBuf {
    pz_lua_api::bind_core::shared_core().borrow().cache_dir().map(PathBuf::from).unwrap_or_default()
}

fn file() -> PathBuf {
    folder().join("multijugador.ini")
}

fn written() -> Written {
    std::fs::read_to_string(file()).map(|t| Written::read(&t)).unwrap_or_default()
}

fn keep(change: impl FnOnce(&mut Written)) {
    let mut now = written();
    change(&mut now);
    if let Err(e) = std::fs::write(file(), now.text()) {
        eprintln!("No se pudo guardar lo escrito para jugar con otros: {e}");
    }
}

/// The addresses others may find this computer at: the one of the house, and
/// the one of the router if it says it.
fn addresses(port: u16) -> Vec<String> {
    let mut out: Vec<String> = pz_network::door::address_here().map(|a| a.to_string()).into_iter().collect();
    if let Some(outside) = pz_network::door::address_outside() {
        out.insert(0, outside.to_string());
    }
    if port != PORT {
        out.iter_mut().for_each(|a| *a = format!("{a}:{port}"));
    }
    out
}

/// Why the game with others that has just been left ended, to be told in the
/// menu.
pub fn it_ended(why: &str) {
    LOBBY.with(|l| l.borrow_mut().ended = Some(why.to_string()));
}

/// Who was joining when the game had to be read again, with the mods of the
/// other's: it is asked for again.
pub(crate) fn was_joining() -> Option<Plan> {
    LOBBY.with(|l| l.borrow().asked.clone()).filter(|_| super::is_guest())
}

fn join(address: String, password: String, name: String) {
    let seat = Guest::join(&address, &password, name.clone(), folder().join("Saves"));
    LOBBY.with(|l| {
        let mut l = l.borrow_mut();
        l.ended = None;
        l.asked = Some(Plan::Join { address, password, name });
        match seat {
            Ok(guest) => l.joining = Some(guest),
            Err(why) => l.ended = Some(why),
        }
    });
}

/// The menu has just been made: its two entries are ours.
pub(crate) fn opens(lua: &mut LuaManager) {
    let thread = &mut lua.thread;
    global(thread, "cuarentenaRed", |c| {
        let t = TableRef::new();
        let w = written();
        let text = |key: &str, value: &str| t.set_str(key, Value::str(value));
        text("address", &w.address);
        text("password", &w.password);
        text("name", &w.name);
        text("port", &w.port.to_string());
        let mut port = w.port;
        if let Some(Plan::Host { port: open, .. }) = super::plan() {
            t.set_str("hosting", Value::Bool(true));
            port = open;
        }
        t.set_str("where", Value::str(&addresses(port).join("   ")));
        t.set_str("spanish", Value::Bool(super::talk::in_spanish()));
        LOBBY.with(|l| {
            let l = l.borrow();
            if let Some(why) = &l.ended {
                t.set_str("ended", Value::str(why));
            }
            if let Some(guest) = &l.joining {
                let far: f64 = match guest.stage() {
                    Stage::Fetching(got, all) => f64::from(*got) / f64::from((*all).max(1)),
                    _ => 0.0,
                };
                t.set_str("joining", Value::from(far));
                t.set_str("gettingUp", Value::Bool(matches!(guest.stage(), Stage::GettingUp)));
            }
        });
        Ok(c.push(t))
    });
    global(thread, "cuarentenaHospeda", |c| {
        if !bool_arg(c, 0) {
            super::set_plan(None);
            return Ok(0);
        }
        let port = u16::try_from(int_arg(c, 1)).ok().filter(|p| *p > 0).unwrap_or(PORT);
        let text = |i| str_arg(c, i).map_or_else(String::new, |t| t.trim().to_string());
        let (password, name) = (text(2), text(3));
        keep(|w| {
            w.port = port;
            w.password = password.clone();
            w.name = name.clone();
        });
        super::set_plan(Some(Plan::Host { port, password, name }));
        Ok(0)
    });
    global(thread, "cuarentenaUnete", |c| {
        let text = |i| str_arg(c, i).map_or_else(String::new, |t| t.trim().to_string());
        let (address, password, name) = (text(0), text(1), text(2));
        keep(|w| {
            w.address = address.clone();
            w.password = password.clone();
            w.name = name.clone();
        });
        join(address, password, name);
        Ok(0)
    });
    global(thread, "cuarentenaDejalo", |_| {
        LOBBY.with(|l| {
            let mut l = l.borrow_mut();
            *l = Lobby::default();
        });
        Ok(0)
    });
    if let Err(e) = run(lua, MENU, &[]) {
        eprintln!("El menú para jugar con otros no se ha podido hacer: {e}");
        return;
    }
    if let Some(Plan::Join { address, password, name }) = super::plan() {
        // Only once: the next time the menu comes it is to stay in it.
        super::set_plan(None);
        keep(|w| {
            w.address = address.clone();
            w.password = password.clone();
            w.name = name.clone();
        });
        join(address, password, name);
        let _ = run(lua, "CuarentenaRed.muestra('UNIRSE')", &[]).map_err(|e| eprintln!("{e}"));
    } else if LOBBY.with(|l| l.borrow().ended.is_some()) {
        let _ = run(lua, "CuarentenaRed.muestra('UNIRSE')", &[]).map_err(|e| eprintln!("{e}"));
    }
}

/// The reader keeps one byte of each letter and takes the bytes of a string
/// for UTF-8: the letters that are not ASCII, all of them inside strings, go
/// byte by byte as `\ddd`.
fn plain(source: &str) -> String {
    source.bytes().map(|b| if b.is_ascii() { char::from(b).to_string() } else { format!("\\{b:03}") }).collect()
}

pub(crate) fn run(lua: &mut LuaManager, source: &str, args: &[Value]) -> Result<(), String> {
    let f = pz_kahlua::stdlib::load_string(&plain(source), Some("cuarentena"), lua.thread.globals().clone()).map_err(|e| e.to_string())?;
    lua.thread.pcall_ex(&f, args).map(|_| ()).map_err(|(_, _, e)| e.to_string())
}

/// While playing: how the others come in, once the router has answered.
pub(super) fn tells_the_door(lua: &mut LuaManager, door: Door, port: u16) {
    let here = pz_network::door::address_here().map_or_else(|| "?".to_string(), |a| a.to_string());
    let end = if port == PORT { String::new() } else { format!(":{port}") };
    let text = match (super::talk::in_spanish(), door) {
        (_, Door::Asking) => return,
        (true, Door::Open(Some(out))) => format!("Partida abierta a tus amigos.\nDirección para ellos: {out}{end}\nEn tu misma casa: {here}{end}"),
        (false, Door::Open(Some(out))) => format!("Your game is open to your friends.\nAddress for them: {out}{end}\nIn your own house: {here}{end}"),
        (true, Door::Open(None)) => format!("Partida abierta.\nEn tu misma casa: {here}{end}\nTu compañía de internet no deja llamar a tu casa desde fuera:\npara jugar con quien esté lejos hace falta una red privada (VPN) entre vosotros."),
        (false, Door::Open(None)) => format!("Your game is open.\nIn your own house: {here}{end}\nYour internet company does not let others call your house:\nto play with somebody far away you need a private network (VPN) between you."),
        (true, Door::Closed) => format!("Partida abierta.\nEn tu misma casa: {here}{end}\nPara quien esté lejos: abre en el router el puerto {port} (UDP) hacia {here},\no usad una red privada (VPN) entre vosotros."),
        (false, Door::Closed) => format!("Your game is open.\nIn your own house: {here}{end}\nFor somebody far away: open port {port} (UDP) of the router towards {here},\nor use a private network (VPN) between you."),
    };
    println!("{text}");
    let shows = "local x = ISModalDialog:new((getCore():getScreenWidth() - 560) / 2, 40, 560, 160, ..., false) x:initialise() x:addToUIManager()";
    let _ = run(lua, shows, &[Value::str(&text)]).map_err(|e| eprintln!("{e}"));
}

/// While playing: the game of the other is over. There is no more world to
/// play in, so it goes back to the menu, which saves the character.
pub(super) fn tells_it_is_over(lua: &mut LuaManager, why: &str) {
    println!("{why}");
    let ends = "
        local why = ...
        local w, h = getCore():getScreenWidth(), getCore():getScreenHeight()
        local x = ISModalDialog:new((w - 480) / 2, (h - 140) / 2, 480, 140, why, false, nil, function()
            setGameSpeed(1)
            pauseSoundAndMusic()
            setShowPausedMessage(true)
            getCore():quit()
        end)
        x:initialise()
        x:addToUIManager()
        x:setAlwaysOnTop(true)";
    let _ = run(lua, ends, &[Value::str(why)]).map_err(|e| eprintln!("{e}"));
}

/// The mods of the game that has come that are not in this computer: without
/// them it would be another game, with holes in it.
pub fn mods_lacked(fs: &mut pz_fs::GameFs, saves: &std::path::Path, mode: &str, name: &str) -> Vec<String> {
    let list = pz_fs::mods::read_active_mods(&saves.join(mode).join(name).join("mods.txt")).unwrap_or_default();
    list.mods.into_iter().filter(|id| fs.available_mod_dir(id).is_none()).collect()
}

/// What is said to who lacks them, in lines that fit in the menu.
pub fn told_lacks(lacks: &[String]) -> String {
    let mut named = String::new();
    let mut told = 0;
    for id in lacks {
        if told > 0 && named.chars().count() + id.chars().count() > 70 {
            break;
        }
        named += if told > 0 { ", " } else { "" };
        named += id;
        told += 1;
    }
    if told < lacks.len() {
        named += &format!(" y {} más", lacks.len() - told);
    }
    format!("Te faltan mods de este servidor:\n{named}\nEntra desde «Servidor», en el launcher: los descarga y sigues hasta dentro.")
}

/// Each frame of the menu.
pub(crate) fn turn(lua: &mut LuaManager) {
    let Some(mut guest) = LOBBY.with(|l| l.borrow_mut().joining.take()) else { return };
    guest.pump();
    let (mode, name) = match guest.stage() {
        Stage::Over(why) => {
            it_ended(why);
            return;
        }
        Stage::Ready { mode, name } => (mode.clone(), name.clone()),
        _ if guest.is_forgotten() => {
            it_ended("Quien hospeda no contesta.");
            return;
        }
        _ => {
            LOBBY.with(|l| l.borrow_mut().joining = Some(guest));
            return;
        }
    };
    if let Some(Plan::Join { address, password, name }) = LOBBY.with(|l| l.borrow().asked.clone()) {
        // The launcher has them at hand from now on.
        let friend = pz_network::sign::Friend { address, password, player: name, name: String::new() };
        if let Err(e) = pz_network::sign::joined(&folder(), friend) {
            eprintln!("No se pudo apuntar el servidor: {e}");
        }
    }
    let lacks = mods_lacked(&mut lua.fs.borrow_mut(), &folder().join("Saves"), &mode, &name);
    if !lacks.is_empty() {
        it_ended(&told_lacks(&lacks));
        return;
    }
    super::set_guest(guest);
    if let Err(e) = run(lua, "CuarentenaRed.entra(...)", &[Value::str(&mode), Value::str(&name)]) {
        eprintln!("La partida de otro no se puede abrir: {e}");
        it_ended("La partida ha llegado, pero no se puede abrir. Mira el registro.");
        super::close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_written_comes_back() {
        let w = Written { address: "10.0.0.4".into(), password: "a = b".into(), name: "Ana".into(), port: 17000 };
        assert_eq!(Written::read(&w.text()), w);
        assert_eq!(Written::read("port=nada"), Written::default());
    }

    #[test]
    fn nobody_enters_without_the_mods_of_the_server() {
        let dir = std::env::temp_dir().join(format!("pz-lobby-mods-{}", std::process::id()));
        let world = dir.join("Saves/Apocalypse/suyo");
        std::fs::create_dir_all(&world).unwrap();
        let mut fs = pz_fs::GameFs::new(&dir);
        assert!(mods_lacked(&mut fs, &dir.join("Saves"), "Apocalypse", "suyo").is_empty());
        let mods = (0..20).map(|n| format!("mod{n}")).collect();
        let text = pz_fs::mods::active_mods_to_string(&pz_fs::ActiveMods { mods, map_order: Vec::new() });
        std::fs::write(world.join("mods.txt"), text).unwrap();
        let lacks = mods_lacked(&mut fs, &dir.join("Saves"), "Apocalypse", "suyo");
        assert_eq!(lacks.len(), 20);
        let told = told_lacks(&lacks);
        let lines: Vec<&str> = told.lines().collect();
        assert!(lines.len() == 3 && lines[1].starts_with("mod0, mod1, ") && lines[1].ends_with(" más"), "{told}");
        assert!(told.lines().all(|l| l.chars().count() < 90), "{told}");
        assert!(told_lacks(&lacks[..1]).contains("\nmod0\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_menu_keeps_its_accents() {
        let mut lua = pz_kahlua::Thread::new(pz_kahlua::TableRef::new());
        let source = "return 'Contraseña, ¿dirección?'";
        let f = pz_kahlua::stdlib::load_string(&plain(source), Some("t"), lua.globals().clone()).unwrap();
        assert_eq!(lua.pcall_ex(&f, &[]).map_err(|_| ()).unwrap()[0].as_str(), Some("Contraseña, ¿dirección?"));
    }
}
