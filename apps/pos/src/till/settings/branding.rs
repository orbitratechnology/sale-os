//! How the shop presents itself: its colour on every till, its logo, and what its customer's screen
//! says and shows. What is changed here is seen at once beside it.

use super::{Desk, business, general};
use crate::brand;
use crate::till::native::{customer, native};
use crate::till::photos;
use crate::ui::{self, Kind, Tone, icons, part, stack};
use nsh_base::{ColorPickerEvent, color_area, color_picker, color_slider, theme};
use nsh_core::prelude::*;
use pos_runtime::api;
use serde_json::Value;

/// As many pictures as the runtime keeps.
const MOST_PICTURES: usize = 10;

pub(super) fn branding(b: business::Business) -> impl IntoElement {
    view()
        .gap_6()
        .child(part(
            || t!("branding.colour"),
            general::one_of("brand.colour", colours),
        ))
        .child(part(|| t!("settings.logo"), business::logo(b)))
        // A phone or a tablet has no second screen, and the pictures stay on the till that has one.
        .child(when(
            || os().is_desktop(),
            || part(|| t!("branding.customers_screen"), screen()),
        ))
}

/// A round of each colour that is offered, the logo's, and one that the owner mixes.
fn colours(one: general::One) -> AnyElement {
    let now = move || one.value().as_str().unwrap_or("blue").to_owned();
    let keep = move |colour: &str| {
        if untracked(now) != colour {
            one.save(Value::from(colour), false);
        }
    };
    let mixing = signal(false);
    let of_the_logo = signal(None::<String>);
    let store = one.till();
    effect(move || {
        // Another logo has another colour.
        let has = store.logo().is_some();
        spawn(async move {
            let found = store
                .ask(|s| async move { api::config::business_logo_colour(&s).await })
                .await;
            of_the_logo.try_set(found.ok().flatten().filter(|_| has));
        });
    });
    ui::card()
        .p_5()
        .gap_4()
        .child(ui::swatches(now, move |c| {
            mixing.set(false);
            keep(c);
        }))
        .child(
            ui::row()
                .flex_wrap()
                .gap_2()
                .child(dynamic(move || {
                    let colour = of_the_logo.get()?;
                    let taken = colour.clone();
                    (now() != colour).then(|| {
                        ui::button(
                            Kind::Secondary,
                            || t!("branding.take_the_logos_colour"),
                            move || {
                                mixing.set(false);
                                keep(&taken);
                            },
                        )
                        .child(ui::colour_dot(colour.clone()))
                        .into_element()
                    })
                }))
                .child(when(
                    move || !mixing.get(),
                    move || {
                        ui::icon_button(
                            Kind::Ghost,
                            icons::PALETTE,
                            || t!("branding.mix_your_own"),
                            move || mixing.set(true),
                        )
                    },
                )),
        )
        .child(when(mixing, move || mixer(now, keep)))
        .child(ui::caption(|| t!("branding.colour_help")))
        .into_element()
}

/// A colour of the owner's own, from a field of shades and a rainbow. It is kept when the finger
/// lifts.
fn mixer(
    now: impl Fn() -> String + Copy + 'static,
    keep: impl Fn(&str) + Copy + 'static,
) -> impl IntoElement {
    let first = untracked(|| ui::shade(brand::hex(&now())));
    color_picker()
        .when_some(first, |p, c| p.default_value(c))
        .on_change_end(move |e: &ColorPickerEvent| {
            if let ColorPickerEvent::ChangeEnd(_, hex) = e {
                // Without what stands for how see-through it is: nothing here is.
                keep(&hex.to_lowercase().chars().take(7).collect::<String>());
            }
        })
        .child(
            view()
                .gap_4()
                .max_w(px(360.0))
                .child(
                    color_area()
                        .accessibility_label(|| Some(SharedString::from(t!("branding.shade"))))
                        .h(px(160.0))
                        .panel_class("rounded-[14px]")
                        .thumb_class("size-6 rounded-full border-[3px] border-white shadow-md")
                        .fill_thumb(true),
                )
                .child(
                    color_slider()
                        .accessibility_label(|| Some(SharedString::from(t!("branding.hue"))))
                        .h(px(28.0))
                        .track_class("h-4 rounded-full")
                        .thumb_class("size-7 rounded-full border-[3px] border-white shadow-md")
                        .fill_thumb(true),
                ),
        )
}

/// The screen that the customer sees, small, over what can be changed about it.
fn screen() -> impl IntoElement {
    let native = native();
    view()
        .gap_4()
        .child(customer::preview(native))
        .child(stack([view()
            .px_5()
            .py_2()
            .child(ui::toggle_row(
                || t!("branding.show_it_on_a_second_screen"),
                || t!("branding.show_it_help"),
                move || native.customer_screen(),
                move |on| native.show_customer_screen(on),
            ))
            .into_element()]))
        .child(general::group(&["Branding"]))
        .child(pictures())
}

/// The shop's own pictures, to add and take away.
fn pictures() -> impl IntoElement {
    let desk = Desk::new();
    let store = desk.till;
    let add = move || {
        store.start(async move {
            for (_, bytes) in photos::choose(true).await {
                let done = store
                    .ask(move |s| async move { api::display_picture_add(&s, bytes).await })
                    .await;
                if let Err(e) = done {
                    store.notices.problem(photos::complaint(&e));
                    break;
                }
            }
            store.read_brand();
        });
    };
    let full = move || store.pictures().len() >= MOST_PICTURES;
    ui::card()
        .p_5()
        .gap_3()
        .child(
            view()
                .child(ui::strong(|| t!("branding.our_own_pictures")))
                .child(ui::caption(|| t!("branding.pictures_help", n = MOST_PICTURES))),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_3()
                .role(AccessibilityRole::List)
                .label(|| SharedString::from(t!("branding.our_own_pictures")))
                .child(each(
                    move || store.pictures(),
                    |id| *id,
                    move |id, at| {
                        let id = id.get_untracked();
                        view()
                            .w(px(160.0))
                            .h(px(104.0))
                            .rounded(px(14.0))
                            .overflow_hidden()
                            .bg(move || theme().muted)
                            .child(customer::picture(store, id, ResizeMode::Cover))
                            .child(
                                view().absolute().top(px(4.0)).right(px(4.0)).child(
                                    ui::round_button(
                                        ui::Round::Quiet,
                                        icons::X,
                                        move || t!("branding.take_picture_n_away", n = at.get() + 1),
                                        move || {
                                            desk.run(
                                                move |s| async move { api::display_picture_remove(&s, id).await },
                                                move |answer| match answer {
                                                    Ok(()) => store.read_brand(),
                                                    Err(e) => store.report(&e),
                                                },
                                            );
                                        },
                                    ),
                                ),
                            )
                    },
                )),
        )
        .child(
            ui::row().child(
                ui::icon_button(Kind::Secondary, icons::IMAGE, || t!("branding.add_pictures"), add).disabled(full),
            ),
        )
        .child(when(
            move || store.workspace().brand.idle == "pictures" && store.pictures().is_empty(),
            || ui::toned(Tone::Warning, || t!("branding.no_pictures_yet")),
        ))
}
