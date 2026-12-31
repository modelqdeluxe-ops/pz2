//! `UIManager::render_in_turns`: every window at its pace, on its own frame.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use pz_kahlua::{NativeFunction, TableRef, Thread, Value};
use pz_render::DrawList;
use pz_ui::turns::{Beside, Pace};
use pz_ui::{with_ui, UIElement, UIManager};

/// What the windows leave outside the interface: here, their numbers.
#[derive(Default)]
struct Marks(RefCell<Vec<i32>>);

impl Beside for Marks {
    fn clear(&self) {
        self.0.borrow_mut().clear();
    }
    fn take(&self) -> Option<Rc<dyn Any>> {
        let taken = std::mem::take(&mut *self.0.borrow_mut());
        (!taken.is_empty()).then(|| Rc::new(taken) as Rc<dyn Any>)
    }
    fn put(&self, taken: &Rc<dyn Any>) {
        self.0.borrow_mut().extend(taken.downcast_ref::<Vec<i32>>().unwrap());
    }
}

struct Scene {
    thread: Thread,
    windows: Vec<Rc<UIElement>>,
    marks: Rc<Marks>,
    drawn: Rc<RefCell<Vec<usize>>>,
    now: i64,
}

impl Scene {
    fn new(n: usize) -> Self {
        UIManager::reset();
        let thread = Thread::new(TableRef::new());
        let marks = Rc::new(Marks::default());
        let drawn = Rc::new(RefCell::new(Vec::new()));
        let mut windows = Vec::new();
        for i in 0..n {
            let table = TableRef::new();
            let (d, m) = (drawn.clone(), marks.clone());
            let draw = NativeFunction::new("prerender", move |_| {
                d.borrow_mut().push(i);
                m.0.borrow_mut().push(i as i32);
                with_ui(|m| m.sprite.renderi(None, i as i32, 0, 1, 1, pz_render::Rgba(1.0, 1.0, 1.0, 1.0)));
                Ok(0)
            });
            table.set_str("prerender", Value::Native(draw));
            let el = UIElement::new(Some(table));
            el.set_width(10.0);
            el.set_height(10.0);
            el.set_x(100.0 * i as f64);
            UIManager::add_ui(el.clone());
            windows.push(el);
        }
        UIManager::update_before_fade_out();
        // Away from all of them.
        with_ui(|m| (m.mouse.x, m.mouse.y) = (700, 500));
        Scene { thread, windows, marks, drawn, now: 1000 }
    }

    /// The next frame, `ms` later: which windows were drawn, which are on
    /// the picture and what they left beside.
    fn frame(&mut self, ms: i64, pressed: bool) -> (Vec<usize>, Vec<i32>, Vec<i32>) {
        self.now += ms;
        with_ui(|m| m.time_override_ms = Some(self.now));
        self.drawn.borrow_mut().clear();
        let mut out = DrawList::default();
        let pace = Pace { fps: 50, size: (800, 600), pressed };
        UIManager::render_in_turns(&mut self.thread, &pace, &*self.marks, &mut out);
        let seen = out.cmds.iter().filter_map(|c| match c {
            pz_render::DrawCmd::Sprite(s) => Some(s.x[0] as i32),
            _ => None,
        });
        (self.drawn.borrow().clone(), seen.collect(), self.marks.0.borrow().clone())
    }
}

#[test]
fn between_turns_a_window_is_shown_as_it_was() {
    let mut s = Scene::new(3);
    let all = vec![0, 1, 2];
    // The first frame, and one long after, draw everything.
    assert_eq!(s.frame(0, false), (vec![0, 1, 2], all.clone(), all.clone()));
    let mut times = [0; 3];
    for _ in 0..200 {
        let (drawn, seen, marks) = s.frame(5, false);
        drawn.iter().for_each(|i| times[*i] += 1);
        // Drawn or not, all three are there, in their order.
        assert_eq!((seen, marks), (all.clone(), all.clone()));
    }
    // A second: fifty turns each.
    assert!(times.iter().all(|t| (45..=55).contains(t)), "{times:?}");
    // With frames as long as the pace they are drawn on each of them.
    for _ in 0..5 {
        assert_eq!(s.frame(20, false).0, [0, 1, 2]);
    }
}

#[test]
fn one_that_closes_or_is_dragged_does_not_wait() {
    let mut s = Scene::new(3);
    s.frame(0, false);
    s.frame(5, false);
    assert_eq!(s.frame(5, false).0, [0usize; 0]);
    s.windows[1].set_visible(false);
    assert_eq!(s.frame(1, false).1, [0, 2]);
    s.windows[1].set_visible(true);
    assert_eq!(s.frame(1, false), (vec![1], vec![0, 1, 2], vec![0, 1, 2]));
    // The mouse holds the third.
    with_ui(|m| (m.mouse.x, m.mouse.y) = (205, 5));
    assert_eq!(s.frame(1, true).0, [2]);
    assert_eq!(s.frame(1, true).0, [2]);
    // Under the mouse it answers at once, held or not; the others wait.
    assert_eq!(s.frame(1, false).0, [2]);
    // Once the mouse leaves it is drawn as it stays, and waits like the rest.
    with_ui(|m| (m.mouse.x, m.mouse.y) = (700, 500));
    assert_eq!(s.frame(1, false).0, [2]);
    assert_eq!(s.frame(1, false).0, [0usize; 0]);
}

#[test]
fn a_change_of_size_is_told_on_the_next_frame_and_a_still_window_is_left_alone() {
    let mut s = Scene::new(2);
    let told = Rc::new(RefCell::new(Vec::new()));
    // A button inside each window, that tells its turns and its new size.
    let buttons: Vec<Rc<UIElement>> = (0..2)
        .map(|i| {
            let table = TableRef::new();
            for name in ["update", "onResize"] {
                let told = told.clone();
                let tell = NativeFunction::new(name, move |_| {
                    told.borrow_mut().push((i, name));
                    Ok(0)
                });
                table.set_str(name, Value::Native(tell));
            }
            let button = UIElement::new(Some(table));
            s.windows[i].add_child(&button);
            button
        })
        .collect();
    let mut update = |s: &mut Scene, ms: i64| {
        s.now += ms;
        with_ui(|m| m.time_override_ms = Some(s.now));
        told.borrow_mut().clear();
        UIManager::update(&mut s.thread).unwrap();
        told.borrow().clone()
    };
    update(&mut s, 200);
    // Out of their turn, nothing.
    assert_eq!(update(&mut s, 5), []);
    assert_eq!(update(&mut s, 5), []);
    // One changes its size: it is told then, once, and not the other.
    buttons[1].set_width(77.0);
    assert_eq!(update(&mut s, 5), [(1, "onResize")]);
    assert_eq!(update(&mut s, 5), []);
    buttons[1].set_width(77.0);
    assert_eq!(update(&mut s, 5), []);
    // And each one its ten turns a second; who waits for another that took
    // long, half a turn more at most.
    let turns: usize = (0..100).map(|_| update(&mut s, 10).len()).sum();
    assert!((12..=22).contains(&turns), "{turns}");
}
