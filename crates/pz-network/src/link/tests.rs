use super::*;
use std::time::Instant;

fn here(t: &Table) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], t.port()))
}

/// Waits for `f` to have what it is after.
fn wait<R>(mut f: impl FnMut() -> Option<R>) -> R {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(r) = f() {
            return r;
        }
        assert!(Instant::now() < end, "nothing came");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn joined(t: &Table, s: &Seat) -> PeerId {
    wait(|| s.news().into_iter().find(|e| matches!(e, SeatEvent::Joined)));
    wait(|| t.news().into_iter().find_map(|e| if let HostEvent::Joined(p, _) = e { Some(p) } else { None }))
}

/// Short messages get through while a long one is on its way, and all of
/// them arrive whole and in order.
#[test]
fn both_ends_talk_while_a_map_travels() {
    let table = Table::open(0, b"clave", 3).unwrap();
    let seat = Seat::take(here(&table), b"clave").unwrap();
    let who = joined(&table, &seat);
    let map: Vec<u8> = (0..700_000u32).map(|i| (i * 7 + i / 255) as u8).collect();
    table.send(who, Way::Long, map.clone());
    for i in 0..50u8 {
        table.send(who, Way::Sure, vec![1, i]);
    }
    let (mut told, mut whole, mut first) = (Vec::new(), None, None);
    wait(|| {
        for e in seat.news() {
            if let SeatEvent::Message(m) = e {
                first.get_or_insert(m.len());
                if m.len() == 2 { told.push(m[1]) } else { whole = Some(m) }
            }
        }
        (told.len() == 50 && whole.is_some()).then_some(())
    });
    assert_eq!(told, (0..50).collect::<Vec<u8>>());
    assert_eq!(first, Some(2), "the short ones do not wait for the map");
    assert!(whole == Some(map));
    seat.send(Way::Now, b"aqui".to_vec());
    assert_eq!(wait(|| table.news().pop()), HostEvent::Message(who, b"aqui".to_vec()));
    drop(seat);
    assert_eq!(wait(|| table.news().pop()), HostEvent::Left(who, true));
}

#[test]
fn a_wrong_password_and_a_full_game_are_told() {
    let table = Table::open(0, b"clave", 1).unwrap();
    let bad = Seat::take(here(&table), b"otra").unwrap();
    assert!(matches!(wait(|| bad.news().pop()), SeatEvent::Failed(ConnectError::InvalidPassword)));
    let seat = Seat::take(here(&table), b"clave").unwrap();
    joined(&table, &seat);
    let late = Seat::take(here(&table), b"clave").unwrap();
    assert!(matches!(wait(|| late.news().pop()), SeatEvent::Failed(ConnectError::Refused(_))));
    // The place is free again once the first one leaves.
    drop(seat);
    wait(|| table.news().into_iter().find(|e| matches!(e, HostEvent::Left(..))));
    let again = Seat::take(here(&table), b"clave").unwrap();
    joined(&table, &again);
}

/// Who is told to go knows it.
#[test]
fn one_who_is_dismissed_leaves() {
    let table = Table::open(0, b"", 2).unwrap();
    let seat = Seat::take(here(&table), b"").unwrap();
    let who = joined(&table, &seat);
    table.dismiss(who);
    assert!(matches!(wait(|| seat.news().pop()), SeatEvent::Left(true)));
}
