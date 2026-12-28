use super::tracer::{Look, Tracer};
use super::*;

fn bit(speed: [f32; 3]) -> Bit {
    Bit { at: [10.5, 10.5, 0.3], speed, age: 0.0, unseen: false, kind: GibletKind::A }
}

#[test]
fn a_bit_falls_to_the_floor_and_rests() {
    let mut b = bit([0.3, -0.2, 0.0]);
    let mut frames = 0;
    while !b.rests() {
        fly(&mut b, 0.5, &|_, _| false, &|_| true);
        frames += 1;
        assert!(frames < 2000, "{:?} {:?}", b.at, b.speed);
        assert!(b.at[2] >= 0.0);
    }
    assert!(b.at[0] > 10.9 && b.at[1] < 10.3, "{:?}", b.at);
}

#[test]
fn a_wall_sends_it_back() {
    let mut b = bit([0.5, 0.0, 0.0]);
    for _ in 0..200 {
        fly(&mut b, 1.0, &|_, step| step == (1, 0), &|_| true);
        assert!(b.at[0] < 11.0, "{:?}", b.at);
    }
}

#[test]
fn without_floor_it_goes_down() {
    let mut b = bit([0.0, 0.0, 0.0]);
    for _ in 0..200 {
        fly(&mut b, 1.0, &|_, _| false, &|at| at.2 < 0);
    }
    assert!(b.at[2] < 0.0 && b.at[2] >= -1.0, "{:?}", b.at);
}

#[test]
fn a_bullet_goes_from_the_muzzle_to_the_wall_and_hits_once() {
    let look = (Rc::new(Look::default()), false);
    let mut t = Tracer::new(look, [0.0, 0.0, 0.5], [30.0, 0.0, 0.5], Some((30, 0, 0)));
    let mut hits = Vec::new();
    let mut frames = 0;
    let mut far = 0.0f32;
    loop {
        for l in t.lines() {
            far = far.max(l.to[0]);
            assert!(l.rgba[3] >= 0.0 && l.to[1] == 0.0);
        }
        let on = t.go(0.5);
        hits.extend(t.lands());
        if !on {
            break;
        }
        frames += 1;
        assert!(frames < 100);
    }
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].square, (30, 0, 0));
    assert!(far > 20.0, "{far}");
}

#[test]
fn a_shot_at_arms_length_still_hits() {
    let mut t = Tracer::new((Rc::new(Look::default()), true), [0.0; 3], [0.1, 0.0, 0.0], Some((0, 0, 0)));
    let mut hits = 0;
    while t.go(0.5) {
        hits += t.lands().iter().count();
    }
    hits += t.lands().iter().count();
    assert_eq!(hits, 1);
}

#[test]
fn the_file_changes_the_look() {
    let look = Look::read("Version=1\n# 1.0\nProjectileRed=0.5\nProjectileTrailLength=2.5\nProjectilePathAlpha=0.1\nProjectileSpeed=100\n");
    let t = Tracer::new((Rc::new(look), false), [0.0; 3], [10.0, 0.0, 0.0], None);
    let lines = t.lines();
    assert_eq!(lines[0].rgba[3], 0.1);
    assert_eq!(lines.last().unwrap().rgba[0], 0.5);
}
