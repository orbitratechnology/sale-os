//! Every component in every state, to look at the set as a whole (`--gallery` in debug builds).

use super::*;
use nsh_base::theme;
use nsh_core::prelude::*;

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
    let buttons = |disabled: bool| {
        row()
            .flex_wrap()
            .gap_2()
            .child(button(Kind::Primary, "Save", || ()).disabled(disabled))
            .child(button(Kind::Secondary, "Cancel", || ()).disabled(disabled))
            .child(icon_button(Kind::Ghost, icons::PRINTER, "Print", || ()).disabled(disabled))
            .child(button(Kind::Danger, "Void sale", || ()).disabled(disabled))
            .child(
                icon_button(Kind::Pay, icons::BANKNOTE, "Pay", || ())
                    .disabled(disabled)
                    .child(hint("F9")),
            )
            .child(tool_button(icons::SETTINGS, || "Settings".into(), || ()).disabled(disabled))
    };
    scroll().flex_1().bg(move || theme().background).child(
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
            .child(
                row()
                    .items_start()
                    .gap_4()
                    .child(
                        field(
                            "Name",
                            || Some("Shown on the receipt.".into()),
                            none,
                            text_input(|| "Name".into(), name),
                        )
                        .flex_1(),
                    )
                    .child(
                        field(
                            "Price",
                            none,
                            || Some("Enter a price above zero.".into()),
                            number_text(|| "Price".into(), amount),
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
            .child(card().h(px(180.0)).child(empty(
                icons::PACKAGE,
                "No products yet",
                "Add one, or import a CSV file.",
            ))),
    )
}
