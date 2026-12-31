//! The cart: one row per line. The chosen row is what F3, F4, Delete and the number pad's + and −
//! act on; its quantity has buttons beside it.

use super::cart::{Ask, Cart, Field, by_weight, cart, steps};
use super::find::full_name;
use super::order;
use crate::till::money;
use crate::till::shell::phone;
use crate::ui::{self, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::CartLineId;
use pos_domain::catalog::Unit;
use pos_runtime::dto::{CartLineDto, DiscountDto};

/// In a list narrower than this the price and the discount stand under the name: beside the
/// columns a name needs 200 points, or it breaks into single words.
const COLUMNS: f32 = 770.0;

const QUANTITY: f32 = 148.0;
const PRICE: f32 = 104.0;
const DISCOUNT: f32 = 128.0;
const TOTAL: f32 = 116.0;

/// The lines, and under them what can be done with the chosen one. `narrow`: they stand in the
/// bill, beside the items; else they are a card of their own in the window's wide part, under what
/// was just added, and take what room there is.
pub fn lines(narrow: bool) -> impl IntoElement {
    let c = cart();
    let empty = computed(move || c.empty());
    let room = signal(if narrow || phone() { 0.0_f32 } else { COLUMNS });
    let stacked = computed(move || room.get() < COLUMNS);
    // Most sales have none, and the names need the room.
    let reduced = computed(move || {
        c.editing().is_some_and(|(_, field)| field == Field::Discount)
            || c.lines().iter().any(|l| l.line_discount.is_some())
    });
    let measured = move |at: &Bounds<Points>| room.set(at.size.width.0);
    // A low window needs its height for the lines.
    let shows_newest = move || !narrow && !phone() && window().height.0 >= 700.0 && !(c.paying() || c.done());
    let whole = if narrow {
        view()
    } else {
        view().px_4().pb_3().gap_3()
    };
    whole.flex_1().min_h(px(0.0)).on_layout(measured).child(
        when(empty, move || {
            when(move || c.loaded(), move || nothing_yet(c, narrow)).otherwise(ui::loading)
        })
        .otherwise(move || {
            view()
                .flex_1()
                .min_h(px(0.0))
                .gap_3()
                .child(when(shows_newest, move || newest(c, stacked)))
                .child(
                    if narrow {
                        view()
                    } else {
                        ui::card().overflow_hidden()
                    }
                    .flex_1()
                    .min_h(px(0.0))
                    .child(when(move || !stacked.get(), move || header(reduced)))
                    .child(
                        ui::scroller().flex_1().child(
                            view()
                                .px_2()
                                .py_1()
                                .gap(px(2.0))
                                .role(AccessibilityRole::List)
                                .label(|| SharedString::from(t!("checkout.cart_lines")))
                                .child(each(
                                    move || c.lines(),
                                    |l| l.line_id,
                                    move |line, _| row(c, computed(move || line.get()), (stacked, reduced)),
                                )),
                        ),
                    )
                    .child(when(move || !(c.paying() || c.done()), move || tools(narrow))),
                )
        }),
    )
}

/// What to do first.
fn nothing_yet(c: Cart, narrow: bool) -> impl IntoElement {
    let words = ui::empty(
        icons::SCAN_BARCODE,
        || t!("checkout.scan_the_first_item"),
        move || {
            if narrow {
                t!("checkout.or_press_it_on_the_left")
            } else {
                t!("checkout.or_find_it_by_name")
            }
        },
    )
    // The items are not in sight: the way to them is as large as a finger.
    .children((!narrow).then(|| {
        ui::icon_button(
            Kind::Secondary,
            icons::LAYOUT_GRID,
            || t!("checkout.quick_items"),
            move || c.toggle_items(),
        )
        .min_h(ui::tall_height)
        .mt_4()
    }));
    if narrow { view() } else { ui::card() }.flex_1().child(words)
}

/// The line that was scanned or chosen last, large: whether it was the right one shows from an
/// arm's length away. `narrow`: its name has the width to itself, and the rest stands under it.
fn newest(c: Cart, narrow: Memo<bool>) -> impl IntoElement {
    let line = computed(move || c.chosen_line());
    dynamic(move || {
        let id = line.with(|l| l.as_ref().map(|l| l.line_id))?;
        let first = line.with_untracked(|l| l.as_ref().map(|l| l.look))?;
        Some(untracked(|| {
            let store = c.till;
            let last = stored(line.get());
            // The last one stays while the next is on its way.
            let now = computed(move || {
                if let Some(l) = line.get().filter(|l| l.line_id == id) {
                    last.with(|kept| *kept = Some(l));
                }
                last.with(|l| l.clone())
            });
            let read =
                move |f: &dyn Fn(&CartLineDto) -> String| now.with(|l| l.as_ref().map(f).unwrap_or_default());
            let can = computed(move || now.with(|l| l.as_ref().is_some_and(steps)));
            let look = move || now.with(|l| l.as_ref().map_or(first, |l| l.look));
            let words = move || {
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_1()
                    .child(
                        ui::title(move || read(&|l| ui::unbroken(&full_name(&l.name, &l.label))))
                            .number_of_lines(2),
                    )
                    .child(
                        ui::muted(move || {
                            read(&|l| format!("{} × {}", amount(l), store.money(l.unit_price)))
                        })
                        .tabular_nums(),
                    )
            };
            let stepper = move || {
                when(can, move || {
                    ui::row()
                        .gap_2()
                        .child(
                            ui::round_button(
                                ui::Round::Quiet,
                                icons::MINUS,
                                || t!("checkout.one_fewer"),
                                move || c.step(id, -1),
                            )
                            .size(|| px(48.0))
                            .focusable(false),
                        )
                        .child(
                            ui::sized(ui::figure(move || read(&amount)), 20.0)
                                .font_weight(FontWeight::BOLD)
                                .min_w(px(44.0))
                                .text_center(),
                        )
                        .child(
                            ui::round_button(
                                ui::Round::Filled,
                                icons::PLUS,
                                || t!("checkout.one_more"),
                                move || c.step(id, 1),
                            )
                            .size(|| px(48.0))
                            .focusable(false),
                        )
                })
            };
            let total = move |size: f32| ui::big(move || read(&|l| store.money(l.total)), size);
            ui::card()
                .bind_motion(&motion().entering(ui::arrives()))
                .p_3()
                .child(
                    when(narrow, move || {
                        view()
                            .gap_3()
                            .child(
                                ui::row()
                                    .gap_3()
                                    .child(ui::picture(look, ui::Slot::Large))
                                    .child(words()),
                            )
                            .child(
                                ui::row()
                                    .justify_between()
                                    .gap_2()
                                    .child(stepper())
                                    .child(total(26.0)),
                            )
                    })
                    .otherwise(move || {
                        ui::row()
                            .gap_5()
                            .pr_3()
                            .child(ui::picture(look, ui::Slot::Huge))
                            .child(words().child(view().mt_1().child(stepper())))
                            .child(total(32.0))
                    }),
                )
                .into_element()
        }))
    })
}

fn header(reduced: Memo<bool>) -> impl IntoElement {
    let cell = |w: f32, says: fn() -> String| ui::caption(says).w(px(w)).text_right();
    view().child(
        ui::row()
            .px_4()
            .min_h(px(40.0))
            .gap_3()
            .border_b_1()
            .border_color(move || theme().border)
            .accessibility_elements_hidden(true)
            .child(ui::caption(|| t!("common.item")).flex_1().pl(px(60.0)))
            .child(ui::caption(|| t!("common.qty")).w(px(QUANTITY)).text_center())
            .child(cell(PRICE, || t!("common.price")))
            .child(when(reduced, move || cell(DISCOUNT, || t!("common.discount"))))
            .child(cell(TOTAL, || t!("common.total"))),
    )
}

fn row(c: Cart, line: Memo<CartLineDto>, (narrow, reduced): (Memo<bool>, Memo<bool>)) -> impl IntoElement {
    let id = untracked(|| line.with(|l| l.line_id));
    let on = computed(move || c.chosen() == Some(id));
    let flash = computed(move || c.flashes(id));
    let here = element_ref();
    // The chosen line stays in sight.
    effect(move || {
        if on.get() {
            spawn(async move {
                next_frame().await;
                here.reveal(
                    RevealOptions::default()
                        .vertical(ScrollAlignment::Nearest)
                        .animated(false),
                );
            });
        }
    });
    let editing = move |field: Field| computed(move || c.editing() == Some((id, field)));
    let editing = (editing(Field::Quantity), editing(Field::Discount));
    let store = c.till;
    // A line that has just come slides in; the others stand where they stood.
    let coming = motion();
    let coming = if untracked(|| flash.get()) {
        coming.entering(ui::arrives())
    } else {
        coming
    };
    // What goes on an item stands under it.
    let extra = untracked(|| line.with(|l| l.extra_of.is_some()));
    let frame = view()
        .element_ref(&here)
        .bind_motion(&coming)
        .role(AccessibilityRole::Group)
        .label(move || {
            line.with(|l| {
                SharedString::from(format!(
                    "{}, {} × {}, {}",
                    full_name(&l.name, &l.label),
                    amount(l),
                    store.money(l.unit_price),
                    store.money(l.total)
                ))
            })
        })
        .accessibility_state(move || AccessibilityState {
            selected: on.get(),
            ..AccessibilityState::default()
        })
        .focusable(false)
        .on_press(move || c.choose(id))
        .flex_row()
        .items_center()
        .gap_3()
        .p_2()
        .min_h(px(if extra { 48.0 } else { 68.0 }))
        .rounded(px(16.0));
    ui::eased(frame, ui::Pace::Fast)
        .hover(move |s| s.bg(move || if on.get() { ui::selected() } else { theme().muted }))
        .style_when(on, |s| s.bg(ui::selected))
        .style_when(flash, |s| s.bg(move || Tone::Good.soft()))
        .child(
            when(narrow, move || beside(line, extra, ui::Slot::Large))
                .otherwise(move || beside(line, extra, ui::Slot::Medium)),
        )
        .child(
            when(narrow, move || stacked(c, line, on, id, editing))
                .otherwise(move || columns(c, line, on, id, (editing, reduced))),
        )
}

/// The product's picture; an extra has a plus in its place.
fn beside(line: Memo<CartLineDto>, extra: bool, slot: ui::Slot) -> AnyElement {
    if extra {
        let wide = if slot == ui::Slot::Large { 56.0 } else { 44.0 };
        return view()
            .w(px(wide))
            .items_end()
            .child(ui::quiet_icon(icons::PLUS))
            .into_element();
    }
    ui::picture(move || line.with(|l| l.look), slot).into_element()
}

type Editing = (Memo<bool>, Memo<bool>);

/// The name over what it is made of; the total over the quantity.
fn stacked(c: Cart, line: Memo<CartLineDto>, on: Memo<bool>, id: CartLineId, editing: Editing) -> View {
    let (quantity, discount) = editing;
    let store = c.till;
    let made_of = computed(move || {
        line.with(|l| {
            let off = off(&l.line_discount, &store.money(l.own_discount));
            if off.is_empty() {
                store.money(l.unit_price)
            } else {
                format!("{} · {off}", store.money(l.unit_price))
            }
        })
    });
    view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(name(c, line, id))
                .child(
                    when(discount, move || discount_input(c, line)).otherwise(move || {
                        ui::row()
                            .flex_wrap()
                            .gap_x(px(8.0))
                            .child(ui::caption(move || made_of.get()).tabular_nums())
                            .child(stock_left(line))
                    }),
                )
                .child(order::asked_for(c, line)),
        )
        .child(
            view()
                .items_end()
                .gap(px(4.0))
                .child(ui::figure(move || line.with(|l| store.money(l.total))).font_weight(FontWeight::BOLD))
                .child(
                    when(quantity, move || quantity_input(c, line))
                        .otherwise(move || quantity_cell(c, line, on, id)),
                ),
        )
}

/// Each figure under its heading.
fn columns(
    c: Cart,
    line: Memo<CartLineDto>,
    on: Memo<bool>,
    id: CartLineId,
    (editing, reduced): (Editing, Memo<bool>),
) -> View {
    let (quantity, discount) = editing;
    let store = c.till;
    view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(name(c, line, id))
                .child(stock_left(line))
                .child(order::asked_for(c, line)),
        )
        .child(
            view()
                .w(px(QUANTITY))
                .flex_row()
                .items_center()
                .justify_center()
                .child(
                    when(quantity, move || quantity_input(c, line))
                        .otherwise(move || quantity_cell(c, line, on, id)),
                ),
        )
        .child(
            view()
                .w(px(PRICE))
                .items_end()
                .child(ui::figure(move || line.with(|l| store.money(l.unit_price)))),
        )
        .child(when(reduced, move || {
            view().w(px(DISCOUNT)).items_end().child(
                when(discount, move || discount_input(c, line)).otherwise(move || {
                    ui::figure(move || line.with(|l| off(&l.line_discount, &store.money(l.own_discount))))
                        .text_color(move || Tone::Good.ink())
                }),
            )
        }))
        .child(
            ui::figure(move || line.with(|l| store.money(l.total)))
                .w(px(TOTAL))
                .text_right()
                .font_weight(FontWeight::BOLD),
        )
}

fn quantity_input(c: Cart, line: Memo<CartLineDto>) -> impl IntoElement {
    cell_input(
        c,
        move || t!("checkout.quantity_for_name", name = line.with(|l| l.name.clone())),
        untracked(|| line.with(|l| money::quantity(l.quantity).replace(',', ""))),
    )
}

fn discount_input(c: Cart, line: Memo<CartLineDto>) -> impl IntoElement {
    cell_input(
        c,
        move || {
            t!(
                "checkout.discount_percent_for_name",
                name = line.with(|l| l.name.clone())
            )
        },
        untracked(|| line.with(|l| percent(l.line_discount.as_ref()))),
    )
}

/// The name and what is special about the line.
fn name(c: Cart, line: Memo<CartLineDto>, id: CartLineId) -> impl IntoElement {
    let repriced = computed(move || c.read(|c| c.repriced_lines.contains(&id)).unwrap_or(false));
    view().child(
        ui::row()
            .flex_wrap()
            .gap_x(px(8.0))
            .child(
                ui::strong(move || line.with(|l| ui::unbroken(&full_name(&l.name, &l.label))))
                    .number_of_lines(2)
                    .flex_shrink(1.0),
            )
            .child(when(repriced, || {
                ui::badge(Tone::Warning, || t!("checkout.price_changed"))
            }))
            .child(dynamic(move || {
                let says = line.with(|l| {
                    let off = c.till.money(l.own_discount);
                    l.deal.as_ref().map(|deal| format!("{deal} · −{off}"))
                })?;
                Some(ui::badge(Tone::Good, says).into_element())
            }))
            .child(when(
                move || c.till.manages() && line.with(|l| l.below_cost.is_some()),
                || ui::badge(Tone::Warning, || t!("checkout.below_cost")),
            ))
            .child(when(
                move || line.with(|l| l.price_overridden),
                || ui::badge(Tone::Neutral, || t!("checkout.own_price")),
            ))
            .child(when(
                move || line.with(|l| l.scale_label.is_some()),
                || ui::badge(Tone::Neutral, || t!("checkout.scale_label")),
            )),
    )
}

/// The cart holds more than there is. Selling it anyway is the shop's choice.
fn stock_left(line: Memo<CartLineDto>) -> impl IntoElement {
    let short = computed(move || line.with(|l| l.only_in_stock));
    when(
        move || short.with(Option::is_some),
        move || {
            ui::toned(Tone::Warning, move || {
                let left = short.get().unwrap_or_default();
                if money::none_left(left) {
                    t!("checkout.none_in_stock")
                } else {
                    t!("checkout.only_qty_in_stock", qty = money::quantity(left))
                }
            })
            .text_size(|| px(12.5))
        },
    )
}

/// The quantity between one fewer and one more, on every line, so that a tap is enough.
fn quantity_cell(c: Cart, line: Memo<CartLineDto>, on: Memo<bool>, id: CartLineId) -> impl IntoElement {
    let buttons = computed(move || line.with(steps) && !(c.paying() || c.done()));
    let step = move |look: ui::Round, src: ImageAsset, name: fn() -> String, delta: i64| {
        when(buttons, move || {
            ui::round_button(look, src, name, move || c.step(id, delta))
                .focusable(false)
                // The chosen line is tinted itself.
                .style_when(on, |s| s.bg(move || theme().card))
        })
    };
    ui::row()
        .gap(px(2.0))
        .child(step(
            ui::Round::Quiet,
            icons::MINUS,
            || t!("checkout.one_fewer"),
            -1,
        ))
        .child(
            view()
                .min_w(px(36.0))
                .min_h(ui::snug_height)
                .px_1()
                .justify_center()
                .rounded(px(10.0))
                .focusable(false)
                .on_press(move || {
                    if untracked(|| on.get()) && untracked(|| !(c.paying() || c.done())) {
                        c.edit_quantity(id);
                    } else {
                        c.choose(id);
                    }
                })
                .child(
                    ui::figure(move || line.with(amount))
                        .font_weight(FontWeight::BOLD)
                        .text_center(),
                ),
        )
        .child(step(ui::Round::Soft, icons::PLUS, || t!("checkout.one_more"), 1))
}

/// A number being changed in its place: Enter keeps it, Escape or going elsewhere does not.
fn cell_input(c: Cart, label: impl Fn() -> String + 'static, now: String) -> impl IntoElement {
    c.begin_draft(now);
    let draft = c.draft();
    ui::told_box(label, true, move || draft.get(), move |next| draft.set(next))
        .keyboard_type(KeyboardType::Decimal)
        .select_text_on_focus(true)
        .auto_focus(true)
        .on_submit(ui::entered(move |typed| {
            c.finish_editing(typed);
            c.rest();
        }))
        .on_blur(move || c.stop_editing())
        .w(px(108.0))
        .min_h(ui::snug_height)
        .text_right()
        .tabular_nums()
}

type Words = fn() -> String;

/// What can be done with the chosen line, each with its key.
fn tools(narrow: bool) -> impl IntoElement {
    let c = cart();
    let line = computed(move || c.chosen_line());
    let none = move || line.with(Option::is_none);
    let tool = move |src: ImageAsset,
                     // In full, and as the one word there is room for.
                     (name, word): (Words, Words),
                     key: Option<&'static str>,
                     act: fn(Cart, CartLineId)| {
        let act = move || {
            if let Some(id) = untracked(|| c.chosen()) {
                act(c, id);
            }
        };
        // The bill and a phone have room for all of them only with the words under the icons.
        when(
            move || narrow || phone(),
            move || {
                ui::stacked_button(src, word, act)
                    .accessibility_label(move || Some(SharedString::from(name())))
                    .disabled(none)
                    .flex_1()
            },
        )
        .otherwise(move || {
            ui::icon_button(Kind::Soft, src, name, act)
                .disabled(none)
                .children(key.and_then(ui::hint))
        })
    };
    view().child(
        ui::row()
            .flex_wrap()
            .gap_2()
            .px_4()
            .py_2()
            .role(AccessibilityRole::Toolbar)
            .label(|| SharedString::from(t!("checkout.this_line")))
            .child(tool(
                icons::PENCIL,
                (|| t!("common.quantity"), || t!("common.quantity")),
                Some("f3"),
                |c, id| c.edit_quantity(id),
            ))
            .child(tool(
                icons::PERCENT,
                (|| t!("common.discount"), || t!("common.discount")),
                Some("f4"),
                |c, id| c.edit_discount(id),
            ))
            .child(tool(
                icons::TAG,
                (|| t!("checkout.change_price"), || t!("common.price")),
                Some("shift+f8"),
                |c, id| c.ask(Ask::Price(id)),
            ))
            .child(when(
                move || order::takes(c),
                move || {
                    tool(
                        icons::MESSAGE_SQUARE_TEXT,
                        (|| t!("orders.note_and_extras"), || t!("orders.extras")),
                        Some("mod+e"),
                        |c, id| c.dish(id),
                    )
                },
            ))
            .child(when(
                move || {
                    c.weighs()
                        && line.with(|l| {
                            l.as_ref()
                                .is_some_and(|l| by_weight(l.unit) && l.scale_label.is_none())
                        })
                },
                move || {
                    tool(
                        icons::SCALE,
                        (|| t!("checkout.weigh"), || t!("checkout.weigh")),
                        Some("shift+f3"),
                        |c, id| c.weigh_again(id),
                    )
                },
            ))
            .child(when(move || !(narrow || phone()), ui::spacer))
            .child(tool(
                icons::TRASH_2,
                (|| t!("common.remove"), || t!("common.remove")),
                Some("delete"),
                |c, id| c.remove(id),
            )),
    )
}

/// How much of it, with its unit when it is not sold by the piece.
pub fn amount(l: &CartLineDto) -> String {
    let n = money::quantity(l.quantity);
    if l.unit == Unit::Ea {
        n
    } else {
        format!("{n} {}", unit_name(l.unit))
    }
}

fn percent(d: Option<&DiscountDto>) -> String {
    match d {
        Some(DiscountDto::Percent { rate_ppm, .. }) => money::ppm_to_percent(*rate_ppm),
        _ => String::new(),
    }
}

/// "−12.00 (10%)", or nothing.
fn off(d: &Option<DiscountDto>, amount: &str) -> String {
    match d {
        None => String::new(),
        Some(DiscountDto::Percent { rate_ppm, .. }) => {
            format!("−{amount} ({}%)", money::ppm_to_percent(*rate_ppm))
        }
        Some(DiscountDto::Fixed { .. }) => format!("−{amount}"),
    }
}

/// The short form printed on shelves and receipts; it is the same in every language.
fn unit_name(unit: Unit) -> &'static str {
    match unit {
        Unit::Ea => "ea",
        Unit::Kg => "kg",
        Unit::G => "g",
        Unit::L => "l",
        Unit::Ml => "ml",
        Unit::M => "m",
        Unit::Cm => "cm",
        Unit::Box => "box",
        Unit::Pack => "pack",
    }
}
