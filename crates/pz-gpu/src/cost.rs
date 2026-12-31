//! What the graphics card and its driver take, for the log: a slow computer
//! says there whether it waits for the card, for the driver or for the screen.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use wgpu::hal::gles::told;

/// Microseconds the card has taken to draw, and in how many frames.
static DRAWING: AtomicU64 = AtomicU64::new(0);
static DRAWN: AtomicU64 = AtomicU64::new(0);

/// The card took this long for a frame, in milliseconds.
pub(crate) fn drew(ms: f32) {
    DRAWING.fetch_add((ms * 1000.0) as u64, Relaxed);
    DRAWN.fetch_add(1, Relaxed);
}

/// Of each of `frames`, those since it was last asked. Nothing if the card
/// has said nothing.
pub fn told_of(frames: u64) -> Option<String> {
    let [drawing, drawn, taken, taking, showing] = [&DRAWING, &DRAWN, &told::TAKEN, &told::TAKING, &told::SHOWING].map(|n| n.swap(0, Relaxed) as f64);
    let each = 1.0 / frames.max(1) as f64;
    let mut said = Vec::new();
    if drawn > 0.0 {
        said.push(format!("dibuja en {:.1} ms", drawing / drawn / 1e3));
    }
    if taken > 0.0 {
        said.push(format!("el controlador se pide {:.1} veces por fotograma y tarda {:.1} ms, y enseñarlo {:.1}", taken * each, taking * each / 1e6, showing * each / 1e6));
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
        let line = told_of(2).unwrap();
        assert!(line.starts_with("grafica: dibuja en "), "{line}");
    }
}
