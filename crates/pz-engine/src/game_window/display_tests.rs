//! What the launcher sets goes over the game's options, and nothing else.
use super::Display;
use pz_core::core::Core;

fn choices() -> Display {
    let choices = Display::default();
    assert!(!choices.full_view, "a game shows what the character sees unless told otherwise");
    choices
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

#[test]
fn a_monitor_gets_the_images_it_shows() {
    use super::for_monitor;
    // A fast one, with a card of its own and without.
    assert_eq!(for_monitor(240, None, 2), (2, 120));
    assert_eq!(for_monitor(240, None, 1), (1, 240));
    assert_eq!(for_monitor(165, None, 2), (2, 83));
    // On a slow one all are drawn: half of them would be too few.
    assert_eq!(for_monitor(60, None, 2), (1, 60));
    assert_eq!(for_monitor(50, None, 2), (1, 50));
    // What the player asks for goes first.
    assert_eq!(for_monitor(240, Some(1), 2), (1, 240));
    assert_eq!(for_monitor(60, Some(2), 2), (2, 60));
    assert_eq!(for_monitor(240, Some(4), 1), (4, 60));
}
