//! What the server says, kept in files that do not grow for ever, and the
//! last of it at hand.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// A file longer than this gives way to a new one.
const LARGE: u64 = 4 << 20;
const FILES: u32 = 5;
/// Lines at hand for the launcher.
const AT_HAND: usize = 400;
/// The times a line that comes back is written whole; then only when they
/// have doubled.
const WHOLE: u32 = 8;
const DIFFERENT: usize = 4000;

/// Something that was said.
pub struct Entry {
    pub number: u64,
    /// About the server itself, for who runs it; the rest is the engine's.
    pub event: bool,
    pub text: String,
}

pub struct Journal {
    folder: PathBuf,
    file: Option<File>,
    size: u64,
    last: VecDeque<Entry>,
    next: u64,
    seen: HashMap<u64, u32>,
}

fn mark(line: &str) -> u64 {
    line.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

impl Journal {
    pub fn open(folder: &Path) -> Self {
        let _ = std::fs::create_dir_all(folder);
        let file = std::fs::OpenOptions::new().create(true).append(true).open(folder.join("servidor.log"));
        let size = file.as_ref().ok().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
        Self { folder: folder.to_path_buf(), file: file.ok(), size, last: VecDeque::new(), next: 1, seen: HashMap::new() }
    }

    /// Something that happens to the server.
    pub fn event(&mut self, line: &str) {
        self.adds(line, true);
    }

    /// What the engine says, which may come back again and again.
    pub fn write(&mut self, line: &str) {
        if self.seen.len() > DIFFERENT {
            self.seen.clear();
        }
        let times = self.seen.entry(mark(line)).or_default();
        *times = times.saturating_add(1);
        let line = match *times {
            n if n <= WHOLE => line.to_string(),
            n if n.is_power_of_two() => format!("{line} [{n} veces]"),
            _ => return,
        };
        self.adds(&line, false);
    }

    fn adds(&mut self, line: &str, event: bool) {
        let line = format!("{} {line}", jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S"));
        if self.size > LARGE {
            self.turn();
        }
        if let Some(f) = &mut self.file {
            self.size += line.len() as u64 + 1;
            let _ = f.write_all(line.as_bytes()).and_then(|()| f.write_all(b"\n"));
        }
        self.last.push_back(Entry { number: self.next, event, text: line });
        self.next += 1;
        if self.last.len() > AT_HAND {
            // What happened is kept longer than what the engine says.
            let engine = self.last.iter().take(AT_HAND / 2).position(|e| !e.event).unwrap_or(0);
            self.last.remove(engine);
        }
    }

    fn turn(&mut self) {
        self.file = None;
        let name = |n: u32| self.folder.join(if n == 0 { "servidor.log".to_string() } else { format!("servidor-{n}.log") });
        for n in (0..FILES - 1).rev() {
            let _ = std::fs::rename(name(n), name(n + 1));
        }
        self.file = File::create(name(0)).ok();
        self.size = 0;
    }

    /// What was said after number `after`.
    pub fn since(&self, after: u64) -> impl Iterator<Item = &Entry> {
        // One who asks for what is still to come is of another run.
        let after = if after >= self.next { 0 } else { after };
        self.last.iter().filter(move |e| e.number > after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_does_not_grow_for_ever() {
        let folder = std::env::temp_dir().join(format!("diario-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut j = Journal::open(&folder);
        for _ in 0..100 {
            j.write("siempre lo mismo");
        }
        // Eight whole, and at 16, 32 and 64.
        assert_eq!(j.since(0).count(), 11);
        assert_eq!(j.since(9).count(), 2);
        assert_eq!(j.since(5000).count(), 11);
        j.size = LARGE + 1;
        (0..1000).for_each(|n| j.write(&format!("linea {n}")));
        assert_eq!(j.last.len(), AT_HAND);
        assert!(folder.join("servidor-1.log").is_file());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
