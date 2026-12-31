//! What the graphics card and its driver take, for the log: a slow computer
//! says there whether it waits for the card, for the driver or for the screen.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use wgpu::hal::gles::told;

/// Microseconds the card has taken to draw, and in how many frames.
static DRAWING: AtomicU64 = AtomicU64::new(0);
static DRAWN: AtomicU64 = AtomicU64::new(0);

/// Nanoseconds the game has waited for the screen and for the last frame to
/// be written down.
static SCREEN: AtomicU64 = AtomicU64::new(0);
static WRITER: AtomicU64 = AtomicU64::new(0);

/// Pieces of ground on the screen, and those of them drawn anew.
static PIECES: AtomicU64 = AtomicU64::new(0);
static REDRAWN: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static TOLD: Cell<Option<fn(f64)>> = const { Cell::new(None) };
    static WAITED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// All that this thread has waited so far.
pub fn waited() -> Duration {
    WAITED.get()
}

/// Every wait of this thread is told to `to`, in milliseconds: it is not
/// work of whoever was at it.
pub fn tell_waits(to: fn(f64)) {
    TOLD.set(Some(to));
}

fn waiting<R>(whose: &AtomicU64, f: impl FnOnce() -> R) -> R {
    let start = Instant::now();
    let result = f();
    let took = start.elapsed();
    WAITED.set(WAITED.get() + took);
    whose.fetch_add(took.as_nanos() as u64, Relaxed);
    if let Some(to) = TOLD.get() { to(took.as_secs_f64() * 1000.0); }
    result
}

/// Runs `f`, which waits for the screen.
pub(crate) fn for_the_screen<R>(f: impl FnOnce() -> R) -> R {
    waiting(&SCREEN, f)
}

/// Runs `f`, which waits for the last frame to be written down.
pub(crate) fn for_the_writer<R>(f: impl FnOnce() -> R) -> R {
    waiting(&WRITER, f)
}

/// The card took this long for a frame, in milliseconds.
pub(crate) fn drew(ms: f32) {
    DRAWING.fetch_add((ms * 1000.0) as u64, Relaxed);
    DRAWN.fetch_add(1, Relaxed);
}

/// A frame shows so many `pieces` of ground, and draws some of them anew.
pub fn ground(pieces: usize, redrawn: usize) {
    PIECES.fetch_add(pieces as u64, Relaxed);
    REDRAWN.fetch_add(redrawn as u64, Relaxed);
}

/// Of each of `frames`, those since it was last asked. Nothing if the card
/// has said nothing.
pub fn told_of(frames: u64) -> Option<String> {
    let [drawing, drawn, taken, taking, showing, screen, writer, pieces, redrawn] = [&DRAWING, &DRAWN, &told::TAKEN, &told::TAKING, &told::SHOWING, &SCREEN, &WRITER, &PIECES, &REDRAWN].map(|n| n.swap(0, Relaxed) as f64);
    let each = 1.0 / frames.max(1) as f64;
    let mut said = Vec::new();
    if drawn > 0.0 {
        said.push(format!("dibuja en {:.1} ms", drawing / drawn / 1e3));
    }
    if taken > 0.0 {
        said.push(format!("el controlador se pide {:.1} veces por fotograma y tarda {:.1} ms, y enseñarlo {:.1}", taken * each, taking * each / 1e6, showing * each / 1e6));
    }
    if screen + writer > 0.0 {
        said.push(format!("el juego espera {:.1} ms a la pantalla y {:.1} a que se escriba el anterior", screen * each / 1e6, writer * each / 1e6));
    }
    if pieces > 0.0 {
        said.push(format!("{:.0} trozos de suelo por fotograma, {:.1} de ellos nuevos", pieces * each, redrawn * each));
    }
    (!said.is_empty()).then(|| format!("grafica: {}", said.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_told_for_each_frame() {
        drew(3.0);
        drew(5.0);
        thread_local!(static SUM: Cell<f64> = const { Cell::new(0.0) });
        tell_waits(|ms| SUM.set(SUM.get() + ms));
        ground(40, 3);
        for_the_screen(|| std::thread::sleep(Duration::from_millis(4)));
        assert!(SUM.get() >= 4.0 && waited() >= Duration::from_millis(4));
        let line = told_of(2).unwrap();
        assert!(line.starts_with("grafica: dibuja en "), "{line}");
        assert!(line.contains("el juego espera "), "{line}");
        assert!(line.ends_with("20 trozos de suelo por fotograma, 1.5 de ellos nuevos"), "{line}");
    }
}
