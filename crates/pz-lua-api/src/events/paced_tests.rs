use super::*;
use std::time::Duration;
use pz_kahlua::{compiler, stdlib};

/// What each file does on every frame, and the thread that runs it.
struct Mods {
    thread: Thread,
    events: EventManager,
}

impl Mods {
    fn new(files: &[(&str, &str)]) -> Self {
        let env = TableRef::new();
        let mut thread = Thread::new(env.clone());
        stdlib::install(&mut thread, None).unwrap();
        env.set_str("press", Value::Native(NativeFunction::new("press", |_| {
            frame_by_frame();
            Ok(0)
        })));
        env.set_str("clock", Value::Native(NativeFunction::new("clock", |c| {
            let now = crate::bind_climate::shared_game_time().borrow().fps_multiplier;
            Ok(c.push(f64::from(now)))
        })));
        let events = EventManager::register(&env, "Events", &["OnTick", "OnPlayerUpdate", "EveryOneMinute"]);
        for (file, source) in files {
            let p = compiler::compile(source, Some("a.lua"), Some("a.lua"), Some(file)).unwrap();
            let chunk = Value::Closure(LuaClosure::new(Rc::new(p), env.clone()));
            thread.pcall(&chunk, &[]).unwrap();
        }
        Mods { thread, events }
    }

    fn frame(&mut self, ms: f64, number: f64) {
        self.events.new_frame(ms, false);
        self.events.trigger(&mut self.thread, "OnTick", &[Value::Num(number)]);
    }

    fn num(&self, name: &str) -> f64 {
        self.thread.globals().get_str(name).as_num().unwrap_or(0.0)
    }
}

const GAME: (&str, &str) = ("/game/media/lua/client/a.lua", "Events.OnTick.Add(function() game = (game or 0) + 1 end)");
const COUNTS: (&str, &str) = (
    "/x/mods/one/media/lua/client/b.lua",
    "time = 0; Events.OnTick.Add(function(n) mod = (mod or 0) + 1; last = n; time = time + clock() end)",
);
const PRESSES: (&str, &str) = ("/x/mods/two/media/lua/client/c.lua", "Events.OnTick.Add(function() press(); keys = (keys or 0) + 1 end)");

#[test]
fn a_mod_goes_at_sixty_and_loses_no_time() {
    crate::bind_climate::shared_game_time().borrow_mut().fps_multiplier = 0.25;
    let mut mods = Mods::new(&[GAME, COUNTS, PRESSES]);
    // Two seconds at 240 pictures a second.
    for i in 0..480 {
        mods.frame(1000.0 / 240.0, f64::from(i));
    }
    // The game's own and the one that asks for a key: on all of them.
    assert_eq!((mods.num("game"), mods.num("keys")), (480.0, 480.0));
    let calls = mods.num("mod");
    assert!((115.0..=130.0).contains(&calls), "{calls}");
    assert_eq!(mods.num("last"), calls);
    // The time it was told adds up to the whole.
    assert!((mods.num("time") - 480.0 * 0.25).abs() <= 1.0, "{}", mods.num("time"));
    // And the clock of the others was left as it was.
    assert_eq!(crate::bind_climate::shared_game_time().borrow().fps_multiplier, 0.25);
}

#[test]
fn with_long_frames_nobody_waits() {
    let mut mods = Mods::new(&[GAME, COUNTS]);
    for i in 0..60 {
        mods.frame(16.6, f64::from(i));
    }
    assert_eq!((mods.num("game"), mods.num("mod")), (60.0, 60.0));
}

#[test]
fn one_that_takes_itself_out_is_not_called_again() {
    let once = (
        "/x/mods/one/media/lua/client/b.lua",
        "local function f() calls = (calls or 0) + 1; Events.OnTick.Remove(f) end Events.OnTick.Add(f)",
    );
    let mut mods = Mods::new(&[once, GAME]);
    for i in 0..60 {
        mods.frame(4.0, f64::from(i));
    }
    assert_eq!((mods.num("calls"), mods.num("game")), (1.0, 60.0));
}

#[test]
fn those_of_the_minute_come_one_after_the_other() {
    let adds = |n: &str| format!("Events.EveryOneMinute.Add(function() list = (list or '') .. '{n}' end)");
    let (a, b, c) = (adds("a"), adds("b"), adds("c"));
    let mut mods = Mods::new(&[("/x/mods/one/a.lua", &a), ("/game/b.lua", &b), ("/x/mods/two/c.lua", &c)]);
    let list = |m: &Mods| m.thread.globals().get_str("list").as_str().map(|s| s.to_string());
    mods.frame(4.0, 0.0);
    mods.events.trigger(&mut mods.thread, "EveryOneMinute", &[]);
    // The game's own, at its time; those of the mods, one each frame.
    assert_eq!(list(&mods).as_deref(), Some("b"));
    mods.events.call_later(&mut mods.thread, Duration::ZERO);
    assert_eq!(list(&mods).as_deref(), Some("ba"));
    // The next minute does not leave anybody out.
    mods.events.trigger(&mut mods.thread, "EveryOneMinute", &[]);
    assert_eq!(list(&mods).as_deref(), Some("bacb"));
    mods.events.call_later(&mut mods.thread, Duration::from_secs(1));
    assert_eq!(list(&mods).as_deref(), Some("bacbac"));
}
