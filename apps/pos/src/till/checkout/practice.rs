//! Practice mode: what is left to set up, and the one-way step to real sales (E04-T06).

use super::cart::{Ask, cart};
use crate::till::errors::describe;
use crate::till::start::pin_pad;
use crate::till::state::{Screen, till};
use crate::ui::{self, Kind, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_runtime::api;

/// Always there while sales are not counted, for everyone who sells.
pub fn banner() -> impl IntoElement {
    let c = cart();
    let store = c.till;
    ui::bar(
        ui::row()
            .flex_wrap()
            .justify_between()
            .gap_x_2()
            .pl_4()
            .pr_3()
            .py_1()
            .min_h(px(36.0))
            .child(
                ui::row()
                    .gap_2()
                    .flex_shrink(1.0)
                    .child(ui::icon(icons::FLASK_CONICAL, move || Tone::Warning.ink()))
                    .child(
                        ui::body(|| t!("shell.practice_banner"))
                            .text_sm()
                            .flex_shrink(1.0),
                    ),
            )
            .child(when(
                move || store.owns(),
                move || {
                    ui::row()
                        .gap_1()
                        .child(
                            ui::button(
                                Kind::Ghost,
                                || t!("common.getting_started"),
                                move || c.ask(Ask::GettingStarted),
                            )
                            .min_h(ui::snug_height()),
                        )
                        .child(
                            ui::button(Kind::Ghost, || t!("common.go_live_2"), move || c.ask(Ask::GoLive))
                                .min_h(ui::snug_height()),
                        )
                },
            )),
    )
    .bg(move || Tone::Warning.soft())
}

pub fn getting_started() -> impl IntoElement {
    let c = cart();
    let store = till();
    let close = move || {
        store.seen_getting_started();
        c.close();
    };
    let go = move |to: Screen| {
        close();
        store.go(to);
    };
    let step = |src: ImageAsset, says: fn() -> String, what: Option<fn() -> String>, act: Box<dyn Fn()>| {
        ui::row()
            .gap_3()
            .min_h(px(48.0))
            .child(ui::quiet_icon(src))
            .child(ui::body(says).flex_1())
            .children(what.map(|what| ui::button(Kind::Secondary, what, act)))
    };
    ui::modal(
        || t!("common.getting_started"),
        Width::Medium,
        close,
        view()
            .gap_2()
            .child(ui::body(|| t!("setup.the_till_is_ready_to_sell")))
            .child(step(
                icons::PACKAGE_PLUS,
                || t!("setup.add_them_one_by_one_or"),
                Some(|| t!("setup.open_products")),
                Box::new(move || go(Screen::Products)),
            ))
            .child(step(
                icons::USER_PLUS,
                || t!("setup.give_each_cashier_and_manager_their"),
                Some(|| t!("setup.add_staff")),
                Box::new(move || {
                    go(Screen::Settings {
                        group: Some("staff".to_owned()),
                    })
                }),
            ))
            .child(step(
                icons::RECEIPT,
                || t!("setup.check_the_details_printed_on_receipts"),
                Some(|| t!("common.business_details")),
                Box::new(move || {
                    go(Screen::Settings {
                        group: Some("business".to_owned()),
                    })
                }),
            ))
            .child(step(
                icons::FLASK_CONICAL,
                || {
                    t!(
                        "setup.practise_a_few_sales_a_return",
                        practise = t!("setup.practise")
                    )
                },
                None,
                Box::new(|| ()),
            ))
            .child(step(
                icons::STORE,
                || {
                    t!(
                        "setup.golive_when_you_are_ready_you",
                        goLive = t!("common.go_live")
                    )
                },
                Some(|| t!("common.go_live_2")),
                Box::new(move || {
                    store.seen_getting_started();
                    c.ask(Ask::GoLive);
                }),
            ))
            .child(ui::row().justify_end().mt_2().child(ui::button(
                Kind::Primary,
                || t!("setup.later"),
                close,
            ))),
    )
}

pub fn go_live() -> impl IntoElement {
    let c = cart();
    let store = till();
    let pin = signal(String::new());
    let busy = signal(false);
    let problem = signal(None::<String>);
    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let typed = pin.get_untracked();
        spawn(async move {
            let answer = store
                .ask(move |s| async move { api::app::register_go_live(&s, typed).await })
                .await;
            busy.set(false);
            pin.set(String::new());
            match answer {
                Ok(()) => {
                    c.close();
                    store.refresh();
                    c.reload();
                }
                Err(e) if e.code == ErrorCode::ValidationFailed => {
                    problem.set(Some(t!("setup.finish_or_clear_the_cart_and")));
                }
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    };
    let point = |says: fn() -> String| {
        ui::row()
            .items_start()
            .gap_2()
            .child(ui::quiet_icon(icons::CHECK))
            .child(ui::body(says).flex_1())
    };
    ui::modal(
        || t!("common.go_live"),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(
                view()
                    .gap_2()
                    .child(point(|| t!("setup.from_now_on_sales_on_this")))
                    .child(point(|| t!("setup.practice_sales_stay_marked_as_practice")))
                    .child(point(|| t!("setup.this_cannot_be_undone_the_till"))),
            )
            .child(ui::strong(|| t!("setup.enter_your_owner_pin_to_confirm")))
            .child(view().items_center().child(pin_pad(
                || t!("setup.owner_pin"),
                pin,
                move || busy.get(),
                submit,
            )))
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .child(view().items_center().child(ui::button(
                Kind::Ghost,
                || t!("setup.stay_in_practice_mode"),
                move || c.close(),
            ))),
    )
}
