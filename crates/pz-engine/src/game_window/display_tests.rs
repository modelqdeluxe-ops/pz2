//! What the launcher sets goes over the game's options, and nothing else.
use super::Display;
use pz_core::core::Core;

/// The full view is one for the whole program: the other tests go without it.
fn choices() -> Display {
    assert!(Display::default().full_view, "a game shows everything around unless told otherwise");
    Display { full_view: false, ..Default::default() }
}

#[test]
fn the_launcher_choices_replace_the_options() {
    let mut core = Core::new();
    let before = (core.get_screen_width(), core.get_option_v_sync(), core.performance.clone());
    choices().apply(&mut core);
    assert_eq!((core.get_screen_width(), core.get_option_v_sync(), core.performance.clone()), before);

    let display = Display { size: Some((1920, 1080)), vsync: Some(true), max_fps: Some(144), ..choices() };
    display.apply(&mut core);
    assert_eq!((core.get_screen_width(), core.get_screen_height()), (1920, 1080));
    assert!(core.get_option_v_sync());
    assert_eq!((core.performance.lock_fps, core.performance.uncapped_fps), (144, false));

    Display { max_fps: Some(0), ..choices() }.apply(&mut core);
    assert!(core.performance.uncapped_fps);
}
