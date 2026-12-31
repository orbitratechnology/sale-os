//! "Ask a manager": someone who may allow it enters their own PIN here, or holds their card to the
//! reader; the person selling stays signed in (E05-T06).

use super::errors::describe;
use super::start::pin_pad;
use super::state::{Waiting, role_name, till};
use crate::ui::{self, Kind, Tone, Width};
use nsh_core::prelude::*;
use pos_domain::ApprovalScope;
use pos_domain::access::{Permission, Role};
use pos_runtime::api;
use pos_runtime::dto::SignInUser;

pub fn approval(waiting: &Waiting) -> impl IntoElement {
    let store = till();
    let scope = stored(waiting.scope.clone());
    let people = signal(None::<Vec<SignInUser>>);
    let who = signal(None::<SignInUser>);
    let pin = signal(String::new());
    let problem = signal(None::<String>);
    let busy = signal(false);

    spawn(async move {
        let me = store.session().map(|s| s.user_id);
        match store
            .ask(|s| async move { api::app::auth_list_users(&s).await })
            .await
        {
            Ok(all) => {
                let list: Vec<_> = all
                    .into_iter()
                    .filter(|u| u.role != Role::Cashier && Some(u.user_id) != me)
                    .collect();
                batch(|| {
                    if let [only] = list.as_slice() {
                        who.set(Some(only.clone()));
                    }
                    people.set(Some(list));
                });
            }
            Err(e) => problem.set(Some(describe(&e))),
        }
    });

    let submit = move || {
        let Some(approver) = who.get_untracked() else {
            return;
        };
        if busy.get_untracked() {
            return;
        }
        let (typed, scope) = (pin.get_untracked(), scope.with(|s| s.clone()));
        busy.set(true);
        spawn(async move {
            let answer = store
                .ask(move |s| async move {
                    api::app::auth_request_approval(&s, approver.user_id, typed, scope).await
                })
                .await;
            busy.set(false);
            pin.set(String::new());
            match answer {
                Ok(token) => store.answer(Some(token.approval_token_id)),
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    };
    let owner = Owner::current();
    store.take_cards(move |card| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let scope = scope.with(|s| s.clone());
        owner.run(|| {
            spawn(async move {
                let answer = store
                    .ask(move |s| async move { api::app::auth_approve_with_card(&s, card, scope).await })
                    .await;
                busy.set(false);
                pin.set(String::new());
                match answer {
                    Ok(token) => store.answer(Some(token.approval_token_id)),
                    Err(e) => problem.set(Some(describe(&e))),
                }
            });
        });
    });
    let cards = computed(move || people.with(|p| p.as_ref().is_some_and(|p| p.iter().any(|u| u.has_card))));
    let several = computed(move || people.with(|p| p.as_ref().is_some_and(|p| p.len() > 1)));

    ui::modal(
        || t!("common.manager_approval"),
        Width::Small,
        move || store.answer(None),
        view()
            .gap_4()
            .child(ui::body(move || {
                t!("auth.this_needs_approval_what", what = scope.with(|s| what(s)))
            }))
            .child(
                when(
                    move || who.with(Option::is_some),
                    move || {
                        view()
                            .items_center()
                            .gap_4()
                            .child(ui::strong(move || {
                                t!(
                                    "auth.name_enter_your_pin_to_approve",
                                    name = who.with(|w| w
                                        .as_ref()
                                        .map(|w| w.display_name.clone())
                                        .unwrap_or_default())
                                )
                            }))
                            .child(pin_pad(
                                || t!("auth.approver_pin"),
                                pin,
                                move || busy.get(),
                                submit,
                            ))
                            .child(when(several, move || {
                                ui::button(
                                    Kind::Ghost,
                                    || t!("auth.someone_else"),
                                    move || {
                                        batch(|| {
                                            who.set(None);
                                            pin.set(String::new());
                                            problem.set(None);
                                        });
                                    },
                                )
                            }))
                    },
                )
                .otherwise(move || {
                    when(
                        move || people.with(|p| p.as_ref().is_some_and(Vec::is_empty)),
                        || ui::muted(|| t!("auth.no_manager_or_owner_is_set")),
                    )
                    .otherwise(move || {
                        view().gap_2().child(each(
                            move || people.get().unwrap_or_default(),
                            |u| u.user_id,
                            move |u, _| {
                                ui::button(
                                    Kind::Secondary,
                                    move || u.with(|u| u.display_name.clone()),
                                    move || who.set(Some(u.get_untracked())),
                                )
                                .min_h(|| px(56.0))
                                .child(ui::caption(move || u.with(|u| role_name(u.role))))
                            },
                        ))
                    })
                }),
            )
            .child(when(cards, || {
                ui::muted(|| t!("auth.or_a_manager_holds_their_card")).text_center()
            }))
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            })),
    )
}

/// What is asked for, in the words of the person asking.
fn what(scope: &ApprovalScope) -> String {
    match (scope.permission, scope.max_ppm) {
        (_, Some(ppm)) => t!(
            "auth.a_pct_percent_discount",
            pct = super::money::ppm_to_percent(ppm)
        ),
        (Permission::PriceOverride, None) => t!("auth.a_price_change"),
        (Permission::WholesalePrices, None) => t!("auth.wholesale_prices_for_this_sale"),
        (Permission::CartVoid, None) => t!("auth.voiding_this_sale"),
        (Permission::ReturnCreate, None) => t!("auth.a_return"),
        (Permission::PaymentCorrect, None) => t!("auth.changing_how_a_sale_was_paid"),
        (Permission::RefundBeyondDrawer, None) => t!("auth.more_cash_back_than_the_drawer"),
        (Permission::DeviceConfigure, None) => t!("auth.the_printers_new_address"),
        (Permission::CashPaidInOut, None) => t!("auth.cash_in_or_out_without_a"),
        (Permission::DrawerOpen, None) => t!("auth.opening_the_drawer_without_a_sale"),
        (Permission::BarcodeCreateFromScan, None) => {
            t!("auth.the_new_barcode_code", code = scope.entity_id)
        }
        _ => t!("auth.this_action"),
    }
}
