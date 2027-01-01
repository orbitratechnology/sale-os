//! Sales set aside. The arrow keys and Enter bring one back; throwing one away needs a reason.

use super::asks::items;
use super::cart::{Ask, Cart, cart};
use crate::clock::moment;
use crate::till::errors::describe;
use crate::till::usual;
use crate::ui::{self, Holds, Kind, Tone, Width, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::api::sale::ParkedCartDto;

/// Its name, or what is in it: that is how a cashier knows it again.
fn called(p: &ParkedCartDto) -> String {
    super::order::place(&p.order)
        .filter(|_| p.order.table.is_some())
        .or_else(|| p.label.clone())
        .unwrap_or_else(|| p.items.join(", "))
}

pub fn parked() -> impl IntoElement {
    let c = cart();
    let list = signal(None::<Vec<ParkedCartDto>>);
    let problem = signal(None::<String>);
    let leaving = signal(None::<ParkedCartDto>);
    let at = signal(0_usize);
    // One sale at a time: the one that is open is parked for the one that comes back.
    let open = c.empty();
    spawn(async move {
        match c
            .till
            .ask(|s| async move { api::sale::cart_parked_list(&s).await })
            .await
        {
            Ok(found) => {
                c.set_parked(found.len());
                list.set(Some(found));
            }
            Err(e) => problem.set(Some(describe(&e))),
        }
    });
    let here = element_ref();
    ui::focus_as_it_appears(here);
    let count = move || list.with(|l| l.as_ref().map_or(0, Vec::len));
    ui::modal(
        || t!("checkout.parked_carts"),
        Width::Medium,
        move || c.close(),
        view()
            .element_ref(&here)
            .focusable(true)
            // Before the sales are read too: a view without a height cannot take the keyboard, and
            // Enter would press the dialog's Close.
            .min_h(px(64.0))
            .gap_3()
            .on_key_down(move |e: &KeyEvent| {
                if leaving.with_untracked(Option::is_some) {
                    return;
                }
                match e.key.as_ref() {
                    "ArrowDown" => {
                        let last = untracked(count).saturating_sub(1);
                        at.update(|a| *a = (*a + 1).min(last));
                    }
                    "ArrowUp" => at.update(|a| *a = a.saturating_sub(1)),
                    "Enter" => {
                        let picked = list.with_untracked(|l| {
                            l.as_ref()
                                .and_then(|l| l.get(at.get_untracked()))
                                .map(|p| p.cart_id)
                        });
                        if let Some(id) = picked {
                            c.resume(id);
                        }
                    }
                    _ => {}
                }
            })
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .children(
                (!open).then(|| ui::banner(Tone::Neutral, || t!("checkout.the_open_sale_is_parked_for_it"))),
            )
            .child(
                when(
                    move || leaving.with(Option::is_some),
                    move || discard(c, list, leaving),
                )
                .otherwise(move || {
                    when(
                        move || list.with(|l| l.as_ref().is_some_and(Vec::is_empty)),
                        || {
                            view().min_h(px(140.0)).child(ui::empty(
                                icons::CIRCLE_PAUSE,
                                || t!("checkout.no_carts_are_parked_on_this"),
                                || t!("checkout.park_sets_a_sale_aside"),
                            ))
                        },
                    )
                    .otherwise(move || {
                        each(
                            move || list.get().unwrap_or_default(),
                            |p| p.cart_id,
                            move |p, i| {
                                let on = computed(move || at.get() == i.get());
                                entry(c, computed(move || p.get()), on, leaving)
                            },
                        )
                    })
                }),
            ),
    )
}

fn entry(
    c: Cart,
    p: Memo<ParkedCartDto>,
    on: Memo<bool>,
    leaving: Signal<Option<ParkedCartDto>>,
) -> impl IntoElement {
    ui::row()
        .gap_3()
        .px_3()
        .py_2()
        .rounded(px(8.0))
        .style_when(on, |s| s.bg(ui::selected))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(ui::strong(move || p.with(called)).number_of_lines(1))
                .child(ui::caption(move || {
                    p.with(|p| {
                        format!(
                            "{} · {} · {}",
                            moment(&p.parked_at),
                            p.parked_by_name,
                            items(p.lines)
                        )
                    })
                })),
        )
        .child(ui::figure(move || p.with(|p| c.till.money(p.total))))
        .child(
            ui::tool_button(
                icons::PENCIL,
                || t!("checkout.name_it"),
                move || c.ask(Ask::NameParked(untracked(|| p.with(|p| p.cart_id)))),
            )
            .text_color(move || theme().muted_foreground),
        )
        .child(
            ui::tool_button(
                icons::TRASH_2,
                || t!("checkout.discard_2"),
                move || leaving.set(Some(untracked(|| p.get()))),
            )
            .text_color(move || theme().muted_foreground),
        )
        .child(ui::button(
            Kind::Primary,
            || t!("checkout.resume"),
            move || c.resume(untracked(|| p.with(|p| p.cart_id))),
        ))
}

fn discard(
    c: Cart,
    list: Signal<Option<Vec<ParkedCartDto>>>,
    leaving: Signal<Option<ParkedCartDto>>,
) -> impl IntoElement {
    let why = signal(String::new());
    let problem = signal(None::<String>);
    let submit = move || {
        let reason = why.with_untracked(|w| w.trim().to_owned());
        let Some(id) = leaving.with_untracked(|p| p.as_ref().map(|p| p.cart_id)) else {
            return;
        };
        if reason.is_empty() {
            return;
        }
        c.till.approved(
            move |s, token| {
                let reason = reason.clone();
                async move { api::sale::cart_discard_parked(&s, id, reason, token).await }
            },
            move |outcome| match outcome {
                Ok(rest) => {
                    c.set_parked(rest.len());
                    c.tell_kitchen();
                    // The dialog may be closed by now.
                    list.try_set(Some(rest));
                    leaving.try_set(None);
                }
                Err(e) if e.code == pos_domain::ErrorCode::ApprovalRequired => {}
                Err(e) => {
                    problem.try_set(Some(describe(&e)));
                }
            },
        );
    };
    view()
        .gap_4()
        .child(ui::body(move || {
            leaving.with(|p| {
                p.as_ref()
                    .map(|p| {
                        t!(
                            "checkout.discard_cart_items_it_is_voided",
                            cart = called(p),
                            items = items(p.lines)
                        )
                    })
                    .unwrap_or_default()
            })
        }))
        .child(ui::field(
            || t!("checkout.reason_kept_in_the_audit_log"),
            ui::none,
            move || problem.get(),
            ui::text_input(
                || t!("checkout.reason_kept_in_the_audit_log"),
                Holds::Words(200),
                why,
            )
            .auto_focus(!ui::touch())
            .on_submit(ui::entered(move |_| submit())),
        ))
        .child(ui::usual(why, usual::texts(usual::GIVEN_UP)))
        .child(
            ui::row()
                .justify_end()
                .gap_2()
                .child(ui::button(
                    Kind::Secondary,
                    || t!("checkout.keep_it"),
                    move || leaving.set(None),
                ))
                .child(
                    ui::button(Kind::Danger, || t!("checkout.discard_cart"), submit)
                        .disabled(move || why.with(|w| w.trim().is_empty())),
                ),
        )
}
