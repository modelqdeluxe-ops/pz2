use super::ranch::{choose, herds, odds};
use super::vermin::Quarter;
use super::*;
use pz_kahlua::TableRef;

fn table(rows: &[(&str, &[(&str, Value)])]) -> Value {
    let types = TableRef::new();
    for (name, row) in rows {
        let line = TableRef::new();
        line.set_str("type", Value::str(name));
        for (key, v) in *row {
            line.set_str(key, v.clone());
        }
        types.set_str(name, Value::Table(line));
    }
    Value::Table(types)
}

#[test]
fn a_farm_gets_what_its_zone_says_and_any_herd_if_it_says_nothing() {
    let several = TableRef::new();
    several.set_str("1", Value::str("hen"));
    let types = table(&[
        ("cow", &[("chance", Value::from(10)), ("femaleType", Value::str("cow"))]),
        ("hen", &[("chance", Value::from(30)), ("femaleType", Value::str("hen"))]),
        ("some", &[("chance", Value::from(5)), ("possibleDef", Value::Table(several))]),
    ]);
    let herds = herds(&types);
    assert_eq!(herds.len(), 3);
    let mut last = |n: i32| n - 1;
    assert_eq!(choose(&herds, "cow", &mut last).unwrap().kind, "cow");
    // The one that is a choice of others is one of them.
    assert_eq!(choose(&herds, "some", &mut last).unwrap().kind, "hen");
    assert!(choose(&herds, "llama", &mut last).is_none());
    assert_eq!(choose(&herds, "", &mut |_| 0).unwrap().kind, "cow");
    assert_eq!(choose(&herds, "", &mut |_| 25).unwrap().kind, "hen");
}

#[test]
fn the_sandbox_says_how_many_farms_have_animals() {
    assert_eq!([1, 2, 3, 4, 5, 6, 7].map(odds), [0, 7, 6, 20, 55, 85, 120]);
}

#[test]
fn vermin_go_where_it_is_poor_and_below() {
    let plain = Quarter::default();
    assert_eq!((plain.odds(), plain.most(5), plain.most(50), plain.most(90)), (400, 1, 5, 7));
    assert_eq!(Quarter { poor: true, below: true, ..plain }.odds(), 100);
    assert_eq!(Quarter { rich: true, ..plain }.odds(), 800);
    assert_eq!(Quarter { poor: true, ..plain }.most(20), 4);
}

#[test]
fn there_is_more_to_see_where_there_were_more() {
    let mut often = |_: i32| 1;
    let mut never = |n: i32| n - 1;
    assert_eq!(intensity(200, false, 4, &mut |_| 0), 0.0);
    assert_eq!(intensity(0, false, 4, &mut never), 0.06);
    let (few, many) = (intensity(60, false, 4, &mut never), intensity(60, false, 1, &mut never));
    assert!(few < many, "{few} {many}");
    // A one in a thousand roll fills the place, but not where there are none.
    assert_eq!(intensity(200, false, 4, &mut often), 12.0);
    assert_eq!(intensity(200, false, 6, &mut often), 0.06);
}

#[test]
fn an_empty_map_gets_nothing_and_says_nothing() {
    let mut t = Thread::new(TableRef::new());
    pz_kahlua::stdlib::install(&mut t, None).unwrap();
    arrives(&mut t, (3, 4), true);
}
