//! What the Lua of the game and of the mods takes: `PZ_LUA_PROFILE=<file>`
//! writes there, about every millisecond Lua runs, what is being called, one
//! a line: seconds since the start and then the functions, the engine's first
//! call first. Without it, a call only looks at a flag.
use std::cell::RefCell;
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::vm::CallFrame;

static DUE: AtomicBool = AtomicBool::new(false);
/// When it was asked for, in microseconds since the start.
static ASKED: AtomicU64 = AtomicU64::new(0);

fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

fn now() -> u64 {
    start().elapsed().as_micros() as u64
}

thread_local! {
    static OUT: RefCell<Option<std::io::BufWriter<std::fs::File>>> = const { RefCell::new(None) };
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
    start();
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_millis(1));
        if !DUE.load(Relaxed) {
            ASKED.store(now(), Relaxed);
            DUE.store(true, Relaxed);
        }
    });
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
    if !certain && at.saturating_sub(ASKED.load(Relaxed)) > 150 {
        return;
    }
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
