//! The streets of a map (`streets.xml`): their names and the line each
//! follows, and where along it a name fits.

use quick_xml::events::Event;
use quick_xml::Reader;

/// A street: its middle line in squares, how wide it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Street {
    pub name: String,
    pub width: f32,
    pub points: Vec<(f32, f32)>,
    /// The box around the points: least x and y, most x and y.
    pub bounds: [f32; 4],
}

impl Street {
    fn new(name: String, width: f32, points: Vec<(f32, f32)>) -> Self {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for &(x, y) in &points {
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        Street { name, width, points, bounds: b }
    }

    /// Some of it may be within `view` (least x and y, most x and y).
    pub fn may_show(&self, view: [f32; 4]) -> bool {
        let b = self.bounds;
        b[0] <= view[2] && b[2] >= view[0] && b[1] <= view[3] && b[3] >= view[1]
    }
}

/// Reads a `streets.xml`.
pub fn read(xml: &str) -> Result<Vec<Street>, quick_xml::Error> {
    let mut reader = Reader::from_str(xml);
    let mut streets = Vec::new();
    let mut open: Option<(String, f32, Vec<(f32, f32)>)> = None;
    loop {
        match reader.read_event()? {
            Event::Start(e) | Event::Empty(e) => {
                let attr = |name: &str| {
                    e.attributes()
                        .flatten()
                        .find(|a| a.key.as_ref() == name.as_bytes())
                        .and_then(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
                };
                let number = |name: &str| attr(name).and_then(|v| v.trim().parse::<f32>().ok());
                match e.name().as_ref() {
                    b"street" => {
                        open = Some((attr("name").unwrap_or_default(), number("width").unwrap_or(5.0), Vec::new()));
                    }
                    b"point" => {
                        if let (Some((_, _, points)), Some(x), Some(y)) = (open.as_mut(), number("x"), number("y")) {
                            points.push((x, y));
                        }
                    }
                    _ => {}
                }
            }
            Event::End(e) if e.name().as_ref() == b"street" => {
                if let Some((name, width, points)) = open.take().filter(|s| s.2.len() > 1 && !s.0.is_empty()) {
                    streets.push(Street::new(name, width, points));
                }
            }
            Event::Eof => return Ok(streets),
            _ => {}
        }
    }
}

/// Where a name goes: along the street from some point of it, in the
/// direction it reads.
#[derive(Clone, Debug)]
pub struct Path {
    line: Vec<(f32, f32)>,
    from: f32,
}

impl Path {
    /// The point `far` pixels into the name and the way the street goes
    /// there (of length 1).
    pub fn at(&self, far: f32) -> ((f32, f32), (f32, f32)) {
        point_on(&self.line, self.from + far)
    }

    /// The other way, for a name `long` pixels long.
    fn turned(&self, long: f32) -> Path {
        let mut line = self.line.clone();
        line.reverse();
        Path { from: length(&line) - self.from - long, line }
    }
}

fn length(line: &[(f32, f32)]) -> f32 {
    line.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum()
}

/// The point `far` pixels along the line and the way it goes there. Before
/// its start and past its end it goes on straight.
fn point_on(line: &[(f32, f32)], far: f32) -> ((f32, f32), (f32, f32)) {
    let mut left = far;
    let mut on = (line.first().copied().unwrap_or_default(), (1.0, 0.0));
    for w in line.windows(2) {
        let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        let len = dx.hypot(dy);
        if len <= 0.0 {
            continue;
        }
        let way = (dx / len, dy / len);
        on = ((w[0].0 + way.0 * left, w[0].1 + way.1 * left), way);
        if left <= len {
            break;
        }
        left -= len;
    }
    on
}

/// The street names written on a window so far.
pub struct Names {
    window: (f32, f32),
    /// Circles over what is written.
    taken: Vec<(f32, f32, f32)>,
}

/// Least room between a name and the next on the same street, in pixels.
const APART: f32 = 200.0;

impl Names {
    pub fn new(width: f32, height: f32) -> Self {
        Names { window: (width, height), taken: Vec::new() }
    }

    /// The places for a name `long` pixels long on a street drawn through
    /// `line`: in its middle, in the middle of each half, and so on while
    /// they are far enough apart. `half` is half the height of the letters.
    pub fn places(&mut self, line: Vec<(f32, f32)>, long: f32, half: f32) -> Vec<Path> {
        let total = length(&line);
        let mut places = Vec::new();
        if long > 0.0 && half > 0.0 && long <= total {
            self.halve(&line, (0.0, total), long, half, &mut places);
        }
        places
    }

    fn halve(&mut self, line: &[(f32, f32)], (from, to): (f32, f32), long: f32, half: f32, places: &mut Vec<Path>) {
        let middle = (from + to) / 2.0;
        let (x, y) = point_on(line, middle).0;
        let r = long / 2.0;
        let seen = x - r < self.window.0 && x + r > 0.0 && y - r < self.window.1 && y + r > 0.0;
        let mut there = false;
        if seen {
            let path = Path { line: line.to_vec(), from: middle - r };
            if self.take(&path, long, half) {
                there = true;
                places.push(upright(path, long));
            }
        }
        // A name that found its place taken leaves its room to the next.
        let kept = if seen && !there { 0.0 } else { r };
        if middle - kept >= (from + middle) / 2.0 + r + APART {
            self.halve(line, (from, middle), long, half, places);
            self.halve(line, (middle, to), long, half, places);
        }
    }

    /// Takes the ground under a name if no other is on it.
    fn take(&mut self, path: &Path, long: f32, half: f32) -> bool {
        let n = (long / half).ceil().clamp(1.0, 200.0) as usize;
        let mine: Vec<_> = (0..=n)
            .map(|i| {
                let (x, y) = path.at(long * i as f32 / n as f32).0;
                (x, y, half)
            })
            .collect();
        let hits = |a: &(f32, f32, f32)| self.taken.iter().any(|b| (a.0 - b.0).hypot(a.1 - b.1) < a.2 + b.2);
        if mine.iter().any(hits) {
            return false;
        }
        self.taken.extend(mine);
        true
    }
}

/// The way along the street with fewer letters upside down. Straight up is
/// one of those: names read downwards.
fn upright(path: Path, long: f32) -> Path {
    const LETTERS: i32 = 12;
    let over = |p: &Path| {
        (0..LETTERS)
            .filter(|i| {
                let way = p.at(long * (*i as f32 + 0.5) / LETTERS as f32).1;
                way.0 < -1.0e-3 || way.0 <= 1.0e-3 && way.1 < 0.0
            })
            .count()
    };
    let turned = path.turned(long);
    if over(&turned) < over(&path) { turned } else { path }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = r#"<streets version="1">
        <street name="Oak &amp; Elm" width="8"><points><point x="10" y="20"/><point x="110.5" y="20"/></points></street>
        <street name="Dot" width="5"><points><point x="1" y="1"/></points></street>
        <street name="Main St"><points><point x="0" y="50"/><point x="0" y="0"/></points></street>
    </streets>"#;

    #[test]
    fn reads_the_streets_with_a_line() {
        let s = read(TWO).unwrap();
        assert_eq!(s.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Oak & Elm", "Main St"]);
        assert_eq!(s[0].width, 8.0);
        assert_eq!(s[0].bounds, [10.0, 20.0, 110.5, 20.0]);
        assert!(s[0].may_show([100.0, 0.0, 200.0, 40.0]) && !s[0].may_show([111.0, 0.0, 200.0, 40.0]));
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn names_go_where_they_fit_and_read_left_to_right_or_downwards() {
        let mut n = Names::new(2000.0, 2000.0);
        assert!(n.places(vec![(0.0, 0.0), (30.0, 0.0)], 40.0, 5.0).is_empty());
        let back = n.places(vec![(100.0, 0.0), (0.0, 0.0)], 40.0, 5.0);
        assert_eq!(back.len(), 1);
        assert!(near(back[0].at(0.0).0, (30.0, 0.0)) && near(back[0].at(40.0).0, (70.0, 0.0)));
        let up = n.places(vec![(500.0, 100.0), (500.0, 0.0)], 40.0, 5.0);
        assert!(near(up[0].at(0.0).0, (500.0, 30.0)) && near(up[0].at(0.0).1, (0.0, 1.0)));
        // Again and again along a long one.
        assert_eq!(n.places(vec![(0.0, 900.0), (1000.0, 900.0)], 40.0, 5.0).len(), 3);
    }

    #[test]
    fn a_name_bends_with_its_street_and_does_not_cross_another() {
        let mut n = Names::new(500.0, 500.0);
        let bent = n.places(vec![(100.0, 100.0), (150.0, 100.0), (150.0, 150.0)], 60.0, 5.0);
        assert!(near(bent[0].at(10.0).1, (1.0, 0.0)) && near(bent[0].at(50.0).1, (0.0, 1.0)));
        assert!(near(bent[0].at(50.0).0, (150.0, 120.0)));
        assert!(n.places(vec![(120.0, 110.0), (180.0, 110.0)], 50.0, 5.0).is_empty());
        // Out of the window nothing is written.
        assert!(n.places(vec![(900.0, 0.0), (900.0, 100.0)], 50.0, 5.0).is_empty());
    }
}
