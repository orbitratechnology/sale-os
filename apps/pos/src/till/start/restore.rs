//! A till brought back from the cloud on this device, in place of setting up a new shop (ADR-028):
//! the owner signs in, chooses one of a till's backups and types the recovery key.

use super::centred;
use crate::clock;
use crate::till::errors::describe;
use crate::till::state::{Till, till};
use crate::till::words::{file_size, restored, sales};
use crate::ui::{self, Kind, Tone, icons, part, setting, stack};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_domain::catalog::Tint;
use pos_runtime::api::restore as cloud;
use pos_runtime::api::restore::{CloudTillBackupDto, CloudTillDto};
use pos_runtime::{ApiError, AppServices};
use std::sync::Arc;

#[derive(Clone, PartialEq)]
struct Chosen {
    business_id: String,
    till: String,
    backup: CloudTillBackupDto,
}

#[derive(Clone, Copy)]
struct Restore {
    store: Till,
    email: Signal<String>,
    password: Signal<String>,
    /// Once signed in.
    tills: Signal<Option<Vec<CloudTillDto>>>,
    chosen: Signal<Option<Chosen>>,
    key: Signal<String>,
    problem: Signal<Option<String>>,
    busy: Signal<bool>,
    done: Signal<bool>,
}

impl Restore {
    fn ask<T, F>(
        self,
        ask: impl FnOnce(Arc<AppServices>) -> F + 'static,
        then: impl FnOnce(Result<T, ApiError>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        if self.busy.get_untracked() {
            return;
        }
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
        });
        self.store.start(async move {
            let answer = self.store.ask(ask).await;
            batch(|| {
                self.busy.set(false);
                then(answer);
            });
        });
    }

    fn sign_in(self) {
        let email = self.email.with_untracked(|e| e.trim().to_owned());
        let password = self.password.get_untracked();
        if email.is_empty() || password.is_empty() {
            return;
        }
        // Not kept once it has been sent.
        self.password.set(String::new());
        self.ask(
            move |s| async move { cloud::cloud_restore_sign_in(&s, email, password).await },
            move |answer| match answer {
                Ok(tills) => self.tills.set(Some(tills)),
                Err(e) => self.problem.set(Some(describe(&e))),
            },
        );
    }

    fn restore(self, of: Chosen) {
        let key = self.key.get_untracked();
        self.ask(
            move |s| async move { cloud::cloud_restore(&s, of.business_id, of.backup.id, key).await },
            move |answer| match answer {
                Ok(()) => self.done.set(true),
                Err(e) => self.problem.set(Some(match e.code {
                    ErrorCode::StoreLocked | ErrorCode::ValidationFailed => {
                        t!("setup.that_key_does_not_open_this_backup")
                    }
                    ErrorCode::AuthRequired => {
                        // The sign-in lasts a quarter of an hour.
                        self.chosen.set(None);
                        self.tills.set(None);
                        describe(&e)
                    }
                    _ => describe(&e),
                })),
            },
        );
    }
}

pub fn restore(leave: impl Fn() + Copy + 'static) -> impl IntoElement {
    let r = Restore {
        store: till(),
        email: signal(String::new()),
        password: signal(String::new()),
        tills: signal(None),
        chosen: signal(None),
        key: signal(String::new()),
        problem: signal(None),
        busy: signal(false),
        done: signal(false),
    };
    let back = move || {
        batch(|| {
            r.problem.set(None);
            if r.chosen.with_untracked(Option::is_some) {
                r.chosen.set(None);
            } else if r.tills.with_untracked(Option::is_some) {
                r.tills.set(None);
            } else {
                leave();
            }
        });
    };
    centred(
        view()
            .w(relative(1.0))
            .max_w(px(560.0))
            .gap_6()
            .child(ui::title(|| t!("setup.restore_a_till_from_the_cloud")).text_2xl())
            .child(
                when(r.done, || ui::banner(Tone::Good, restored)).otherwise(move || {
                    view()
                        .gap_4()
                        .child(when(
                            move || r.problem.with(Option::is_some),
                            move || ui::banner(Tone::Danger, move || r.problem.get().unwrap_or_default()),
                        ))
                        .child(dynamic(move || {
                            let (tills, chosen) = (r.tills.get(), r.chosen.get());
                            Some(untracked(|| match (tills, chosen) {
                                (_, Some(of)) => with_key(r, of, back),
                                (Some(tills), None) => choice(r, tills, back),
                                (None, None) => account(
                                    r.email,
                                    r.password,
                                    r.busy,
                                    || {
                                        t!(
                                            "setup.sign_in_with_the_shops_cloud_account",
                                            key = t!("common.recovery_key")
                                        )
                                    },
                                    move || r.sign_in(),
                                    back,
                                ),
                            }))
                        }))
                }),
            ),
    )
}

fn leaving(r: Restore, back: impl Fn() + 'static) -> impl IntoElement {
    ui::button(Kind::Secondary, || t!("common.back"), back).disabled(r.busy)
}

/// Signing in with the shop's cloud account.
pub(super) fn account(
    email: Signal<String>,
    password: Signal<String>,
    busy: Signal<bool>,
    says: impl Fn() -> String + 'static,
    sign_in: impl Fn() + Clone + 'static,
    back: impl Fn() + 'static,
) -> View {
    let (first, second) = (sign_in.clone(), sign_in.clone());
    ui::card()
        .p_6()
        .gap_4()
        .child(ui::marked(icons::CLOUD, Tint::Blue, ui::body(says).flex_1()))
        .child(ui::field(
            || t!("settings.cloud_account_email"),
            ui::none,
            ui::none,
            ui::text_input(|| t!("settings.cloud_account_email"), email)
                .keyboard_type(KeyboardType::Email)
                .auto_focus(true)
                .on_submit(ui::entered(move |_| first())),
        ))
        .child(ui::field(
            || t!("settings.password"),
            ui::none,
            ui::none,
            ui::text_input(|| t!("settings.password"), password)
                .masked(true)
                .on_submit(ui::entered(move |_| second())),
        ))
        .child(
            ui::row()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(ui::button(Kind::Secondary, || t!("common.back"), back).disabled(busy))
                .child(
                    ui::button(Kind::Primary, || t!("common.sign_in"), sign_in).disabled(move || {
                        busy.get() || email.with(|e| e.trim().is_empty()) || password.with(String::is_empty)
                    }),
                ),
        )
}

/// The recovery key, as it was written down.
pub(super) fn key_field(key: Signal<String>) -> impl IntoElement {
    ui::field(
        || t!("shell.recovery_key"),
        ui::none,
        ui::none,
        ui::text_input(|| t!("shell.recovery_key"), key)
            .font_family("monospace")
            .multiline(true)
            .auto_focus(true)
            .auto_correct(false)
            .min_h(|| px(64.0)),
    )
}

fn choice(r: Restore, tills: Vec<CloudTillDto>, back: impl Fn() + 'static) -> View {
    let body = view().gap_5();
    let body = if tills.is_empty() {
        body.child(
            ui::card()
                .p_6()
                .child(ui::body(|| t!("setup.this_account_has_no_backups"))),
        )
    } else {
        body.child(ui::muted(|| t!("setup.choose_the_backup_to_restore")))
            .children(tills.into_iter().map(|t| {
                let name = format!("{} · {} ({})", t.business_name, t.register_name, t.register_code);
                let rows: Vec<AnyElement> = t
                    .backups
                    .into_iter()
                    .map(|backup| {
                        let made = clock::moment(&backup.created_at);
                        let (n, kb) = (backup.sales, backup.size_kb);
                        let named = made.clone();
                        let of = Chosen {
                            business_id: t.business_id.clone(),
                            till: name.clone(),
                            backup,
                        };
                        setting(
                            made,
                            move || format!("{} · {}", sales(n), file_size(kb)),
                            ui::button(
                                Kind::Secondary,
                                || t!("setup.choose"),
                                move || r.chosen.set(Some(of.clone())),
                            )
                            .accessibility_label(move || {
                                Some(SharedString::from(t!("setup.choose_the_backup_of", when = named)))
                            }),
                        )
                        .into_element()
                    })
                    .collect();
                part(name, stack(rows))
            }))
    };
    body.child(ui::row().child(leaving(r, back)))
}

fn with_key(r: Restore, of: Chosen, back: impl Fn() + 'static) -> View {
    let made = clock::moment(&of.backup.created_at);
    let name = of.till.clone();
    ui::card()
        .p_6()
        .gap_4()
        .child(ui::marked(
            icons::KEY_ROUND,
            Tint::Amber,
            ui::heading(name).flex_1(),
        ))
        .child(ui::body(move || {
            t!("setup.the_till_comes_back_as_it_was", when = made)
        }))
        .child(ui::banner(Tone::Warning, || {
            t!("setup.the_old_device_is_disconnected")
        }))
        .child(key_field(r.key))
        .child(when(r.busy, || ui::muted(|| t!("setup.bringing_the_till_back"))))
        .child(
            ui::row()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(leaving(r, back))
                .child(
                    ui::button(
                        Kind::Primary,
                        || t!("setup.restore_here"),
                        move || r.restore(of.clone()),
                    )
                    .disabled(move || r.busy.get() || r.key.with(|k| k.trim().is_empty())),
                ),
        )
}
