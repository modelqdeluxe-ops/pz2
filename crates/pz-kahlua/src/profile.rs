//! What the Lua of the game and of the mods takes. A thread asks every so
//! often what is being called; the rest of the time, a call only looks at a
//! flag.
//!
//! - [`share_out`]: how long the Lua of each owner of a folder takes, always
//!   on while there are mods.
//! - `PZ_LUA_PROFILE=<file>` writes there, about every millisecond Lua runs,
//!   all that is being called, one a line: seconds since the start and then
//!   the functions, the engine's first call first.
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::vm::CallFrame;

static DUE: AtomicBool = AtomicBool::new(false);
/// When it was asked for, in microseconds since the start.
static ASKED: AtomicU64 = AtomicU64::new(0);
/// How long before it had been asked for, or could have been, likewise.
static APART: AtomicU64 = AtomicU64::new(0);
/// How often it is asked for, likewise. Nobody asks at 0.
static EACH: AtomicU64 = AtomicU64::new(0);

fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

fn now() -> u64 {
    start().elapsed().as_micros() as u64
}

thread_local! {
    static OUT: RefCell<Option<std::io::BufWriter<std::fs::File>>> = const { RefCell::new(None) };
    static SHARES: RefCell<Option<Shares>> = const { RefCell::new(None) };
}

/// Asks every `each` microseconds from now on, or more often if it already did.
fn ask_each(each: u64) {
    let before = EACH.load(Relaxed);
    if before != 0 {
        return EACH.store(each.min(before), Relaxed);
    }
    EACH.store(each, Relaxed);
    start();
    let asks = || {
        let mut last = now();
        loop {
            std::thread::sleep(Duration::from_micros(EACH.load(Relaxed)));
            let at = now();
            if !DUE.load(Relaxed) {
                APART.store(at - last, Relaxed);
                ASKED.store(at, Relaxed);
                DUE.store(true, Relaxed);
            }
            last = at;
        }
    };
    if let Err(e) = std::thread::Builder::new().name("mide lua".into()).stack_size(64 << 10).spawn(asks) {
        eprintln!("mide lua: {e}");
    }
}

/// What the Lua of each has taken.
struct Shares {
    /// Whose the files under each folder are.
    folders: Vec<(String, usize)>,
    /// The files seen so far, by where their name is.
    known: HashMap<*const u8, (Rc<str>, Option<usize>)>,
    ms: Vec<f32>,
}

fn plain(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

impl Shares {
    fn new(folders: &[(String, usize)]) -> Self {
        let whose = folders.iter().filter(|f| !f.0.is_empty()).map(|(folder, whose)| (plain(folder) + "/", *whose)).collect();
        Self { folders: whose, known: HashMap::new(), ms: vec![0.0; folders.iter().map(|f| f.1 + 1).max().unwrap_or(0)] }
    }

    fn whose(&mut self, file: &Rc<str>) -> Option<usize> {
        let folders = &self.folders;
        let find = || {
            let path = plain(file);
            (file.clone(), folders.iter().find(|f| path.starts_with(&f.0)).map(|f| f.1))
        };
        self.known.entry(file.as_ptr()).or_insert_with(find).1
    }

    /// Who is to answer for what `frames` are doing: the innermost of them.
    /// One that only stands in for a function of the game and calls it, by
    /// the same name, does not answer for what that one takes.
    fn answers(&mut self, frames: &[CallFrame]) -> Option<usize> {
        let mut inside: Option<&Rc<str>> = None;
        for f in frames.iter().rev() {
            let Some(c) = &f.closure else { continue };
            let p = &c.prototype;
            match p.filename.as_ref().and_then(|file| self.whose(file)) {
                Some(_) if inside.is_some() && inside == p.name.as_ref() => return None,
                Some(who) => return Some(who),
                None => inside = p.name.as_ref(),
            }
        }
        None
    }
}

/// From now on, and in this thread, counts what the Lua under each folder
/// takes for the one it says.
pub fn share_out(folders: &[(String, usize)]) {
    SHARES.with(|s| *s.borrow_mut() = Some(Shares::new(folders)));
    ask_each(2000);
}

/// Milliseconds of each since the last time, to `take`.
pub fn shares(take: impl FnOnce(&[f32])) {
    SHARES.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            take(&s.ms);
            s.ms.fill(0.0);
        }
    });
}

/// Begins, if it is asked for, in the thread that runs Lua.
pub fn begin() {
    let Some(file) = std::env::var_os("PZ_LUA_PROFILE") else { return };
    if OUT.with(|o| o.borrow().is_some()) {
        return;
    }
    match std::fs::File::create(&file) {
        Ok(f) => OUT.with(|o| *o.borrow_mut() = Some(std::io::BufWriter::new(f))),
        Err(e) => return println!("PZ_LUA_PROFILE: {e}"),
    }
    ask_each(1000);
}

#[inline(always)]
pub(crate) fn is_due() -> bool {
    DUE.load(Relaxed)
}

/// What `frames` are doing. `certain`: it was asked for inside of them; if
/// not, only when it was just asked for, or it could have been elsewhere.
#[cold]
pub(crate) fn sample(frames: &[CallFrame], certain: bool) {
    DUE.store(false, Relaxed);
    let at = now();
    let since = at.saturating_sub(ASKED.load(Relaxed));
    if !certain && since > 150 {
        return;
    }
    SHARES.with(|s| {
        let Ok(mut s) = s.try_borrow_mut() else { return };
        let Some(s) = s.as_mut() else { return };
        if let Some(who) = s.answers(frames) {
            // One moment stands for all there are between two.
            s.ms[who] += (APART.load(Relaxed) + if certain { since } else { 0 }) as f32 / 1000.0;
        }
    });
    OUT.with(|o| {
        let Ok(mut o) = o.try_borrow_mut() else { return };
        let Some(o) = o.as_mut() else { return };
        let mut line = format!("{:.4} ", at as f64 / 1e6);
        for (i, f) in frames.iter().enumerate() {
            if i > 0 {
                line.push(';');
            }
            match (&f.closure, &f.native) {
                (Some(c), _) => {
                    let p = &c.prototype;
                    let here = p.lines.get(f.pc.saturating_sub(1)).copied().unwrap_or(0);
                    let _ = write!(line, "{}:{}:{}:{here}", p.filename.as_deref().unwrap_or("?"), p.lines.first().copied().unwrap_or(0), p.name.as_deref().unwrap_or("?"));
                }
                (None, Some(n)) => {
                    let _ = write!(line, "={}", n.name);
                }
                _ => line.push('?'),
            }
        }
        line.push('\n');
        let _ = o.write_all(line.replace(' ', "_").replacen('_', " ", 1).as_bytes());
    });
}

/// Writes what is left.
pub fn end() {
    OUT.with(|o| drop(o.borrow_mut().take()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{LuaClosure, Prototype};

    fn frame(file: &Rc<str>, name: &str) -> CallFrame {
        let prototype = Rc::new(Prototype { filename: Some(file.clone()), name: Some(name.into()), ..Default::default() });
        CallFrame {
            closure: Some(LuaClosure::new(prototype, crate::table::TableRef::new())),
            native: None,
            pc: 0,
            local_base: 0,
            return_base: 0,
            n_arguments: 0,
            from_lua: true,
            restore_top: false,
        }
    }

    #[test]
    fn each_answers_for_its_own() {
        let of = |p: &str| -> Rc<str> { p.into() };
        let (game, one, two) = (of("C:/Juego/media/lua/client/ISUI/ISPanel.lua"), of("C:\\Taller\\1\\mods\\Uno\\42\\media\\lua\\a.lua"), of("c:/taller/2/mods/unos/common/media/lua/b.lua"));
        let folders = [("C:/Taller/1/mods/Uno/42", 0), ("C:/Taller/1/mods/Uno/common/", 0), ("C:/Taller/2/mods/Unos/common", 1), ("", 1)];
        let mut s = Shares::new(&folders.map(|(f, who)| (f.to_string(), who)));
        assert_eq!(s.ms.len(), 2);
        assert_eq!(s.answers(&[frame(&game, "render")]), None);
        assert_eq!(s.answers(&[frame(&game, "render"), frame(&one, "dibuja")]), Some(0));
        // It calls the game: it would not have been called without it.
        assert_eq!(s.answers(&[frame(&one, "Add"), frame(&game, "refresh"), frame(&game, "render")]), Some(0));
        // It stands in for the one of the game, that would have been called anyway.
        assert_eq!(s.answers(&[frame(&one, "render"), frame(&game, "render")]), None);
        assert_eq!(s.answers(&[frame(&one, "render"), frame(&two, "render"), frame(&game, "render"), frame(&game, "drawRect")]), None);
        assert_eq!(s.answers(&[frame(&one, "render"), frame(&two, "render")]), Some(1));
    }
}
