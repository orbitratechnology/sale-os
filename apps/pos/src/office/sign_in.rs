//! Signing in, making an account, and signing in again when the token ran out.

use super::state::{Office, Trouble, office};
use crate::ui::{self, Kind, Tone, Width, icons};
use nsh_core::element::AutoFill;
use nsh_core::prelude::*;
use pos_cloud_client::{self as cloud, Refusal};
use pos_domain::Secret;

/// What the cloud asks of a new password; it also refuses the most common ones.
const SHORTEST: usize = 10;

#[derive(Clone, Copy)]
struct Form {
    office: Office,
    email: Signal<String>,
    password: Signal<String>,
    new: Signal<bool>,
    busy: Signal<bool>,
    problem: Signal<Option<String>>,
}

impl Form {
    fn new(email: String) -> Self {
        Self {
            office: office(),
            email: signal(email),
            password: signal(String::new()),
            new: signal(false),
            busy: signal(false),
            problem: signal(None),
        }
    }

    fn send(self) {
        let email = self.email.with_untracked(|e| e.trim().to_owned());
        let password = self.password.get_untracked();
        if self.busy.get_untracked() {
            return;
        }
        let new = self.new.get_untracked();
        let wrong = if !email.contains('@') {
            Some(t!("settings.that_is_not_an_email_address"))
        } else if password.is_empty() || (new && password.chars().count() < SHORTEST) {
            Some(if new {
                t!("office.password_rule")
            } else {
                t!("office.type_your_password")
            })
        } else {
            None
        };
        if wrong.is_some() {
            self.problem.set(wrong);
            return;
        }
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
        });
        spawn(async move {
            let done = self.enter(&email, &Secret::new(password), new).await;
            batch(|| {
                self.busy.try_set(false);
                // Not kept once it has been sent.
                self.password.try_set(String::new());
                if let Err(e) = done {
                    self.problem.try_set(Some(match e {
                        Trouble::Refused(Refusal::Invalid(_)) => t!("office.choose_another_password"),
                        e => e.says(),
                    }));
                }
            });
        });
    }

    async fn enter(self, email: &str, password: &Secret<String>, new: bool) -> Result<(), Trouble> {
        if new {
            self.office.ask(cloud::sign_up(email, password)).await?;
            // Made: what fails from here on is signing in, and is tried again as that.
            self.new.try_set(false);
        }
        self.office.sign_in(email, password).await
    }

    fn email_field(self) -> impl IntoElement {
        ui::field(
            || t!("settings.email"),
            ui::none,
            ui::none,
            ui::text_input(|| t!("settings.email"), self.email)
                .keyboard_type(KeyboardType::Email)
                .auto_fill(AutoFill::Username)
                .auto_focus(true)
                .on_submit(move |_: &str| self.send()),
        )
    }

    fn password_field(self, first: bool) -> impl IntoElement {
        // What a password manager offers depends on it, and is read when the field is made.
        dynamic(move || {
            let new = self.new.get();
            Some(untracked(|| {
                ui::field(
                    || t!("settings.password"),
                    move || new.then(|| t!("office.password_rule")),
                    move || self.problem.get(),
                    ui::text_input(|| t!("settings.password"), self.password)
                        .masked(true)
                        .auto_fill(if new {
                            AutoFill::NewPassword
                        } else {
                            AutoFill::Password
                        })
                        .auto_focus(first)
                        .on_submit(move |_: &str| self.send()),
                )
            }))
        })
    }

    fn button(self) -> impl IntoElement {
        ui::main_button(
            move || {
                if self.new.get() {
                    t!("office.create_account")
                } else {
                    t!("common.sign_in")
                }
            },
            move || self.send(),
        )
        .disabled(move || self.busy.get())
    }
}

pub fn sign_in() -> impl IntoElement {
    let form = Form::new(String::new());
    ui::scroller().flex_1().child(
        view()
            .flex_grow(1.0)
            .items_center()
            .justify_center()
            .gap_6()
            .p_6()
            .pt_safe_area_plus(px(24.0))
            .pb_safe_area_plus(px(24.0))
            .child(
                view()
                    .items_center()
                    .gap_1()
                    .child(ui::monogram(|| "Sale OS".to_owned()).mb_3())
                    .child(ui::title(|| "Sale OS".to_owned()).text_2xl())
                    .child(ui::muted(|| t!("office.what_it_is")).text_center()),
            )
            .child(
                ui::card()
                    .w(relative(1.0))
                    .max_w(px(420.0))
                    .p(ui::edge)
                    .gap_4()
                    .child(ui::heading(move || {
                        if form.new.get() {
                            t!("office.create_account")
                        } else {
                            t!("common.sign_in")
                        }
                    }))
                    .child(form.email_field())
                    .child(form.password_field(false))
                    .child(form.button())
                    .child(ui::button(
                        Kind::Ghost,
                        move || {
                            if form.new.get() {
                                t!("office.i_have_an_account")
                            } else {
                                t!("office.new_here")
                            }
                        },
                        move || {
                            batch(|| {
                                form.new.update(|n| *n = !*n);
                                form.problem.set(None);
                            });
                        },
                    )),
            )
            .child(ui::row().justify_center().child(ui::language_picker())),
    )
}

/// Over the page, which stays as it was.
pub fn again() -> impl IntoElement {
    let office = office();
    let form = Form::new(untracked(|| office.email()));
    ui::modal(
        || t!("office.sign_in_again"),
        Width::Small,
        || {},
        view()
            .gap_4()
            .child(ui::banner(Tone::Neutral, || t!("office.session_is_over")))
            .child(ui::muted(move || form.email.get()))
            .child(form.password_field(true))
            .child(
                ui::row()
                    .justify_between()
                    .gap_2()
                    .child(ui::icon_button(
                        Kind::Ghost,
                        icons::LOG_OUT,
                        || t!("office.sign_out"),
                        move || office.sign_out(),
                    ))
                    .child(form.button()),
            ),
    )
}
