//! The cart: one row per line. The chosen row is what F3, F4, Delete and the number pad's + and −
//! act on; its quantity has buttons beside it.

use super::cart::{Ask, Cart, Field, by_weight, cart, steps};
use super::find::full_name;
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

const QUANTITY: f32 = 136.0;
const PRICE: f32 = 104.0;
const DISCOUNT: f32 = 128.0;
const TOTAL: f32 = 116.0;

pub fn lines() -> impl IntoElement {
    let c = cart();
    let empty = computed(move || c.empty());
    // The list's own width: the sidebar and the payment beside it take what they like. Until it
    // is known the stacked form, which fits anywhere.
    let room = signal(0.0_f32);
    let narrow = computed(move || room.get() < COLUMNS);
    let measured = move |at: &Bounds<Points>| room.set(at.size.width.0);
    view().flex_1().min_h(px(0.0)).on_layout(measured).child(
        when(empty, move || {
            when(
                move || c.loaded(),
                || {
                    ui::empty(
                        icons::SCAN_BARCODE,
                        || t!("checkout.scan_the_first_item"),
                        || t!("checkout.or_find_it_by_name"),
                    )
                },
            )
            .otherwise(ui::loading)
        })
        .otherwise(move || {
            view()
                .flex_1()
                .min_h(px(0.0))
                .child(when(move || !narrow.get(), header))
                .child(
                    ui::scroller().flex_1().child(
                        view()
                            .px_2()
                            .pb_2()
                            .role(AccessibilityRole::List)
                            .label(|| SharedString::from(t!("checkout.cart_lines")))
                            .child(each(
                                move || c.lines(),
                                |l| l.line_id,
                                move |line, _| row(c, computed(move || line.get()), narrow),
                            )),
                    ),
                )
                .child(when(move || !(c.paying() || c.done()), tools))
        }),
    )
}

fn header() -> impl IntoElement {
    let cell = |w: f32, says: fn() -> String| ui::caption(says).w(px(w)).text_right();
    view()
        .child(
            ui::row()
                .px(px(20.0))
                .min_h(px(28.0))
                .gap_3()
                .accessibility_elements_hidden(true)
                .child(ui::caption(|| t!("common.item")).flex_1())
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
    let (quantity, discount) = (editing(Field::Quantity), editing(Field::Discount));
    let store = c.till;
    view()
        .element_ref(&here)
        .role(AccessibilityRole::Group)
        .label(move || {
            line.with(|l| {
                SharedString::from(format!(
                    "{}, {} × {}, {}",
                    full_name(&l.name, &l.label),
                    amount(l),
                    store.money(&l.unit_price_minor),
                    store.money(&l.total_minor)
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
        .px_3()
        .py_1()
        .min_h(px(48.0))
        .rounded(px(8.0))
        .hover(move |s| s.bg(move || if on.get() { ui::selected() } else { theme().muted }))
        .style_when(on, |s| s.bg(ui::selected))
        .style_when(flash, |s| s.bg(move || Tone::Good.soft()))
        .child(name(c, line, id, narrow))
        .child(
            view()
                .w(px(QUANTITY))
                .flex_row()
                .items_center()
                .justify_end()
                .child(
                    when(quantity, move || {
                        cell_input(
                            c,
                            move || t!("checkout.quantity_for_name", name = line.with(|l| l.name.clone())),
                            untracked(|| line.with(|l| money::quantity(&l.quantity_milli).replace(',', ""))),
                        )
                    })
                    .otherwise(move || quantity_cell(c, line, on, id, narrow)),
                ),
        )
        .child(when(
            move || !narrow.get(),
            move || {
                view()
                    .w(px(PRICE))
                    .items_end()
                    .child(ui::figure(move || line.with(|l| store.money(&l.unit_price_minor))).text_sm())
            },
        ))
        .child(when(
            move || !narrow.get() || discount.get(),
            move || {
                view().w(px(DISCOUNT)).items_end().child(
                    when(discount, move || {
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
                    })
                    .otherwise(move || {
                        ui::figure(move || {
                            line.with(|l| off(&l.line_discount, &store.money(&l.discount_minor)))
                        })
                        .text_sm()
                        .text_color(move || Tone::Good.ink())
                    }),
                )
            },
        ))
        .child(
            ui::figure(move || line.with(|l| store.money(&l.total_minor)))
                .w(move || px(if narrow.get() { 96.0 } else { TOTAL }))
                .text_right()
                .font_weight(FontWeight::MEDIUM),
        )
}

/// The name, what is special about the line, and on narrow screens its price.
fn name(c: Cart, line: Memo<CartLineDto>, id: CartLineId, narrow: Memo<bool>) -> impl IntoElement {
    let store = c.till;
    let short = computed(move || line.with(|l| l.only_in_stock_milli.clone()));
    let repriced = computed(move || c.read(|c| c.repriced_lines.contains(&id)).unwrap_or(false));
    view()
        .flex_1()
        .min_w(px(0.0))
        .child(
            ui::row()
                .gap_2()
                .child(
                    ui::body(move || line.with(|l| full_name(&l.name, &l.label)))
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
        .child(when(
            move || narrow.get(),
            move || {
                ui::caption(move || {
                    line.with(|l| {
                        let price = store.money(&l.unit_price_minor);
                        match off(&l.line_discount, &store.money(&l.discount_minor)) {
                            s if s.is_empty() => price,
                            s => format!("{price} · {s}"),
                        }
                    })
                })
            },
        ))
        .child(when(
            move || short.with(Option::is_some),
            move || {
                ui::toned(Tone::Warning, move || {
                    let left = short.get().unwrap_or_default();
                    if money::none_left(&left) {
                        t!("checkout.none_in_stock")
                    } else {
                        t!("checkout.only_qty_in_stock", qty = money::quantity(&left))
                    }
                })
                .text_xs()
            },
        ))
}

fn quantity_cell(
    c: Cart,
    line: Memo<CartLineDto>,
    on: Memo<bool>,
    id: CartLineId,
    narrow: Memo<bool>,
) -> impl IntoElement {
    let buttons = computed(move || on.get() && line.with(steps) && !(c.paying() || c.done()));
    let side = if ui::touch() { 44.0 } else { 32.0 };
    // The number stays in its place when the buttons come and go; on a phone the name takes it.
    let slot = move |src: ImageAsset, name: fn() -> String, delta: i64| {
        let shown = move || buttons.get() || !narrow.get();
        view()
            .h(px(side))
            .w(move || px(if shown() { side } else { 0.0 }))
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
                .min_w(px(40.0))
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
                .child(ui::figure(move || line.with(amount)).text_sm().text_center()),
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
fn tools() -> impl IntoElement {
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
            // A phone has room for all of them only with the words under the icons.
            when(phone, move || {
                ui::stacked_button(src, name, act).disabled(none).flex_1()
            })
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
            .child(when(|| !phone(), ui::spacer))
            .child(tool(
                icons::TRASH_2,
                || t!("common.remove"),
                Some("delete"),
                |c, id| c.remove(id),
            )),
    )
}

/// The quantity with its unit, which pieces do not need.
fn amount(l: &CartLineDto) -> String {
    let n = money::quantity(&l.quantity_milli);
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
