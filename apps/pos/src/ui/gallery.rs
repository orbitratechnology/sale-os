//! Every component in every state, to look at the set as a whole (`--gallery` in debug builds).

use super::Slot;
use super::*;
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::catalog::{Look, Tint};

#[component]
pub fn Gallery() -> impl IntoElement {
    nsh_core::element::desktop::window().id("main").content(specimens)
}

fn specimens() -> impl IntoElement {
    let name = signal(String::from("Lanka Tea 100 g"));
    let amount = signal(String::from("1,250.00"));
    let on = signal(true);
    let unit = signal(String::from("each"));
    let tender = signal(0_u8);
    let open = signal(false);
    let look = signal(crate::look::kept());
    let finding = signal(false);
    Overlays::provide();
    let buttons = |disabled: bool| {
        row()
            .flex_wrap()
            .gap_2()
            .child(button(Kind::Primary, "Save", || ()).disabled(disabled))
            .child(button(Kind::Secondary, "Cancel", || ()).disabled(disabled))
            .child(icon_button(Kind::Ghost, icons::PRINTER, "Print", || ()).disabled(disabled))
            .child(button(Kind::Danger, "Void sale", || ()).disabled(disabled))
            .child(icon_button(Kind::Soft, icons::PENCIL, "Edit", || ()).disabled(disabled))
            .child(tool_button(icons::SETTINGS, || "Settings".into(), || ()).disabled(disabled))
    };
    scroller().flex_1().bg(move || theme().background).child(
        view()
            .gap_5()
            .p_6()
            .max_w(px(760.0))
            .child(title("Components"))
            .child(segmented(
                move || look.get(),
                crate::look::LOOKS
                    .iter()
                    .map(|(tag, _)| {
                        let name = (*tag).to_owned();
                        (*tag, Box::new(move || name.clone()) as Box<dyn Fn() -> String>)
                    })
                    .collect(),
                move |tag| {
                    look.set(tag);
                    crate::look::choose(tag);
                },
            ))
            .child(buttons(false))
            .child(buttons(true))
            .child(presses())
            .child(
                row()
                    .items_start()
                    .gap_4()
                    .child(
                        field(
                            "Name",
                            || Some("Shown on the receipt.".into()),
                            none,
                            text_input(|| "Name".into(), Holds::Name(80), name),
                        )
                        .flex_1(),
                    )
                    .child(
                        field(
                            "Price",
                            none,
                            || Some("Enter a price above zero.".into()),
                            text_input(|| "Price".into(), Holds::Amount(2), amount),
                        )
                        .flex_1(),
                    )
                    .child(
                        field(
                            "Unit",
                            none,
                            none,
                            choice(
                                || "Unit".into(),
                                || vec![("each".into(), "Each".into()), ("kg".into(), "Kilogram".into())],
                                move || unit.get(),
                                move |v| unit.set(v),
                            ),
                        )
                        .flex_1(),
                    ),
            )
            .child(segmented(
                move || tender.get(),
                vec![
                    (0, Box::new(|| "Cash".into()) as Box<dyn Fn() -> String>),
                    (1, Box::new(|| "Card".into())),
                    (2, Box::new(|| "Split".into())),
                ],
                move |v| tender.set(v),
            ))
            .child(card().px_4().py_2().child(toggle_row(
                || "Print receipts".into(),
                || "After every sale.".into(),
                move || on.get(),
                move |v| on.set(v),
            )))
            .child(
                row()
                    .gap_2()
                    .child(badge(Tone::Neutral, "Practice"))
                    .child(badge(Tone::Good, "Paid"))
                    .child(badge(Tone::Warning, "Low"))
                    .child(badge(Tone::Danger, "Negative"))
                    .child(figure("12,480.00"))
                    .child(muted("excl. VAT")),
            )
            .child(banner(Tone::Neutral, "Practice mode: nothing here counts."))
            .child(banner(Tone::Good, "Backup saved."))
            .child(banner(Tone::Warning, "The printer is low on paper."))
            .child(banner(
                Tone::Danger,
                "The printer is not answering. Check its cable and power.",
            ))
            .child(button(Kind::Secondary, "Open a dialog", move || open.set(true)))
            .child(button(Kind::Secondary, "Open the palette", move || {
                finding.set(true)
            }))
            .child(when(finding, move || {
                let act = |name: &str, icon, key| Action {
                    group: "This sale".into(),
                    name: name.into(),
                    also: String::new(),
                    icon,
                    key,
                    run: std::rc::Rc::new(|| ()),
                };
                palette(
                    || "Commands".into(),
                    || "What do you want to do?".into(),
                    || "Nothing here has that name.".into(),
                    vec![
                        act("Pay", icons::BANKNOTE, Some("f9")),
                        act("Clear cart", icons::TRASH_2, None),
                    ],
                    move || finding.set(false),
                )
            }))
            .child(when(open, move || {
                modal(
                    || "Remove this line?".into(),
                    Width::Small,
                    move || open.set(false),
                    view()
                        .gap_4()
                        .child(body("Lanka Tea 100 g comes off the sale."))
                        .child(dialog_actions(
                            move || open.set(false),
                            button(Kind::Danger, "Remove", move || open.set(false)),
                        )),
                )
            }))
            .child(pictures())
            .child(moving())
            .child(rows())
            .child(places())
            .child(answers())
            .child(card().h(px(180.0)).child(empty(
                icons::PACKAGE,
                "No products yet",
                "Add one, or import a CSV file.",
            ))),
    )
}

/// What stands for things: products, kinds of things and people, in every size and colour.
fn pictures() -> impl IntoElement {
    let shelf = signal(0_u8);
    let part = |shape, n: u8, src, tint, name: &'static str| {
        shelf_button(
            shape,
            Mark::Icon(src, tint),
            move || name.into(),
            || Some(24),
            computed(move || shelf.get() == n),
            move || shelf.set(n),
        )
    };
    let goods = Rows::new();
    goods.all(vec![
        "Ceylon tea 200 g",
        "Bread loaf",
        "Umbrella",
        "Haircut",
        "Unnamed thing",
    ]);
    view()
        .gap_4()
        .child(
            row()
                .flex_wrap()
                .gap_2()
                .children(Tint::ALL.map(|t| mark(icons::PACKAGE, t, Slot::Medium)))
                .children(
                    [Slot::Small, Slot::Medium, Slot::Large]
                        .map(|slot| picture(|| Look::from_name("Ceylon tea"), slot)),
                )
                .child(initials(|| "Kamala Perera".into(), Slot::Medium)),
        )
        .children([Shape::Card, Shape::Pill, Shape::Row].map(|shape| {
            row()
                .gap_2()
                .child(part(shape, 0, icons::STAR, Tint::Amber, "Quick items"))
                .child(part(shape, 1, icons::LAYOUT_GRID, Tint::Blue, "All"))
        }))
        .children(
            [Faces::Gallery, Faces::Tiles, Faces::Compact, Faces::List].map(|faces| {
                view().h(px(300.0)).child(tiles(
                    || "Goods".into(),
                    goods,
                    (faces, super::Size::Medium),
                    |name: &&str| Tile {
                        look: Look::from_name(name),
                        name: (*name).into(),
                        detail: "TEA-200".into(),
                        stock: "24 in stock".into(),
                        price: "250.00".into(),
                        count: name.starts_with("Bread").then(|| Count {
                            says: "2".into(),
                            steps: true,
                        }),
                    },
                    |_| Press::Act {
                        more: std::rc::Rc::new(|| ()),
                        fewer: std::rc::Rc::new(|| ()),
                    },
                ))
            }),
        )
}

/// What is pressed most, and with a thumb.
fn presses() -> impl IntoElement {
    let on = signal(0_u8);
    let digits = signal(String::new());
    view()
        .gap_4()
        .child(main_button("Pay", || ()).child(hint("f9")))
        .child(
            row().gap_2().children(
                [Round::Quiet, Round::Soft, Round::Filled, Round::Raised]
                    .map(|look| round_button(look, icons::PLUS, || "One more".into(), || ())),
            ),
        )
        .child(row().gap_2().children(
            [(0_u8, icons::BANKNOTE, "Cash"), (1, icons::CREDIT_CARD, "Card")].map(|(n, src, name)| {
                way_button(
                    Mark::Icon(src, Tint::Green),
                    name,
                    move || name.into(),
                    || "f2",
                    computed(move || on.get() == n),
                    move || on.set(n),
                )
            }),
        ))
        .child(view().w(px(260.0)).child(number_pad(digits, || true, || 54.0)))
}

/// How high things stand, and the three movements that say what changed.
fn moving() -> impl IntoElement {
    let play = |name: &'static str, spec: fn() -> nsh_core::animation::MotionSpec| {
        let m = motion();
        view()
            .bind_motion(&m)
            .child(button(Kind::Secondary, name, move || {
                let _ = m.play(spec());
            }))
    };
    row()
        .flex_wrap()
        .gap_4()
        .children(
            [
                ("Resting", Lift::Resting),
                ("Raised", Lift::Raised),
                ("Floating", Lift::Floating),
                ("Dialog", Lift::Dialog),
            ]
            .map(|(name, lift)| lifted(card().p_4(), lift).child(body(name))),
        )
        .child(play("Arrives", arrives))
        .child(play("Pulses", pulses))
        .child(play("Refuses", refuses))
}

/// Rows: a table that scrolls, a short one with its total, and lines inside something else.
fn rows() -> impl IntoElement {
    let goods = vec![
        ("Lanka Tea 100 g", "24", "6,000.00"),
        ("Laundry soap bar", "−2", "0.00"),
        ("Total", "22", "6,000.00"),
    ];
    let columns = || {
        vec![
            column(|| "Item".into(), 160.0, |r: &(&str, &str, &str)| r.0.into()).grow(),
            column(|| "On hand".into(), 90.0, |r: &(&str, &str, &str)| r.1.into())
                .figures()
                .tone(|r| {
                    if r.1.starts_with('−') {
                        Tone::Danger
                    } else {
                        Tone::Neutral
                    }
                }),
            column(|| "Value".into(), 110.0, |r: &(&str, &str, &str)| r.2.into()).figures(),
        ]
    };
    let brief = |r: &(&str, &str, &str)| Brief {
        mark: Some(Mark::Product(Look::from_name(r.0))),
        title: r.0.into(),
        detail: format!("{} on hand", r.1),
        value: r.2.into(),
        state: r.1.starts_with('−').then(|| (Tone::Danger, "Negative".into())),
    };
    let long = Rows::new();
    long.all(goods[..2].to_vec());
    view()
        .gap_5()
        .child(
            card().h(px(160.0)).child(
                table(|| "Stock".into(), long, columns(), brief)
                    .on_open(|_| ())
                    .show(),
            ),
        )
        .child(short_table(
            || "Stock, in short".into(),
            goods.clone(),
            columns(),
            brief,
            true,
        ))
        .child(lines(|| "Items".into(), goods[..2].iter().map(brief).collect()))
}

/// Ways around, and a record beside its list.
fn places() -> impl IntoElement {
    let here = computed(|| true);
    let there = computed(|| false);
    row()
        .items_start()
        .gap_4()
        .child(
            card()
                .w(px(200.0))
                .p_2()
                .gap(px(2.0))
                .child(nav_item(icons::SCAN_BARCODE, || "Till".into(), here, None, || ()))
                .child(nav_item(
                    icons::RECEIPT,
                    || "Sales".into(),
                    there,
                    Some("f8"),
                    || (),
                ))
                .child(
                    row()
                        .gap_1()
                        .child(rail_item(
                            icons::SCAN_BARCODE,
                            || "Till".into(),
                            here,
                            None,
                            || (),
                        ))
                        .child(rail_item(
                            icons::RECEIPT,
                            || "Sales".into(),
                            there,
                            Some("f8"),
                            || (),
                        )),
                )
                .child(
                    row()
                        .gap_1()
                        .child(more_menu(|| "More".into()).child(menu_action(
                            icons::HISTORY,
                            || "Parked carts".into(),
                            || false,
                            || (),
                        )))
                        .child(named_menu(icons::DOWNLOAD, || "Export".into()).child(menu_action(
                            icons::FILE_SPREADSHEET,
                            || "Day by day".into(),
                            || false,
                            || (),
                        ))),
                ),
        )
        .child(
            card().flex_1().h(px(230.0)).child(pane(
                "R01-000012",
                None,
                || (),
                view()
                    .child(fact("Subtotal", "1,000.00"))
                    .child(sum("Total", "1,180.00")),
                pane_actions().child(button(Kind::Secondary, "Return items", || ())),
            )),
        )
}

/// Ways to answer that are not text.
fn answers() -> impl IntoElement {
    let ticked = signal(true);
    let detailed = signal(false);
    let when_ = signal(Period::today());
    let day_ = signal(None);
    view()
        .gap_4()
        .child(tick(
            || "Show on the quick grid".into(),
            move || ticked.get(),
            move |v| ticked.set(v),
        ))
        .child(nsh_base::radio_group().flex_row().gap_2().children(
            [("Simple", false), ("With details", true)].map(|(name, which)| {
                option_card(
                    move || name.into(),
                    "What it means, in a few words.",
                    computed(move || detailed.get() == which),
                    move || detailed.set(which),
                )
            }),
        ))
        .child(
            row()
                .gap_2()
                .child(period(
                    || "Dates".into(),
                    true,
                    move || when_.get(),
                    move |p| when_.set(p),
                ))
                .child(
                    view()
                        .w(px(200.0))
                        .child(day(|| "Expires".into(), || "Never".into(), day_)),
                ),
        )
        .child(progress(|| "Restoring".into(), || 40))
}
