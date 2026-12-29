//! How far something long has come: the start of the game, or a world being
//! loaded. Whoever does it says where it is ([`step`]) and the loading
//! screen, on its own thread, asks how much of it is done ([`done`]).
//!
//! What each part takes is what it took the last time on this computer, so
//! the bar moves at an even pace and not in jumps.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use super::lock;

/// The parts of something, in order, and what each took, in milliseconds.
type Parts = Vec<(String, f32)>;

#[derive(Default)]
struct Progress {
    file: Option<PathBuf>,
    /// By name, what each took the last time.
    known: HashMap<String, Parts>,
    now: Option<Now>,
}

struct Now {
    name: &'static str,
    parts: Parts,
    since: Instant,
    /// Milliseconds of the last time that are behind.
    behind: f32,
    /// What the part it is in took then.
    part: f32,
    told: f32,
}

static PROGRESS: Mutex<Option<Progress>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Progress) -> R) -> R {
    f(lock(&PROGRESS).get_or_insert_with(Progress::default))
}

/// Keeps what things take in `file`, and starts from what is there.
pub fn remember(file: &Path) {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    with(|p| {
        p.file = Some(file.to_path_buf());
        for line in text.lines() {
            let mut words = line.split('\t');
            if let (Some(name), Some(part), Some(Ok(ms))) = (words.next(), words.next(), words.next().map(str::parse::<f32>)) {
                if ms.is_finite() && ms >= 0.0 {
                    p.known.entry(name.to_string()).or_default().push((part.to_string(), ms));
                }
            }
        }
    });
}

/// `name` begins. `usual`: its parts and what they take, for the first time.
pub fn begin(name: &'static str, usual: &[(&str, f32)]) {
    with(|p| {
        p.known.entry(name.to_string()).or_insert_with(|| usual.iter().map(|(n, ms)| (n.to_string(), *ms)).collect());
        p.now = Some(Now { name, parts: Vec::new(), since: Instant::now(), behind: 0.0, part: 0.0, told: 0.0 });
    });
}

impl Now {
    fn close(&mut self) {
        let took = self.since.elapsed().as_secs_f32() * 1000.0;
        if let Some(last) = self.parts.last_mut() {
            last.1 = took;
        }
        self.since = Instant::now();
    }

    fn done(&mut self, known: &Parts) -> f32 {
        let all: f32 = known.iter().map(|(_, ms)| ms).sum();
        let within = part_done(self.since.elapsed().as_secs_f32() * 1000.0, self.part);
        if all > 0.0 {
            // It never goes back, and it is whole only at the end.
            self.told = self.told.max(((self.behind + within) / all).min(0.995));
        }
        self.told
    }
}

/// How much of a part that took `usual` is done after `ms`: as much as the
/// time says, and slower and slower if it takes longer than then.
fn part_done(ms: f32, usual: f32) -> f32 {
    let even = usual * 0.8;
    if ms <= even || usual <= 0.0 {
        ms.min(even)
    } else {
        usual - (usual - even) * (-(ms - even) / usual).exp()
    }
}

/// What was being done is finished, and `part` begins.
pub fn step(part: &'static str) {
    with(|p| {
        let Some(now) = &mut p.now else { return };
        now.close();
        now.parts.push((part.to_string(), 0.0));
        let known = &p.known[now.name];
        if let Some(i) = known.iter().position(|(n, _)| n == part) {
            now.behind = known[..i].iter().map(|(_, ms)| ms).sum();
            now.part = known[i].1;
        }
    });
}

/// It is over; what it took is for the next time.
pub fn end() {
    let write = with(|p| {
        let mut now = p.now.take()?;
        now.close();
        let took: Vec<String> = now.parts.iter().map(|(n, ms)| format!("{n} {ms:.0}")).collect();
        println!("[{}] {:.0} ms: {}", now.name, now.parts.iter().map(|(_, ms)| ms).sum::<f32>(), took.join(", "));
        p.known.insert(now.name.to_string(), now.parts);
        let mut names: Vec<_> = p.known.iter().collect();
        names.sort_by_key(|(n, _)| *n);
        let lines = names.into_iter().flat_map(|(name, parts)| parts.iter().map(move |(part, ms)| format!("{name}\t{part}\t{ms:.0}\n")));
        Some((p.file.clone()?, lines.collect::<String>()))
    });
    if let Some((file, text)) = write {
        // Without it the bar is only less even.
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, text);
    }
}

/// How much is done, of 1; nothing when nothing is being done.
pub fn done() -> Option<f32> {
    with(|p| {
        let Progress { known, now, .. } = p;
        let now = now.as_mut()?;
        Some(now.done(&known[now.name]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_goes_with_what_things_took() {
        let file = std::env::temp_dir().join(format!("pz-progress-{}.txt", std::process::id()));
        std::fs::write(&file, "mundo\ta\t100\nmundo\tb\t300\nrota\n").unwrap();
        remember(&file);
        assert_eq!(done(), None);
        step("nobody listens");
        begin("mundo", &[("a", 1.0)]);
        step("a");
        assert!(done().unwrap() < 0.25);
        step("b");
        let half = done().unwrap();
        assert!((0.25..0.6).contains(&half), "{half}");
        // One that nobody knew takes no place.
        step("c");
        assert!(done().unwrap() >= half);
        end();
        assert_eq!(done(), None);
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.lines().map(|l| l.split('\t').nth(1).unwrap()).collect::<String>(), "abc");
        std::fs::remove_file(&file).unwrap();

        assert_eq!(part_done(50.0, 100.0), 50.0);
        assert!((80.0..100.0).contains(&part_done(100.0, 100.0)) && part_done(1e6, 100.0) <= 100.0);
        assert_eq!(part_done(10.0, 0.0), 0.0);
    }
}
