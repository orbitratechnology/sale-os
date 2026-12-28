//! Products to pick by sight: chips that choose a shelf, and tiles in as many columns as fit. Only
//! the tiles in view exist, so a long catalogue scrolls like a short one.

use super::button::PRESSED;
use super::icons::{icon, quiet_icon};
use super::picture::{Slot, mark, picture};
use super::table::Rows;
use super::tokens::{self, Lift, Pace, eased, lifted, tint_ink};
use super::typography::{caption, figure, strong};
use super::{icons, menu};
use nsh_base::{ButtonElement, theme};
use nsh_core::prelude::*;
use pos_domain::catalog::{Look, Tint};
use std::rc::Rc;

const GAP: f32 = 12.0;
const TALL: f32 = 80.0;
/// A tile's least width, with room for a name of two lines beside its picture.
const WIDE: f32 = 184.0;
/// The same in a narrow place, such as a phone: the picture is smaller too.
const TIGHT: f32 = 148.0;
const TIGHT_UNDER: f32 = 480.0;
const MOST: u8 = 12;

/// How many tiles stand beside each other in `room`.
fn columns(room: f32) -> u8 {
    let least = if room < TIGHT_UNDER { TIGHT } else { WIDE };
    (2..=MOST)
        .rev()
        .find(|n| f32::from(*n) * (least + GAP) - GAP <= room)
        .unwrap_or(1)
}

/// One choice of a row of them: which part of the products is shown.
pub fn chip(
    src: ImageAsset,
    tint: Tint,
    name: impl Fn() -> String + 'static,
    on: Memo<bool>,
    act: impl Fn() + 'static,
) -> ButtonElement {
    let b = nsh_base::button()
        .on_press(act)
        .role(AccessibilityRole::Tab)
        .accessibility_state(move || AccessibilityState {
            selected: on.get(),
            ..AccessibilityState::default()
        })
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px_3()
        .min_h(tokens::chip_height())
        .rounded_full()
        .border_1()
        .border_color(move || {
            if on.get() {
                tokens::selected()
            } else {
                theme().border
            }
        })
        .bg(move || {
            if on.get() {
                tokens::selected()
            } else {
                theme().card
            }
        })
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .active(|s| s.scale(PRESSED));
    eased(b, Pace::Instant)
        .child(icon(src, move || {
            if on.get() {
                tokens::selected_ink()
            } else {
                tint_ink(tint)
            }
        }))
        .child(strong(name).number_of_lines(1).text_color(move || {
            if on.get() {
                tokens::selected_ink()
            } else {
                theme().foreground
            }
        }))
}

/// What a tile shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub look: Look,
    pub name: String,
    pub price: String,
    /// How many are on the bill already.
    pub count: Option<String>,
}

/// One thing to choose from the menu of a tile.
pub struct Choice {
    pub name: String,
    pub price: String,
    pub act: Box<dyn Fn()>,
}

/// What a tile does: one thing at once, or a choice first.
pub enum Press {
    Act(Box<dyn Fn()>),
    Choose(Vec<Choice>),
}

fn face(of: Memo<Tile>, slot: Slot, chooses: bool) -> View {
    let count = computed(move || of.with(|t| t.count.clone()));
    view()
        .flex_1()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .p_2()
        // Room for a name of two lines, so that every row is as high.
        .min_h(px(TALL))
        .child(picture(move || of.with(|t| t.look), slot))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(strong(move || of.with(|t| t.name.clone())).number_of_lines(2))
                .child(
                    super::row()
                        .gap_1()
                        .child(
                            figure(move || of.with(|t| t.price.clone()))
                                .flex_shrink(1.0)
                                .number_of_lines(1)
                                .text_color(move || theme().muted_foreground),
                        )
                        .children(chooses.then(|| quiet_icon(icons::CHEVRON_DOWN))),
                ),
        )
        .child(when(
            move || count.with(Option::is_some),
            move || {
                view()
                    .absolute()
                    .top(px(4.0))
                    .left(px(4.0))
                    .min_w(px(20.0))
                    .h(px(20.0))
                    .px(px(5.0))
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(move || theme().primary)
                    .child(
                        caption(move || count.get().unwrap_or_default())
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .text_color(move || theme().primary_foreground),
                    )
            },
        ))
}

/// The box of a tile, which looks like something to press.
macro_rules! pressable {
    ($s:expr) => {
        eased(
            lifted(
                $s.flex_1()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().card),
                Lift::Resting,
            ),
            Pace::Instant,
        )
        .hover(|s| s.bg(move || theme().accent))
        .active(|s| s.bg(tokens::selected).scale(PRESSED))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
    };
}

fn tile(of: Memo<Tile>, slot: Slot, press: Press) -> AnyElement {
    match press {
        Press::Act(act) => pressable!(nsh_base::button().on_press(act))
            .child(face(of, slot, false))
            .into_element(),
        Press::Choose(choices) => menu::from_tile(
            move || of.with(|t| t.name.clone()),
            pressable!(view()).child(face(of, slot, true)),
        )
        .children(choices.into_iter().map(|c| {
            let Choice { name, price, act } = c;
            menu::menu_choice(name, price, act)
        }))
        .into_element(),
    }
}

/// The tiles of `rows`. `show` says what one looks like and `press` what it does.
pub fn tiles<T: Clone + PartialEq + 'static>(
    name: impl Fn() -> String + 'static,
    rows: Rows<T>,
    show: impl Fn(&T) -> Tile + 'static,
    press: impl Fn(&T) -> Press + 'static,
) -> View {
    let room = signal(0.0_f32);
    let across = computed(move || usize::from(columns(room.get())));
    let slot = computed(move || {
        if room.get() < TIGHT_UNDER {
            Slot::Medium
        } else {
            Slot::Large
        }
    });
    let (show, press) = (Rc::new(show), Rc::new(press));
    let line = move |at: usize| {
        let (show, press) = (show.clone(), press.clone());
        view()
            .flex_row()
            .gap(px(GAP))
            .pb(px(GAP))
            .children((0..across.get()).map(move |n| {
                let (show, press) = (show.clone(), press.clone());
                let item = computed(move || rows.at(at * across.get() + n, T::clone));
                view().flex_1().min_w(px(0.0)).child(dynamic(move || {
                    let item = item.get()?;
                    let show = show.clone();
                    Some(untracked(|| {
                        let act = press(&item);
                        tile(computed(move || show(&item)), slot.get(), act)
                    }))
                }))
            }))
    };
    view()
        .flex_1()
        .min_h(px(0.0))
        .on_layout(move |at: &Bounds<Points>| room.set(at.size.width.0))
        .child(
            list(
                move || {
                    if room.get() > 0.0 {
                        rows.total().unwrap_or(0).div_ceil(across.get())
                    } else {
                        0
                    }
                },
                move |at| {
                    let line = line.clone();
                    dynamic(move || Some(line(at.index()).into_element()))
                },
            )
            .estimated_item_size(px(TALL + GAP))
            .on_load_more(move || rows.next())
            .label(move || SharedString::from(name()))
            .flex_1(),
        )
}

/// An icon on its colour before some words.
pub fn marked(src: ImageAsset, tint: Tint, words: impl IntoElement) -> View {
    super::row()
        .gap_3()
        .child(mark(src, tint, Slot::Small))
        .child(words)
}

#[cfg(test)]
mod tests {
    use super::columns;

    #[test]
    fn as_many_tiles_as_fit() {
        assert_eq!(columns(0.0), 1);
        assert_eq!(columns(326.0), 2);
        assert_eq!(columns(440.0), 2);
        assert_eq!(columns(766.0), 3);
        assert_eq!(columns(784.0), 4);
        assert_eq!(columns(9_000.0), 12);
    }
}
