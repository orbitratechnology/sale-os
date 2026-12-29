//! The cart: one row per line. The chosen row is what F3, F4, Delete and the number pad's + and −
//! act on; its quantity has buttons beside it.

use super::cart::{Ask, Cart, Field, by_weight, cart, steps};
use super::find::full_name;
use crate::till::money;
use crate::till::shell::phone;
use crate::ui::{self, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::catalog::Unit;
use pos_domain::{CartLineId, Quantity};
use pos_runtime::dto::{CartLineDto, DiscountDto};

/// In a list narrower than this the price and the discount stand under the name: beside the
/// columns a name needs 200 points, or it breaks into single words.
const COLUMNS: f32 = 770.0;

const QUANTITY: f32 = 136.0;
const PRICE: f32 = 104.0;
const DISCOUNT: f32 = 128.0;
const TOTAL: f32 = 116.0;

/// The lines, and under them what can be done with the chosen one. `narrow`: they stand in the
/// bill, beside the items; else they take the window's width, and their own once it is known.
pub fn lines(narrow: bool) -> impl IntoElement {
    let c = cart();
    let empty = computed(move || c.empty());
    let room = signal(if narrow || phone() { 0.0_f32 } else { COLUMNS });
    let stacked = computed(move || room.get() < COLUMNS);
    let measured = move |at: &Bounds<Points>| room.set(at.size.width.0);
    view().flex_1().min_h(px(0.0)).on_layout(measured).child(
        when(empty, move || {
            when(
                move || c.loaded(),
                move || {
                    ui::empty(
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
                        .min_h(ui::tall_height())
                        .mt_4()
                    }))
                },
            )
            .otherwise(ui::loading)
        })
        .otherwise(move || {
            view()
                .flex_1()
                .min_h(px(0.0))
                .child(when(move || !stacked.get(), header))
                .child(
                    ui::scroller().flex_1().child(
                        view()
                            .px_2()
                            .py_1()
                            .role(AccessibilityRole::List)
                            .label(|| SharedString::from(t!("checkout.cart_lines")))
                            .child(each(
                                move || c.lines(),
                                |l| l.line_id,
                                move |line, _| row(c, computed(move || line.get()), stacked),
                            )),
                    ),
                )
                .child(when(move || !(c.paying() || c.done()), move || tools(narrow)))
        }),
    )
}

fn header() -> impl IntoElement {
    let cell = |w: f32, says: fn() -> String| ui::caption(says).w(px(w)).text_right();
    view()
        .child(
            ui::row()
                .px_4()
                .min_h(px(28.0))
                .gap_3()
                .accessibility_elements_hidden(true)
                .child(ui::caption(|| t!("common.item")).flex_1().pl(px(52.0)))
                .child(
                    ui::caption(|| t!("common.qty"))
                        .w(px(QUANTITY))
                        .pl(px(QUANTITY - 72.0))
                        .pr(px(32.0))
                        .text_center(),
                )
                .child(cell(PRICE, || t!("common.price")))
                .child(cell(DISCOUNT, || t!("common.discount")))
                .child(cell(TOTAL, || t!("common.total"))),
        )
        .child(ui::rule().mb_1())
}

fn row(c: Cart, line: Memo<CartLineDto>, narrow: Memo<bool>) -> impl IntoElement {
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
        .px_2()
        .py_1()
        .min_h(px(48.0))
        .rounded(px(8.0));
    ui::eased(frame, ui::Pace::Fast)
        .hover(move |s| s.bg(move || if on.get() { ui::selected() } else { theme().muted }))
        .style_when(on, |s| s.bg(ui::selected))
        .style_when(flash, |s| s.bg(move || Tone::Good.soft()))
        .child(ui::picture(move || line.with(|l| l.look), ui::Slot::Medium))
        .child(
            when(narrow, move || stacked(c, line, on, id, editing))
                .otherwise(move || columns(c, line, on, id, editing)),
        )
}

type Editing = (Memo<bool>, Memo<bool>);

/// The name over what it is made of; the total over the quantity.
fn stacked(c: Cart, line: Memo<CartLineDto>, on: Memo<bool>, id: CartLineId, editing: Editing) -> View {
    let (quantity, discount) = editing;
    let store = c.till;
    // One piece at its price says nothing the total does not.
    let made_of = computed(move || {
        line.with(|l| {
            let off = off(&l.line_discount, &store.money(l.discount));
            let plain = l.quantity == Quantity::from_milli(1000) && off.is_empty() && !l.price_overridden;
            match (plain, off.is_empty()) {
                (true, _) => String::new(),
                (_, true) => store.money(l.unit_price),
                _ => format!("{} · {off}", store.money(l.unit_price)),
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
                        when(
                            move || made_of.with(|m| !m.is_empty()),
                            move || ui::caption(move || made_of.get()).tabular_nums(),
                        )
                    }),
                )
                .child(stock_left(line)),
        )
        .child(
            view()
                .items_end()
                .gap(px(2.0))
                .child(
                    ui::figure(move || line.with(|l| store.money(l.total)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .pr(px(6.0)),
                )
                .child(
                    when(quantity, move || quantity_input(c, line))
                        .otherwise(move || quantity_cell(c, line, on, id, true)),
                ),
        )
}

/// Each figure under its heading.
fn columns(c: Cart, line: Memo<CartLineDto>, on: Memo<bool>, id: CartLineId, editing: Editing) -> View {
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
                .child(stock_left(line)),
        )
        .child(
            view()
                .w(px(QUANTITY))
                .flex_row()
                .items_center()
                .justify_end()
                .child(
                    when(quantity, move || quantity_input(c, line))
                        .otherwise(move || quantity_cell(c, line, on, id, false)),
                ),
        )
        .child(
            view()
                .w(px(PRICE))
                .items_end()
                .child(ui::figure(move || line.with(|l| store.money(l.unit_price)))),
        )
        .child(view().w(px(DISCOUNT)).items_end().child(
            when(discount, move || discount_input(c, line)).otherwise(move || {
                ui::figure(move || line.with(|l| off(&l.line_discount, &store.money(l.discount))))
                    .text_color(move || Tone::Good.ink())
            }),
        ))
        .child(
            ui::figure(move || line.with(|l| store.money(l.total)))
                .w(px(TOTAL))
                .text_right()
                .font_weight(FontWeight::SEMIBOLD),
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
                ui::strong(move || line.with(|l| full_name(&l.name, &l.label)))
                    .number_of_lines(2)
                    .flex_shrink(1.0),
            )
            .child(when(repriced, || {
                ui::badge(Tone::Warning, || t!("checkout.price_changed"))
            }))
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
            .text_xs()
        },
    )
}

/// The quantity between one fewer and one more. In the bill every line has the two buttons, so
/// that a tap is enough; in the wide list only the chosen one, and the numbers stay in line.
fn quantity_cell(
    c: Cart,
    line: Memo<CartLineDto>,
    on: Memo<bool>,
    id: CartLineId,
    always: bool,
) -> impl IntoElement {
    let buttons = computed(move || (always || on.get()) && line.with(steps) && !(c.paying() || c.done()));
    let side = if ui::touch() { 44.0 } else { 32.0 };
    let slot = move |src: ImageAsset, name: fn() -> String, delta: i64| {
        view()
            .h(px(side))
            .w(move || px(if buttons.get() || !always { side } else { 0.0 }))
            .child(when(buttons, move || {
                ui::tool_button(src, name, move || c.step(id, delta))
                    .min_h(px(side))
                    .size(px(side))
                    .focusable(false)
            }))
    };
    ui::row()
        .child(slot(icons::MINUS, || t!("checkout.one_fewer"), -1))
        .child(
            view()
                .min_w(px(32.0))
                .min_h(px(side))
                .px_1()
                .justify_center()
                .rounded(px(6.0))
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
                        .font_weight(FontWeight::MEDIUM)
                        .text_center(),
                ),
        )
        .child(slot(icons::PLUS, || t!("checkout.one_more"), 1))
}

/// A number being changed in its place: Enter keeps it, Escape or going elsewhere does not.
fn cell_input(c: Cart, label: impl Fn() -> String + 'static, now: String) -> impl IntoElement {
    ui::text_box(label)
        .default_value(now)
        .keyboard_type(KeyboardType::Decimal)
        .select_text_on_focus(true)
        .auto_focus(true)
        .on_submit(move |typed: &str| {
            c.finish_editing(typed);
            c.rest();
        })
        .on_blur(move || c.stop_editing())
        .w(px(96.0))
        .min_h(px(32.0))
        .text_right()
        .tabular_nums()
}

/// What can be done with the chosen line, each with its key.
fn tools(narrow: bool) -> impl IntoElement {
    let c = cart();
    let line = computed(move || c.chosen_line());
    let none = move || line.with(Option::is_none);
    let tool =
        move |src: ImageAsset, name: fn() -> String, key: Option<&'static str>, act: fn(Cart, CartLineId)| {
            let act = move || {
                if let Some(id) = untracked(|| c.chosen()) {
                    act(c, id);
                }
            };
            // The bill and a phone have room for all of them only with the words under the icons.
            when(
                move || narrow || phone(),
                move || ui::stacked_button(src, name, act).disabled(none).flex_1(),
            )
            .otherwise(move || {
                ui::icon_button(Kind::Ghost, src, name, act)
                    .disabled(none)
                    .children(key.and_then(ui::hint))
            })
        };
    view().child(ui::rule()).child(
        ui::row()
            .flex_wrap()
            .gap_1()
            .px_3()
            .py_1()
            .role(AccessibilityRole::Toolbar)
            .label(|| SharedString::from(t!("checkout.this_line")))
            .child(tool(
                icons::PENCIL,
                || t!("common.quantity"),
                Some("f3"),
                |c, id| c.edit_quantity(id),
            ))
            .child(tool(
                icons::PERCENT,
                || t!("common.discount"),
                Some("f4"),
                |c, id| c.edit_discount(id),
            ))
            .child(tool(
                icons::TAG,
                || t!("checkout.change_price"),
                None,
                |c, id| c.ask(Ask::Price(id)),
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
                        || t!("checkout.weigh"),
                        Some("shift+f3"),
                        |c, id| c.weigh_again(id),
                    )
                },
            ))
            .child(when(move || !(narrow || phone()), ui::spacer))
            .child(tool(
                icons::TRASH_2,
                || t!("common.remove"),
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
