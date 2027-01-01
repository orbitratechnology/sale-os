//! Products to pick by sight: a strip or a column that chooses a shelf, and the products in one of
//! four looks, in as many columns as fit. Only those in view exist, so a long catalogue scrolls like
//! a short one.

use super::button::{PRESSED, Round, round_button, round_sign};
use super::picture::{Slot, mark, picture, poster};
use super::roam::{Roam, Spot};
use super::table::{Mark, Rows};
use super::tokens::{self, Lift, Pace, eased, lifted, snug_height};
use super::touch::touch;
use super::typography::{caption, figure, sized, strong};
use super::{icons, menu};
use nsh_base::{ButtonElement, theme};
use nsh_core::prelude::*;
use pos_domain::catalog::{Look, Tint};
use std::rc::Rc;

/// How a product looks where it is picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Faces {
    /// A large picture over its name and price.
    #[default]
    Gallery,
    /// A smaller picture, with the name and the price in the middle under it.
    Tiles,
    /// A small picture beside the name and the price.
    Compact,
    /// A row, with the code and the stock too.
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Size {
    Small,
    #[default]
    Medium,
    Large,
}

const GAP: f32 = 12.0;
/// Room narrower than this is a phone's, where things stand closer.
const TIGHT: f32 = 480.0;
const MOST: u8 = 12;

/// The least width of a product.
fn least(faces: Faces, size: Size) -> f32 {
    match (faces, size) {
        (Faces::Gallery, Size::Small) => 148.0,
        (Faces::Gallery, Size::Medium) => 176.0,
        (Faces::Gallery, Size::Large) => 228.0,
        (Faces::Tiles, Size::Small) => 116.0,
        (Faces::Tiles, Size::Medium) => 138.0,
        (Faces::Tiles, Size::Large) => 172.0,
        (Faces::Compact, Size::Small) => 188.0,
        (Faces::Compact, Size::Medium) => 220.0,
        (Faces::Compact, Size::Large) => 264.0,
        (Faces::List, Size::Small) => 400.0,
        (Faces::List, Size::Medium) => 460.0,
        (Faces::List, Size::Large) => 540.0,
    }
}

/// How many products stand beside each other in `room`.
fn columns(room: f32, least: f32) -> u8 {
    let least = if room < TIGHT { least * 0.8 } else { least };
    (2..=MOST)
        .rev()
        .find(|n| f32::from(*n) * (least + GAP) - GAP <= room)
        .unwrap_or(1)
}

fn slot(faces: Faces, size: Size) -> Slot {
    match (faces, size) {
        (Faces::Tiles, Size::Small) | (Faces::Compact | Faces::List, Size::Medium) => Slot::Medium,
        (Faces::Tiles, Size::Medium) | (Faces::Compact | Faces::List, Size::Large) => Slot::Large,
        (Faces::Tiles, Size::Large) | (Faces::Gallery, _) => Slot::Broad,
        (Faces::Compact | Faces::List, Size::Small) => Slot::Small,
    }
}

/// How a choice of shelf looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// In a strip over the products.
    Card,
    /// The same where the window is low.
    Pill,
    /// In a column beside them.
    Row,
}

/// One part of the products to choose, with how many are in it.
pub fn shelf_button(
    shape: Shape,
    mark: Mark,
    name: impl Fn() -> String + 'static,
    count: impl Fn() -> Option<u32> + 'static,
    on: Memo<bool>,
    act: impl Fn() + 'static,
) -> ButtonElement {
    let ink = move || {
        if on.get() {
            tokens::selected_ink()
        } else {
            theme().foreground
        }
    };
    let name = strong(name).number_of_lines(1).text_color(ink);
    let count = caption(move || count().map(|n| n.to_string()).unwrap_or_default())
        .tabular_nums()
        .number_of_lines(1)
        .text_color(move || {
            if on.get() {
                tokens::selected_ink()
            } else {
                theme().muted_foreground
            }
        });
    let b = nsh_base::button()
        .on_press(super::button::by_hand(act))
        .role(AccessibilityRole::Tab)
        .accessibility_state(move || AccessibilityState {
            selected: on.get(),
            ..AccessibilityState::default()
        })
        .flex_shrink(0.0)
        .border(px(1.5))
        .border_color(move || {
            if on.get() {
                theme().primary
            } else {
                transparent_black().into()
            }
        })
        .bg(move || {
            if on.get() {
                tokens::selected()
            } else {
                theme().card
            }
        })
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_offset(px(2.0))
                .outline_color(move || theme().ring)
        })
        .active(|s| s.scale(PRESSED));
    let b = eased(b, Pace::Instant);
    match shape {
        Shape::Card => b
            .min_w(px(112.0))
            .max_w(px(200.0))
            .p(px(10.0))
            .gap(px(8.0))
            .rounded(px(18.0))
            .child(mark.show(Slot::Small))
            .child(view().px(px(2.0)).child(name).child(count)),
        Shape::Pill => b
            .flex_row()
            .items_center()
            .gap_2()
            .pl(px(8.0))
            .pr_4()
            .min_h(tokens::chip_height)
            .max_w(px(260.0))
            .rounded_full()
            .child(mark.show(Slot::Tiny).rounded_full())
            .child(name)
            .child(count),
        Shape::Row => b
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .pl(px(8.0))
            .pr_3()
            .min_h(tokens::row_height)
            .rounded(px(14.0))
            .child(mark.show(Slot::Tiny))
            .child(name.flex_1())
            .child(count),
    }
}

/// How many of a product are on the bill.
#[derive(Debug, Clone, PartialEq)]
pub struct Count {
    pub says: String,
    /// It is sold by the piece, so one can be taken back.
    pub steps: bool,
}

/// What stands for one product.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub look: Look,
    pub name: String,
    /// Its code, or how many sizes it has. Only a list has room for it.
    pub detail: String,
    /// How many there are, where stock is counted. Only a list has room for it.
    pub stock: String,
    pub price: String,
    pub count: Option<Count>,
}

/// One thing to choose from the menu of a tile.
pub struct Choice {
    pub name: String,
    /// "4 in stock"; empty where nobody counts.
    pub detail: String,
    pub price: String,
    pub act: Box<dyn Fn()>,
}

type Act = Rc<dyn Fn()>;

/// What a tile does: one more or one fewer at once, or a choice first.
pub enum Press {
    Act { more: Act, fewer: Act },
    Choose(Vec<Choice>),
}

/// The box of a tile, which looks like something to press.
macro_rules! pressable {
    ($s:expr, $on:expr, $round:expr) => {
        eased(
            $s.flex_1()
                .rounded(px($round))
                .border(px(1.5))
                .border_color(move || {
                    if $on.get() {
                        theme().primary
                    } else {
                        transparent_black().into()
                    }
                })
                .bg(move || theme().card),
            Pace::Instant,
        )
        .hover(|s| lifted(s, Lift::Raised))
        .active(|s| s.scale(PRESSED))
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_offset(px(2.0))
                .outline_color(move || theme().ring)
        })
    };
}

/// What a tile is made with: its looks and the height of its picture.
#[derive(Clone, Copy)]
struct Made {
    faces: Faces,
    size: Size,
    tall: Memo<f32>,
}

/// Two lines of a name.
fn name_height() -> Points {
    px(if touch() { 42.0 } else { 40.0 })
}

/// Everything on a tile but what stands over it.
fn face(of: Memo<Tile>, made: Made, chooses: bool) -> View {
    let Made { faces, size, tall } = made;
    let look = move || of.with(|t| t.look);
    let name = || strong(move || of.with(|t| super::unbroken(&t.name)));
    let price = || {
        figure(move || of.with(|t| t.price.clone()))
            .flex_shrink(1.0)
            .number_of_lines(1)
            .font_weight(FontWeight::BOLD)
    };
    match faces {
        Faces::Gallery => view()
            .flex_1()
            .p(px(8.0))
            .gap(px(8.0))
            .child(poster(look, move || tall.get()))
            .child(
                view()
                    .px(px(6.0))
                    .pb(px(6.0))
                    .gap(px(4.0))
                    .child(view().min_h(name_height).child(name().number_of_lines(2)))
                    .child(
                        super::row()
                            .gap_2()
                            .justify_between()
                            .child(sized(price(), if size == Size::Large { 18.0 } else { 16.0 }))
                            .child(
                                caption(move || of.with(|t| t.stock.clone()))
                                    .number_of_lines(1)
                                    .flex_shrink(1.0),
                            ),
                    ),
            ),
        Faces::Tiles => view()
            .flex_1()
            .items_center()
            .px(px(8.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .gap(px(8.0))
            .child(picture(look, slot(faces, size)))
            .child(
                view()
                    .w_full()
                    .min_h(name_height)
                    .justify_center()
                    .child(name().number_of_lines(2).text_center()),
            )
            .child(price().text_center()),
        Faces::Compact => super::row()
            .flex_1()
            .gap(px(10.0))
            .p(px(8.0))
            // The minus and the number stand there.
            .pr(move || {
                of.with(|t| match &t.count {
                    None => px(12.0),
                    Some(c) if c.steps => px(50.0) + snug_height(),
                    Some(_) => px(46.0),
                })
            })
            .child(picture(look, slot(faces, size)))
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(move || name_height() + px(22.0))
                    .justify_center()
                    .gap(px(2.0))
                    .child(name().number_of_lines(2))
                    .child(price()),
            ),
        Faces::List => super::row()
            .flex_1()
            .gap_3()
            .p(px(8.0))
            // The plus and the minus stand there.
            .pr(move || {
                px(16.0)
                    + snug_height()
                    + if chooses {
                        px(0.0)
                    } else {
                        snug_height() + px(40.0)
                    }
            })
            .child(picture(look, slot(faces, size)))
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(name().number_of_lines(1))
                    .child(caption(move || of.with(|t| t.detail.clone())).number_of_lines(1)),
            )
            .child(
                caption(move || of.with(|t| t.stock.clone()))
                    .number_of_lines(1)
                    .text_right(),
            )
            .child(price().min_w(px(84.0)).text_right()),
    }
}

/// The plus on a tile whose whole face does the same.
fn sign(src: ImageAsset) -> View {
    lifted(
        round_sign(Round::Raised, src)
            .pointer_events(PointerEvents::None)
            .accessibility_elements_hidden(true),
        Lift::Resting,
    )
}

/// How many are on the bill, with what changes it. The whole tile adds one, so a small one has
/// only the minus.
fn tally(of: Memo<Tile>, faces: Faces, act: Option<(Act, Act)>) -> View {
    let count = computed(move || of.with(|t| t.count.clone()));
    let says = move || count.with(|c| c.as_ref().map(|c| c.says.clone()).unwrap_or_default());
    let steps = computed(move || count.with(|c| c.as_ref().is_some_and(|c| c.steps)));
    let name = move || of.with(|t| t.name.clone());
    let both = faces == Faces::List;
    // Between a minus and a plus it is plain, alone it is a badge.
    let plain = move || both && steps.get();
    let (more, fewer) = act.unzip();
    let minus = fewer.map(|fewer| {
        when(steps, move || {
            let fewer = fewer.clone();
            round_button(
                // On a picture it needs a ground of its own.
                if faces == Faces::Gallery {
                    Round::Raised
                } else {
                    Round::Quiet
                },
                icons::MINUS,
                move || t!("checkout.one_fewer_of", name = name()),
                move || fewer(),
            )
            .focusable(false)
        })
    });
    let plus = more.filter(|_| both).map(|more| {
        when(steps, move || {
            let more = more.clone();
            round_button(
                Round::Filled,
                icons::PLUS,
                move || t!("checkout.one_more_of", name = name()),
                move || more(),
            )
            .focusable(false)
        })
    });
    // On a picture it takes the place of the plus.
    let side = move || {
        if faces == Faces::Gallery {
            snug_height()
        } else {
            px(28.0)
        }
    };
    let number = view()
        .min_w(side)
        .h(side)
        .px(px(6.0))
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(move || {
            if plain() {
                transparent_black().into()
            } else {
                theme().primary
            }
        })
        .child(figure(says).font_weight(FontWeight::BOLD).text_color(move || {
            if plain() {
                theme().foreground
            } else {
                theme().primary_foreground
            }
        }));
    let line = super::row().children(minus);
    match faces {
        // The minus in one corner and the number in the other: the middle, where one presses again
        // and again, always adds one.
        Faces::Gallery | Faces::Tiles => line
            .pointer_events(PointerEvents::BoxNone)
            .child(super::spacer().pointer_events(PointerEvents::None))
            .child(number.pointer_events(PointerEvents::None)),
        Faces::Compact => line
            .gap(px(4.0))
            .pointer_events(PointerEvents::BoxNone)
            .child(number.pointer_events(PointerEvents::None)),
        Faces::List => lifted(
            line.gap(px(2.0))
                .p(px(3.0))
                .rounded_full()
                .bg(move || theme().card)
                .child(number)
                .children(plus),
            Lift::Resting,
        ),
    }
}

fn tile(of: Memo<Tile>, made: Made, press: Press, spot: Spot) -> AnyElement {
    let Made { faces, tall, .. } = made;
    let on = computed(move || of.with(|t| t.count.is_some()));
    let round = match faces {
        Faces::Gallery | Faces::Tiles => 18.0,
        Faces::Compact | Faces::List => 16.0,
    };
    let (body, act) = match press {
        Press::Act { more, fewer } => {
            let add = more.clone();
            (
                spot.stop(pressable!(
                    nsh_base::button().on_press(super::button::by_hand(move || add())),
                    on,
                    round
                ))
                .child(face(of, made, false))
                .into_element(),
                Some((more, fewer)),
            )
        }
        Press::Choose(choices) => (
            menu::from_tile(
                move || of.with(|t| t.name.clone()),
                spot.stop(pressable!(view(), on, round))
                    .child(face(of, made, true)),
            )
            .children(choices.into_iter().map(|c| {
                let Choice {
                    name,
                    detail,
                    price,
                    act,
                } = c;
                menu::menu_choice(name, detail, price, act)
            }))
            .into_element(),
            None,
        ),
    };
    let chooses = act.is_none();
    // Over the picture's lower corners, or at the end of a row.
    let over = move |v: View| match faces {
        Faces::Gallery => v
            .left(px(15.0))
            .right(px(15.0))
            .top(px(9.5))
            .h(move || px(tall.get() - 7.0))
            .justify_end(),
        Faces::List => v.right(px(10.0)).top_0().bottom_0().justify_center(),
        Faces::Tiles => v.left(px(7.0)).right(px(7.0)).top(px(7.0)),
        Faces::Compact => v.right(px(9.0)).top_0().bottom_0().justify_center(),
    };
    let plus = matches!(faces, Faces::Gallery | Faces::List);
    spot.around(view().flex_1())
        .child(body)
        .child(
            when(on, move || {
                over(view().absolute().pointer_events(PointerEvents::BoxNone)).child(tally(
                    of,
                    faces,
                    act.clone(),
                ))
            })
            .otherwise(move || {
                over(view().absolute().pointer_events(PointerEvents::None)).children(plus.then(|| {
                    let mark = if chooses { icons::CHEVRON_DOWN } else { icons::PLUS };
                    view().items_end().child(sign(mark))
                }))
            }),
        )
        .into_element()
}

/// The products of `rows`. `show` says what one looks like and `press` what it does.
pub fn tiles<T: Clone + PartialEq + 'static>(
    name: impl Fn() -> String + 'static,
    rows: Rows<T>,
    (faces, size): (Faces, Size),
    show: impl Fn(&T) -> Tile + 'static,
    press: impl Fn(&T) -> Press + 'static,
) -> View {
    let room = signal(0.0_f32);
    let least = least(faces, size);
    let across = computed(move || usize::from(columns(room.get(), least)));
    // A picture is a little wider than high.
    let tall = computed(move || {
        let n = f32::from(columns(room.get(), least));
        let wide = (room.get() - GAP * (n - 1.0)) / n - 19.0;
        (wide * 0.7).clamp(72.0, 220.0).round()
    });
    let made = Made { faces, size, tall };
    let (show, press) = (Rc::new(show), Rc::new(press));
    let roam = Roam::new();
    let line = move |at: usize| {
        let (show, press) = (show.clone(), press.clone());
        view()
            .flex_row()
            .gap(px(GAP))
            .pb(px(GAP))
            // The outline of the one with the keyboard is not cut.
            .px(px(EDGE))
            .children((0..across.get()).map(move |n| {
                let (show, press) = (show.clone(), press.clone());
                let item = computed(move || rows.at(at * across.get() + n, T::clone));
                view().flex_1().min_w(px(0.0)).child(dynamic(move || {
                    let item = item.get()?;
                    let show = show.clone();
                    Some(untracked(|| {
                        let act = press(&item);
                        tile(computed(move || show(&item)), made, act, roam.inside(|| false))
                    }))
                }))
            }))
    };
    roam.area(view())
        .flex_1()
        .min_h(px(0.0))
        .mx(px(-EDGE))
        .on_layout(move |at: &Bounds<Points>| room.set(at.size.width.0 - 2.0 * EDGE))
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
            .estimated_item_size(move || {
                px(GAP
                    + match faces {
                        Faces::Gallery => tall.get() + 95.0,
                        Faces::Tiles => slot(faces, size).side() + 107.0,
                        Faces::Compact => 81.0,
                        Faces::List => slot(faces, size).side() + 19.0,
                    })
            })
            .on_load_more(move || rows.next())
            .label(move || SharedString::from(name()))
            .flex_1(),
        )
}

/// How far the outline of a tile reaches.
const EDGE: f32 = 4.0;

/// What a layout looks like, for choosing one: a few blocks, no words.
pub fn sketch(faces: Option<Faces>, side: bool, bill_left: bool) -> View {
    let bar = |w: f32, h: f32| {
        view()
            .w(px(w))
            .h(px(h))
            .rounded(px(h / 2.0))
            .bg(move || theme().input)
    };
    let block = |fill: Tint| view().rounded(px(4.0)).bg(move || tokens::tint_soft(fill));
    let tints = [
        Tint::Blue,
        Tint::Amber,
        Tint::Green,
        Tint::Rose,
        Tint::Teal,
        Tint::Violet,
    ];
    let card = || view().rounded(px(6.0)).bg(move || theme().card).p(px(4.0));
    let line = move |parts: Vec<View>| {
        view()
            .flex_row()
            .gap(px(4.0))
            .children(parts.into_iter().map(|p| p.flex_1()))
    };
    let items = match faces {
        Some(Faces::Gallery) => view().gap(px(4.0)).children([0, 3].map(|from| {
            line(
                (from..from + 3)
                    .map(|i| {
                        card()
                            .gap(px(3.0))
                            .child(block(tints[i]).h(px(22.0)))
                            .child(bar(20.0, 3.0))
                            .child(bar(12.0, 3.0))
                    })
                    .collect(),
            )
        })),
        Some(Faces::Tiles) => view().gap(px(4.0)).children([0, 1].map(|from| {
            line(
                (0..4)
                    .map(|i| {
                        card()
                            .items_center()
                            .gap(px(3.0))
                            .child(block(tints[(i + from * 3) % 6]).size(px(15.0)))
                            .child(bar(14.0, 3.0))
                            .child(bar(9.0, 3.0))
                    })
                    .collect(),
            )
        })),
        Some(Faces::Compact) => view().gap(px(4.0)).children([0, 2, 4].map(|from| {
            line(
                (from..from + 2)
                    .map(|i| {
                        card()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .child(block(tints[i]).size(px(14.0)))
                            .child(view().gap(px(3.0)).child(bar(22.0, 3.0)).child(bar(13.0, 3.0)))
                    })
                    .collect(),
            )
        })),
        Some(Faces::List) => view().gap(px(3.0)).children((0..4).map(|i| {
            card()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .py(px(3.0))
                .child(block(tints[i]).size(px(10.0)))
                .child(bar(34.0, 3.0))
                .child(view().flex_1())
                .child(bar(13.0, 3.0))
        })),
        None => view()
            .gap(px(4.0))
            .child(
                card()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(block(Tint::Green).size(px(26.0)))
                    .child(view().gap(px(4.0)).child(bar(40.0, 4.0)).child(bar(24.0, 4.0))),
            )
            .children((0..2).map(|i| {
                card()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .py(px(3.0))
                    .child(block(tints[i]).size(px(9.0)))
                    .child(bar(36.0, 3.0))
            })),
    };
    let shelves = || {
        view().gap(px(3.0)).children((0..5).map(|_| {
            view()
                .w(px(18.0))
                .h(px(8.0))
                .rounded(px(3.0))
                .bg(move || theme().card)
        }))
    };
    let strip = || {
        view().flex_row().gap(px(3.0)).children((0..4).map(|_| {
            view()
                .w(px(22.0))
                .h(px(9.0))
                .rounded(px(3.0))
                .bg(move || theme().card)
        }))
    };
    let picking = faces.is_some();
    let bill = view()
        .w(px(38.0))
        .rounded(px(6.0))
        .bg(move || theme().card)
        .p(px(4.0))
        .gap(px(4.0))
        .children((0..3).map(|_| bar(22.0, 3.0)))
        .child(view().flex_1())
        .child(view().h(px(10.0)).rounded(px(4.0)).bg(move || theme().primary));
    let shop = view()
        .flex_1()
        .flex_row()
        .gap(px(5.0))
        .children((picking && side).then(shelves))
        .child(
            view()
                .flex_1()
                .gap(px(5.0))
                .children((picking && !side).then(strip))
                .child(items),
        );
    let whole = view()
        .h(px(104.0))
        .p(px(6.0))
        .gap(px(6.0))
        .rounded(px(12.0))
        .bg(move || theme().background)
        .overflow_hidden()
        .accessibility_elements_hidden(true);
    if bill_left {
        whole.flex_row().child(bill).child(shop)
    } else {
        whole.flex_row().child(shop).child(bill)
    }
}

/// An icon on its colour before some words.
pub fn marked(src: ImageAsset, tint: Tint, words: impl IntoElement) -> View {
    super::row()
        .gap_3()
        .child(mark(src, tint, Slot::Small))
        .child(words)
}

/// A dot in the colour of a state.
pub fn dot(tone: impl Fn() -> tokens::Tone + 'static) -> View {
    view()
        .size(px(8.0))
        .flex_shrink(0.0)
        .rounded_full()
        .bg(move || tone().ink())
        .accessibility_elements_hidden(true)
}

#[cfg(test)]
mod tests {
    use super::{Faces, Size, columns, least};

    #[test]
    fn as_many_as_fit() {
        let gallery = least(Faces::Gallery, Size::Medium);
        assert_eq!(columns(0.0, gallery), 1);
        assert_eq!(columns(343.0, gallery), 2);
        assert_eq!(columns(552.0, gallery), 3);
        assert_eq!(columns(740.0, gallery), 4);
        assert_eq!(columns(9_000.0, gallery), 12);
        assert_eq!(columns(740.0, least(Faces::List, Size::Medium)), 1);
        assert_eq!(columns(740.0, least(Faces::Tiles, Size::Small)), 5);
    }
}
