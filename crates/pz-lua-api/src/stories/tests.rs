//! The arithmetic of the stories: where they fit and which way they face.
//! What they put on the map is looked at in the game.

use super::stage::{angle, towards};
use super::{roads, zones};
use pz_world::zones::Zone;
use pz_world::IsoDirections;

fn road(x: i32, y: i32, w: i32, h: i32) -> Zone {
    Zone::new("", "Nav", x, y, 0, w, h)
}

#[test]
fn a_way_and_its_direction_agree() {
    for dir in IsoDirections::ALL {
        assert_eq!(towards(angle(dir)), dir);
        assert_eq!(towards(angle(dir) + std::f32::consts::TAU), dir);
    }
}

#[test]
fn a_story_is_told_in_the_middle_of_a_road_and_never_past_its_end() {
    // A road 100 squares long and 8 wide.
    let road_e = road(0, 80, 100, 8);
    let (x, y, along_x) = roads::spot_of("Utility Vehicle", &road_e, (6, 10)).unwrap();
    assert_eq!((x, y, along_x), (52.0, 84.0, true));
    // At its very beginning there must be room for half of the story.
    let (x, ..) = roads::spot_of("Utility Vehicle", &road_e, (0, 10)).unwrap();
    assert_eq!(x, 4.5);
    let (x, ..) = roads::spot_of("Utility Vehicle", &road_e, (12, 10)).unwrap();
    assert_eq!(x, 95.5);
    let (x, y, along_x) = roads::spot_of("Utility Vehicle", &road(16, 0, 9, 64), (2, 3)).unwrap();
    assert_eq!((x, y, along_x), (20.5, 28.0, false));
}

#[test]
fn a_story_wants_a_road_as_wide_as_it_is() {
    assert!(roads::spot_of("Utility Vehicle", &road(0, 0, 100, 7), (3, 0)).is_none());
    assert!(roads::spot_of("Construction Site", &road(0, 0, 100, 7), (3, 0)).is_some());
    // A square and a car park are not roads.
    assert!(roads::spot_of("Construction Site", &road(0, 0, 30, 30), (1, 1)).is_none());
}

#[test]
fn the_ground_of_a_story_grows_when_it_lies_aslant() {
    assert_eq!(roads::bounds((50.0, 50.0), 0.0, 4.0, 10.0), (45, 48, 55, 52));
    let (x1, y1, x2, y2) = roads::bounds((50.0, 50.0), std::f32::consts::FRAC_PI_4, 4.0, 10.0);
    assert_eq!((x1, y1, x2, y2), (45, 45, 55, 55));
}

#[test]
fn some_places_of_the_map_always_have_the_same_story() {
    let zone = |name: &str, size: i32| Zone::new(name, "ZoneStory", 0, 0, 0, size, size);
    assert_eq!(zones::fitting(&zone("SirTwiggy", 1)), ["SirTwiggy"]);
    assert_eq!(zones::fitting(&zone("MusicFest", 40)), ["Music Festival"]);
    assert!(zones::fitting(&zone("Baseball", 19)).is_empty());
    assert_eq!(zones::fitting(&zone("Forest", 3)), ["Escaped Animal", "Hog Wild"]);
    assert!(zones::fitting(&zone("Lake", 13)).contains(&"Van Camp"));
    assert!(!zones::fitting(&zone("Beach", 13)).contains(&"Van Camp"));
    assert!(zones::fitting(&zone("Nowhere", 90)).is_empty());
}
