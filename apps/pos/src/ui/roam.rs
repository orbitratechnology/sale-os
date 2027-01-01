//! Moving with the arrow keys among things that stand beside and under each other: tiles, cards, rows,
//! pages. Tab comes to one of them and goes on to what follows the whole group; the arrows go to the
//! neighbour as it is seen on screen, whatever the group is made of.

use nsh_core::keymap::When;
use nsh_core::platform::InputModality;
use nsh_core::prelude::*;
use nsh_core::{RevealOptions, ScrollAlignment};
use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

/// Where an arrow key goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Left,
    Right,
    Up,
    Down,
    First,
    Last,
}

const KEYS: [(&str, Way); 6] = [
    ("left", Way::Left),
    ("right", Way::Right),
    ("up", Way::Up),
    ("down", Way::Down),
    ("home", Way::First),
    ("end", Way::Last),
];

#[derive(Clone)]
struct Item {
    id: u64,
    node: ElementRef,
    /// `node` is around what takes the keyboard.
    around: bool,
    chosen: Rc<dyn Fn() -> bool>,
}

impl Item {
    fn focus(&self) {
        if self.around {
            // The only stop inside it.
            self.node.focus_past(None, true);
        } else {
            self.node.focus();
        }
    }
}

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// What can take the keyboard: a view, or one of the toolkit's controls.
pub trait Stop: Element {
    /// Whether Tab comes to it.
    fn stops(self, on: impl Fn() -> bool + 'static) -> Self;
}

impl Stop for View {
    fn stops(self, on: impl Fn() -> bool + 'static) -> Self {
        Interactive::focusable(self, on)
    }
}

impl Stop for nsh_base::ButtonElement {
    fn stops(self, on: impl Fn() -> bool + 'static) -> Self {
        ComponentBuilder::focusable(self, on)
    }
}

impl Stop for nsh_base::RadioElement {
    fn stops(self, on: impl Fn() -> bool + 'static) -> Self {
        ComponentBuilder::focusable(self, on)
    }
}

/// The place of one thing in its group.
#[derive(Clone, Copy)]
pub struct Spot {
    roam: Roam,
    id: u64,
    node: ElementRef,
}

impl Spot {
    /// What takes the keyboard.
    pub fn stop<V: Stop>(self, v: V) -> V {
        v.stops(move || self.roam.stop.get() == Some(self.id))
    }

    /// What stands around it, where something else holds on to it already, such as its menu.
    pub fn around(self, v: View) -> View {
        v.element_ref(&self.node)
    }
}

/// A group that the arrow keys move in.
#[derive(Clone, Copy)]
pub struct Roam {
    items: Signal<Vec<Item>>,
    /// What had the keyboard last.
    now: Signal<Option<u64>>,
    /// The one that Tab comes to.
    stop: Memo<Option<u64>>,
    /// Someone works in it with the keyboard. After a click the arrows stay what they were.
    active: Signal<bool>,
    /// The keyboard was given to it: its screen is about nothing else.
    given: Stored<bool>,
    /// Keys that came while an earlier one still moved: each starts where the last one ended.
    queue: Stored<VecDeque<Way>>,
    moving: Stored<bool>,
}

impl Default for Roam {
    fn default() -> Self {
        Self::new()
    }
}

impl Roam {
    pub fn new() -> Self {
        let items = signal(Vec::<Item>::new());
        let now = signal(None);
        let stop = computed(move || {
            let now = now.get();
            items.with(|all| {
                all.iter()
                    .find(|i| Some(i.id) == now)
                    .or_else(|| all.iter().find(|i| (i.chosen)()))
                    .or(all.first())
                    .map(|i| i.id)
            })
        });
        Self {
            items,
            now,
            stop,
            active: signal(false),
            given: stored(false),
            queue: stored(VecDeque::new()),
            moving: stored(false),
        }
    }

    /// What the group is in. The arrows are its own while the keyboard is inside.
    pub fn area(self, v: View) -> View {
        let area = element_ref();
        let inside = Rc::new(Cell::new(false));
        let gone = inside.clone();
        area.on_focus_in(move || {
            inside.set(true);
            let by_key = untracked(input_modality) == Some(InputModality::Keyboard);
            self.active.try_set(by_key || self.given.with(|g| *g));
        });
        area.on_focus_out(move || {
            gone.set(false);
            let gone = gone.clone();
            spawn(async move {
                // From one of the group to another it is out only for a moment, and the next arrow
                // may come just then.
                next_frame().await;
                if !gone.get() {
                    self.active.try_set(false);
                }
            });
        });
        effect(move || {
            if self.active.get() {
                untracked(|| {
                    for (key, way) in KEYS {
                        let held = KeyOptions {
                            when: When::NotEditing,
                            repeat: true,
                            ..KeyOptions::default()
                        };
                        on_key_with(key, held, move |_| self.go(way));
                    }
                });
            }
        });
        v.element_ref(&area)
    }

    /// Gives it the keyboard once it is on screen: where a screen is only about choosing one of it.
    pub fn take_the_keyboard(self) {
        self.given.with(|g| *g = true);
        spawn(async move {
            next_frame().await;
            let stop = self.stop.get_untracked();
            self.items.with_untracked(|all| {
                if let Some(item) = all.iter().find(|i| Some(i.id) == stop) {
                    item.focus();
                }
            });
        });
    }

    /// One of the group. `chosen`: the one that Tab comes to first.
    pub fn item<V: Stop>(self, v: V, chosen: impl Fn() -> bool + 'static) -> V {
        let spot = self.spot(false, chosen);
        spot.stop(v).element_ref(&spot.node)
    }

    /// One whose stop is inside something else: [`Spot::around`] goes on that, [`Spot::stop`] on it.
    pub fn inside(self, chosen: impl Fn() -> bool + 'static) -> Spot {
        self.spot(true, chosen)
    }

    fn spot(self, around: bool, chosen: impl Fn() -> bool + 'static) -> Spot {
        thread_local! {
            static NEXT: Cell<u64> = const { Cell::new(0) };
        }
        let id = NEXT.replace(NEXT.get() + 1);
        let node = element_ref();
        let item = Item {
            id,
            node,
            around,
            chosen: Rc::new(chosen),
        };
        self.items.update(|all| all.push(item));
        node.on_focus_in(move || {
            self.now.try_set(Some(id));
        });
        cleanup(move || {
            if let Some(mut all) = self.items.try_get() {
                all.retain(|i| i.id != id);
                self.items.try_set(all);
            }
        });
        Spot { roam: self, id, node }
    }

    fn go(self, way: Way) {
        self.queue.with(|q| q.push_back(way));
        if self.moving.with(|m| std::mem::replace(m, true)) {
            return;
        }
        spawn(async move {
            while let Some(way) = self.queue.try_with(VecDeque::pop_front).flatten() {
                self.step(way).await;
            }
            self.moving.try_with(|m| *m = false);
        });
    }

    async fn step(self, way: Way) {
        let (Some(all), Some(from)) = (self.items.try_get(), self.stop.try_get()) else {
            return;
        };
        // All at once: each answer comes with the same picture of the screen.
        let asked: Vec<_> = all.iter().map(|i| i.node.measure()).collect();
        let mut seen = Vec::with_capacity(all.len());
        for (item, place) in all.into_iter().zip(asked) {
            if let Some(at) = place.await {
                seen.push((
                    item,
                    Place {
                        x: at.page.x.0,
                        y: at.page.y.0,
                        w: at.frame.size.width.0,
                        h: at.frame.size.height.0,
                    },
                ));
            }
        }
        let places: Vec<Place> = seen.iter().map(|(_, p)| *p).collect();
        let Some(here) = seen.iter().position(|(i, _)| Some(i.id) == from) else {
            return;
        };
        if let Some((next, _)) = neighbour(&places, here, way).and_then(|n| seen.get(n)) {
            self.now.try_set(Some(next.id));
            next.focus();
            next.node.reveal(
                RevealOptions::default()
                    .vertical(ScrollAlignment::Nearest)
                    .animated(false),
            );
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Place {
    fn middle(self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// They stand beside each other: at least half of the lower one's height is shared.
    fn beside(self, other: Self) -> bool {
        let shared = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        shared >= self.h.min(other.h) / 2.0
    }
}

/// Which one is there, going `way` from `here`; none at an edge.
fn neighbour(all: &[Place], here: usize, way: Way) -> Option<usize> {
    let from = *all.get(here)?;
    let (x, y) = from.middle();
    let others = || all.iter().enumerate().filter(move |(i, _)| *i != here);
    // As one reads: row by row.
    let after = |a: &Place, b: &Place| {
        if a.beside(*b) {
            a.x.total_cmp(&b.x)
        } else {
            a.y.total_cmp(&b.y)
        }
    };
    let nearest_row = |down: bool| {
        let off = move |p: &Place| if down { p.middle().1 - y } else { y - p.middle().1 };
        let row = others()
            .filter(|(_, p)| !p.beside(from) && off(p) > 0.0)
            .min_by(|(_, a), (_, b)| off(a).total_cmp(&off(b)))?;
        others()
            .filter(|(_, p)| !p.beside(from) && p.beside(*row.1))
            .min_by(|(_, a), (_, b)| (a.middle().0 - x).abs().total_cmp(&(b.middle().0 - x).abs()))
    };
    let found = match way {
        // At the end of a row the next one follows, as in a text.
        Way::Right => others()
            .filter(|(_, p)| after(p, &from).is_gt())
            .min_by(|(_, a), (_, b)| after(a, b)),
        Way::Left => others()
            .filter(|(_, p)| after(p, &from).is_lt())
            .max_by(|(_, a), (_, b)| after(a, b)),
        Way::Down => nearest_row(true),
        Way::Up => nearest_row(false),
        Way::First => others().min_by(|(_, a), (_, b)| after(a, b)),
        Way::Last => others().max_by(|(_, a), (_, b)| after(a, b)),
    }?;
    // Already the first, or the last.
    let moves = match way {
        Way::First => after(found.1, &from).is_lt(),
        Way::Last => after(found.1, &from).is_gt(),
        _ => true,
    };
    moves.then_some(found.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three rows of three, the last with one.
    fn grid() -> Vec<Place> {
        (0..7_u8)
            .map(|i| Place {
                x: f32::from(i % 3) * 110.0,
                y: f32::from(i / 3) * 90.0,
                w: 100.0,
                h: 80.0,
            })
            .collect()
    }

    #[test]
    fn the_arrows_go_to_the_neighbour_one_sees() {
        let all = grid();
        for (from, way, to) in [
            (0, Way::Right, Some(1)),
            (1, Way::Left, Some(0)),
            (2, Way::Right, Some(3)),
            (3, Way::Left, Some(2)),
            (1, Way::Down, Some(4)),
            (4, Way::Up, Some(1)),
            (5, Way::Down, Some(6)),
            (6, Way::Up, Some(3)),
            (6, Way::Down, None),
            (0, Way::Up, None),
            (0, Way::Left, None),
            (6, Way::Right, None),
            (4, Way::First, Some(0)),
            (4, Way::Last, Some(6)),
            (0, Way::First, None),
            (6, Way::Last, None),
        ] {
            assert_eq!(neighbour(&all, from, way), to, "{from} {way:?}");
        }
    }

    #[test]
    fn one_alone_has_no_neighbour() {
        let all = &grid()[..1];
        for (_, way) in KEYS {
            assert_eq!(neighbour(all, 0, way), None, "{way:?}");
        }
    }
}
