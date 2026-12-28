//! The trace a bullet leaves (`IsoBulletTracerEffects`): a thin path, a
//! trail and the bullet itself, from the muzzle to where it hits.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

/// One of the three lines: its colour, its length and how thick it is where
/// it begins and where it ends.
#[derive(Clone, Copy, Debug)]
struct Stroke {
    rgba: [f32; 4],
    long: f32,
    thickness: [f32; 2],
}

/// How the bullets of a kind of ammunition look
/// (`media/effects/bullet_tracer_effect_<ammo>.txt`).
#[derive(Clone, Copy, Debug)]
pub(super) struct Look {
    bullet: Stroke,
    trail: Stroke,
    path: Stroke,
    /// What the bullet loses each frame when it arrives.
    fade: f32,
    /// How much of the path is gone when it arrives.
    path_fade: f32,
    /// Squares in two hundred thirtieths of a second.
    speed: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            bullet: Stroke { rgba: [1.0, 0.84, 0.53, 0.81], long: 0.2475, thickness: [0.8982, 0.9481] },
            trail: Stroke { rgba: [1.0, 0.84, 0.61, 0.36], long: 0.8982, thickness: [0.0499, 1.1477] },
            path: Stroke { rgba: [1.0, 1.0, 1.0, 0.44], long: 0.0, thickness: [0.01, 0.55] },
            fade: 0.06,
            path_fade: 0.86,
            speed: 3106.717,
        }
    }
}

impl Look {
    /// The defaults with what the file says.
    pub(super) fn read(text: &str) -> Look {
        let mut look = Look::default();
        for line in text.lines() {
            let Some((name, value)) = line.split_once('=') else { continue };
            let Ok(value) = value.trim().parse::<f32>() else { continue };
            let name = name.trim();
            match name {
                "ProjectileFadeRate" => look.fade = value,
                "ProjectilePathFadeRate" => look.path_fade = value,
                "ProjectileSpeed" => look.speed = value,
                _ => {
                    let (stroke, what) = if let Some(rest) = name.strip_prefix("ProjectileTrail") {
                        (&mut look.trail, rest)
                    } else if let Some(rest) = name.strip_prefix("ProjectilePath") {
                        (&mut look.path, rest)
                    } else if let Some(rest) = name.strip_prefix("Projectile") {
                        (&mut look.bullet, rest)
                    } else {
                        continue;
                    };
                    match what {
                        "Red" => stroke.rgba[0] = value,
                        "Green" => stroke.rgba[1] = value,
                        "Blue" => stroke.rgba[2] = value,
                        "Alpha" => stroke.rgba[3] = value,
                        "Length" => stroke.long = value,
                        "StartThickness" => stroke.thickness[0] = value,
                        "EndThickness" => stroke.thickness[1] = value,
                        _ => {}
                    }
                }
            }
        }
        look
    }
}

thread_local! {
    static LOOKS: RefCell<HashMap<String, Rc<Look>>> = RefCell::new(HashMap::new());
}

/// The look of the bullets of `ammo` (`base:bullets_9mm`), read once.
pub(super) fn look_of(game: &Path, ammo: &str) -> (Rc<Look>, bool) {
    let shell = ammo == "base:shotgun_shells";
    let look = LOOKS.with(|l| {
        l.borrow_mut()
            .entry(ammo.to_string())
            .or_insert_with(|| {
                let name = ammo.replace(['.', ':'], "_");
                let file = game.join("media/effects").join(format!("bullet_tracer_effect_{name}.txt"));
                Rc::new(std::fs::read_to_string(file).map(|t| Look::read(&t)).unwrap_or_default())
            })
            .clone()
    });
    (look, shell)
}

/// A line to draw.
pub(super) struct Line {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub rgba: [f32; 4],
    pub thickness: [f32; 2],
}

/// A bullet that got somewhere.
#[derive(Debug, PartialEq)]
pub(super) struct Hit {
    pub square: (i32, i32, i32),
    pub at: [f32; 3],
    pub shell: bool,
}

pub(super) struct Tracer {
    look: Rc<Look>,
    shell: bool,
    from: [f32; 3],
    way: [f32; 3],
    /// From the muzzle to the end.
    range: f32,
    /// In thirtieths of a second.
    age: f32,
    /// The bullet's alpha.
    shine: f32,
    /// The square it hits, until it does.
    square: Option<(i32, i32, i32)>,
    first: bool,
}

impl Tracer {
    pub(super) fn new((look, shell): (Rc<Look>, bool), from: [f32; 3], to: [f32; 3], square: Option<(i32, i32, i32)>) -> Self {
        let way = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let range = way.iter().map(|w| w * w).sum::<f32>().sqrt();
        let way = if range > 0.0 { way.map(|w| w / range) } else { [0.0; 3] };
        let shine = look.bullet.rgba[3];
        Tracer { look, shell, from, way, range, age: 0.0, shine, square, first: true }
    }

    fn along(&self, d: f32) -> [f32; 3] {
        [0, 1, 2].map(|i| self.from[i] + self.way[i] * d)
    }

    fn gone(&self) -> f32 {
        self.age * self.look.speed / 200.0
    }

    /// One frame of `m` thirtieths of a second; false when it is over. The
    /// first one shows it where it starts.
    pub(super) fn go(&mut self, m: f32) -> bool {
        if std::mem::take(&mut self.first) {
            return true;
        }
        self.age += m;
        if self.closes() {
            self.shine -= self.look.bullet.rgba[3] * self.look.fade;
        }
        self.gone() < self.range - self.look.bullet.long || self.square.is_some()
    }

    /// Whether the bullet is about to arrive.
    fn closes(&self) -> bool {
        self.gone() > self.range - self.look.bullet.long / self.look.fade.max(1.0e-3)
    }

    /// Where it hit, once.
    pub(super) fn lands(&mut self) -> Option<Hit> {
        if self.first || !self.closes() {
            return None;
        }
        let at = self.along(self.gone().min(self.range));
        self.square.take().map(|square| Hit { square, at, shell: self.shell })
    }

    pub(super) fn lines(&self) -> Vec<Line> {
        let look = &self.look;
        let gone = self.gone();
        let part = if gone < self.range { (gone / self.range).clamp(0.0, 1.0) } else { 1.0 };
        let line = |stroke: &Stroke, from: f32, to: f32, alpha: f32| Line {
            from: self.along(from),
            to: self.along(to),
            rgba: [stroke.rgba[0], stroke.rgba[1], stroke.rgba[2], alpha.max(0.0)],
            thickness: stroke.thickness,
        };
        let mut lines = vec![line(&look.path, 0.0, gone.min(self.range), look.path.rgba[3] * (1.0 - part * look.path_fade))];
        if gone <= self.range {
            if gone > look.trail.long {
                lines.push(line(&look.trail, gone - look.trail.long, gone, look.trail.rgba[3] * (1.0 - part)));
            }
            lines.push(line(&look.bullet, gone, gone + look.bullet.long, self.shine));
        }
        lines
    }
}
