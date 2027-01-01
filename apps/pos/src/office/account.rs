//! The account, how this browser shows things, and the end of a business.

use super::state::{Page, office};
use crate::clock;
use crate::ui::{self, Holds, Kind, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_cloud_client::{self as cloud, Business, Status};

pub fn account() -> impl IntoElement {
    let office = office();
    let ending = signal(None::<Business>);
    ui::page(
        ui::Mark::Icon(crate::ui::icons::USER, pos_domain::catalog::Tint::Slate),
        || Page::Account.name(),
        view(),
        ui::scroller()
            .flex_1()
            .child(
                view()
                    .p_5()
                    .gap_6()
                    .max_w(px(800.0))
                    .child(ui::part(
                        || t!("office.account"),
                        ui::stack([ui::setting(
                            move || office.email(),
                            || t!("office.session_help"),
                            ui::icon_button(
                                Kind::Secondary,
                                icons::LOG_OUT,
                                || t!("office.sign_out"),
                                move || office.sign_out(),
                            ),
                        )
                        .into_element()]),
                    ))
                    .child(ui::part(
                        || t!("settings.look_and_language"),
                        ui::stack([ui::appearance(), ui::language()]),
                    ))
                    .child(dynamic(move || {
                        let b = office.business()?;
                        Some(untracked(|| business(b, ending)))
                    })),
            )
            .child(dynamic(move || {
                let b = ending.get()?;
                Some(untracked(|| deleting(b, ending)))
            })),
    )
}

fn business(b: Business, ending: Signal<Option<Business>>) -> impl IntoElement {
    let office = office();
    let name = b.name.clone();
    let row = if b.status == Status::Deleted {
        let day = b
            .deletion_due_at
            .as_deref()
            .map(clock::moment)
            .unwrap_or_default();
        let kept = t!("office.name_is_kept", name = b.name);
        let id = b.business_id;
        ui::setting(
            t!("office.name_is_being_deleted", name = b.name),
            t!("office.its_data_goes_on", day = day),
            ui::button(
                Kind::Primary,
                || t!("office.keep_it"),
                move || {
                    let kept = kept.clone();
                    spawn(async move {
                        match office.ask(cloud::keep_business(id)).await {
                            Ok(()) => {
                                office.notices.done(kept);
                                office.refresh().await;
                            }
                            Err(e) => office.notices.problem(e.says()),
                        }
                    });
                },
            ),
        )
    } else {
        ui::setting(
            t!("office.delete_name", name = b.name),
            t!("office.delete_help"),
            ui::button(
                Kind::Danger,
                || t!("office.delete"),
                move || ending.set(Some(b.clone())),
            ),
        )
    };
    ui::part(name, ui::stack([row.into_element()]))
}

/// Its name is typed again, so that a slip deletes nothing.
fn deleting(b: Business, ending: Signal<Option<Business>>) -> impl IntoElement {
    let office = office();
    let typed = signal(String::new());
    let (busy, problem) = (signal(false), signal(None::<String>));
    let (id, name) = (b.business_id, b.name.clone());
    let same = {
        let name = name.clone();
        computed(move || typed.with(|t| t.trim() == name.trim()))
    };
    let send = move || {
        if !same.get_untracked() || busy.get_untracked() {
            return;
        }
        busy.set(true);
        spawn(async move {
            let name = typed.get_untracked();
            match office.ask(cloud::delete_business(id, &name)).await {
                Ok(_) => {
                    office.refresh().await;
                    ending.set(None);
                }
                Err(e) => batch(|| {
                    busy.try_set(false);
                    problem.try_set(Some(e.says()));
                }),
            }
        });
    };
    let title = t!("office.delete_name", name = b.name);
    let ask = t!("office.type_the_name", name = name);
    ui::modal(
        move || title.clone(),
        Width::Small,
        move || ending.set(None),
        view()
            .gap_4()
            .child(ui::banner(Tone::Warning, || t!("office.delete_help")))
            .child(ui::field(
                ask,
                ui::none,
                move || problem.get(),
                ui::text_input(|| t!("common.business_name"), Holds::Name(80), typed)
                    .auto_focus(true)
                    .on_submit(move |_: &str| send()),
            ))
            .child(ui::dialog_actions(
                move || ending.set(None),
                ui::button(Kind::Danger, || t!("office.delete"), send)
                    .disabled(move || !same.get() || busy.get()),
            )),
    )
}
