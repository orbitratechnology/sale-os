//! Where syncing stands, and linking this till: the owner signs in with their cloud account, then
//! makes the cloud business from this till or joins one that is there. Selling never waits.

use super::Desk;
use crate::clock;
use crate::till::records::{self, Loaded};
use crate::till::state::Screen;
use crate::till::sync_text;
use crate::ui::{self, Holds, Kind, Tone, Width, icons, part, setting, stack};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_runtime::api::shop::ShopPart;
use pos_runtime::api::sync;
use pos_runtime::api::sync::{
    CloudBusinessDto, LinkMode, LinkOptionsDto, RepairAction, RepairEventDto, RepairQueueDto, SyncStatusDto,
};
use std::time::Duration;

const LOOK: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
struct Cloud {
    desk: Desk,
    now: Loaded<(SyncStatusDto, Option<RepairQueueDto>)>,
    email: Signal<String>,
    password: Signal<String>,
    /// What can be linked to, once signed in.
    options: Signal<Option<LinkOptionsDto>>,
    joining: Signal<Option<CloudBusinessDto>>,
    /// Another device holds this till's place in the cloud.
    taken: Signal<bool>,
    payload: Signal<Option<(u32, String)>>,
}

impl Cloud {
    fn sign_in(self) {
        let email = self.email.with_untracked(|e| e.trim().to_owned());
        let password = self.password.get_untracked();
        if email.is_empty() || password.is_empty() {
            return;
        }
        // Not kept once it has been sent.
        self.password.set(String::new());
        self.desk.run(
            move |s| async move { sync::sync_link_start(&s, email, password).await },
            move |answer| match answer {
                Ok(options) => self.options.set(Some(options)),
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn link(self, mode: LinkMode, business: Option<String>, replace: bool) {
        self.desk.run(
            move |s| async move { sync::sync_link_complete(&s, mode, business, replace).await },
            move |answer| match answer {
                Ok(done) => {
                    let till = self.desk.till;
                    batch(|| {
                        self.options.set(None);
                        self.joining.set(None);
                        self.taken.set(false);
                    });
                    if done.sign_in_again {
                        till.notices.done(t!(
                            "settings.joined_this_till_is_code_now",
                            code = done.register_code
                        ));
                        // Another shop's data and staff are here now.
                        till.refresh();
                    } else {
                        till.notices.done(t!(
                            "settings.linked_this_till_is_code_what",
                            code = done.register_code
                        ));
                        self.now.again();
                    }
                }
                Err(e) => {
                    if e.code == ErrorCode::SyncRegisterInUse {
                        self.taken.set(true);
                    }
                    self.desk.failed(&e);
                }
            },
        );
    }

    fn send_now(self) {
        self.desk.run(
            |s| async move { sync::sync_retry_now(&s).await },
            move |answer| match answer {
                Ok(()) => self.now.again(),
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn support(self) {
        self.desk.run(
            |s| async move { sync::sync_repair_action(&s, RepairAction::ExportSupport, None).await },
            move |answer| match answer {
                Ok(done) => {
                    if let Some(file) = done.saved_file_name {
                        self.desk
                            .till
                            .notices
                            .done(t!("settings.saved_file_send_it_to_support", file = file));
                    }
                }
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn what_was_sent(self, e: &RepairEventDto) {
        let (id, n) = (e.event_id.clone(), e.local_sequence);
        self.desk.run(
            move |s| async move { sync::sync_repair_action(&s, RepairAction::ViewPayload, Some(id)).await },
            move |answer| match answer {
                Ok(done) => self.payload.set(Some((n, done.payload.unwrap_or_default()))),
                Err(e) => self.desk.failed(&e),
            },
        );
    }
}

fn page() -> Cloud {
    let desk = Desk::new();
    let c = Cloud {
        desk,
        now: records::load(
            desk.till,
            || (),
            |s, ()| async move {
                let now = sync::sync_status(&s).await?;
                let queue = if now.rejected + now.conflicts > 0 {
                    Some(sync::sync_repair_queue(&s).await?)
                } else {
                    None
                };
                Ok((now, queue))
            },
        ),
        email: signal(String::new()),
        password: signal(String::new()),
        options: signal(None),
        joining: signal(None),
        taken: signal(false),
        payload: signal(None),
    };
    set_interval(LOOK, move || c.now.again());
    c
}

/// How a till of a shop with a main till stands with it: what it has sent and got, and what is to be
/// settled.
pub(super) fn sending() -> impl IntoElement {
    let c = page();
    view()
        .gap_5()
        .child(c.desk.trouble())
        .child(when(move || c.now.get().is_some(), move || linked(c)))
        .child(sent(c))
}

/// The same on the main till itself, which has nobody to send to: only what is to be settled.
pub(super) fn settling() -> impl IntoElement {
    let c = page();
    view()
        .gap_5()
        .child(c.desk.trouble())
        .child(to_settle(c))
        .child(sent(c))
}

/// One record as it was sent, when it is asked for.
fn sent(c: Cloud) -> impl IntoElement {
    dynamic(move || {
        c.payload.get().map(|(n, json)| {
            ui::modal(
                move || t!("settings.what_was_sent_for_n", n = n),
                Width::Large,
                move || c.payload.set(None),
                ui::card()
                    .p_3()
                    .child(ui::caption(json).selectable(true).tabular_nums()),
            )
            .into_element()
        })
    })
}

pub(super) fn cloud() -> impl IntoElement {
    let c = page();
    let state = computed(move || {
        c.now.get().map(|n| {
            if n.0.part != ShopPart::Alone {
                "shop".to_owned()
            } else if n.0.cloud_configured {
                n.0.link_state.clone()
            } else {
                "none".to_owned()
            }
        })
    });
    view()
        .gap_5()
        .child(when(
            move || c.joining.with(Option::is_none),
            move || c.desk.trouble(),
        ))
        .child(dynamic(move || {
            let state = state.get()?;
            Some(
                untracked(|| match state.as_str() {
                    "none" => ui::empty(
                        icons::CLOUD_OFF,
                        || t!("settings.not_linked_to_a_cloud"),
                        || t!("settings.no_cloud_is_set_up_for"),
                    ),
                    "shop" => ui::empty(
                        icons::MONITOR_SMARTPHONE,
                        || t!("tills.this_shop_has_a_main_till"),
                        || t!("tills.no_cloud_is_needed"),
                    ),
                    "linked" => linked(c),
                    other => unlinked(c, other),
                })
                .into_element(),
            )
        }))
        .child(dynamic(move || {
            c.joining
                .get()
                .map(|b| untracked(|| join_dialog(c, b)).into_element())
        }))
        .child(sent(c))
}

fn linked(c: Cloud) -> View {
    let say =
        move |read: fn(&SyncStatusDto) -> String| move || c.now.get().map(|n| read(&n.0)).unwrap_or_default();
    fn when_ok(at: Option<&String>) -> String {
        at.map_or_else(|| t!("settings.not_yet"), |t| clock::moment(t))
    }
    view()
        .gap_5()
        .child(when(
            move || c.now.get().is_some_and(|n| n.0.clock_skew_warning),
            || ui::banner(Tone::Warning, || t!("settings.this_computers_clock_is_more_than")),
        ))
        .child(
            ui::card()
                .p_4()
                .child(ui::fact(
                    || t!("common.status"),
                    say(|n| match &n.register_code {
                        Some(code) => format!(
                            "{} · {}",
                            t!("settings.linked_as_code", code = code),
                            sync_text::indicator(n)
                        ),
                        None => sync_text::indicator(n),
                    }),
                ))
                .child(ui::fact(
                    || t!("settings.waiting_to_send"),
                    say(|n| match n.pending {
                        0 => t!("settings.nothing"),
                        1 => t!("settings.n_change", n = 1),
                        n => t!("settings.n_changes", n = n),
                    }),
                ))
                .child(ui::fact(
                    || t!("settings.last_sent"),
                    say(|n| when_ok(n.last_push_ok_at.as_ref())),
                ))
                .child(ui::fact(
                    || t!("settings.last_received"),
                    say(|n| when_ok(n.last_pull_ok_at.as_ref())),
                )),
        )
        .child(
            ui::row()
                .flex_wrap()
                .gap_2()
                .child(
                    ui::icon_button(
                        Kind::Secondary,
                        icons::REFRESH_CW,
                        || t!("settings.send_now"),
                        move || c.send_now(),
                    )
                    .disabled(move || c.desk.busy.get()),
                )
                .child(ui::button(
                    Kind::Ghost,
                    || t!("settings.export_for_support"),
                    move || c.support(),
                )),
        )
        .child(to_settle(c))
}

/// What was changed at two tills at once, and what was refused.
fn to_settle(c: Cloud) -> View {
    view()
        .gap_5()
        .child(dynamic(move || {
            let n = c.now.get().map_or(0, |n| n.0.conflicts);
            (n > 0).then(|| {
                stack([setting(
                    move || {
                        if n == 1 {
                            t!("sync.1_conflict")
                        } else {
                            t!("sync.n_conflicts", n = n)
                        }
                    },
                    || t!("settings.changed_here_and_in_the_cloud"),
                    ui::button(
                        Kind::Primary,
                        || t!("settings.settle_them"),
                        move || c.desk.till.go(Screen::Conflicts),
                    ),
                )
                .into_element()])
                .into_element()
            })
        }))
        .child(dynamic(move || {
            let now = c.now.get()?;
            let events = &now.1.as_ref()?.events;
            (!events.is_empty()).then(|| {
                untracked(|| {
                    part(
                        || t!("settings.refused_by_the_cloud"),
                        stack(events.iter().map(|e| refused(c, e.clone()))),
                    )
                })
                .into_element()
            })
        }))
}

fn refused(c: Cloud, e: RepairEventDto) -> AnyElement {
    let blocked = e.kind == "blocked";
    let title = format!("{} #{}", e.event_type, e.local_sequence);
    let code = e.code.clone();
    setting(
        title,
        move || {
            let says = sync_text::refusal(code.as_deref());
            if blocked {
                format!("{says} ({})", t!("settings.holding_up_later_changes"))
            } else {
                says
            }
        },
        ui::button(
            Kind::Ghost,
            || t!("settings.view_what_was_sent"),
            move || c.what_was_sent(&e),
        ),
    )
    .into_element()
}

fn unlinked(c: Cloud, state: &str) -> View {
    let why = match state {
        "revoked" => Some((Tone::Danger, "settings.this_register_was_disconnected_by_the")),
        "linking" => Some((Tone::Neutral, "settings.linking_was_interrupted_sign_in_again")),
        _ => None,
    };
    view()
        .gap_5()
        .children(why.map(|(tone, key)| ui::banner(tone, move || t!(key))))
        .child(
            when(move || c.options.with(Option::is_none), move || account(c)).otherwise(move || choices(c)),
        )
}

fn account(c: Cloud) -> impl IntoElement {
    part(
        || t!("settings.sign_in_to_your_cloud_account"),
        view()
            .gap_4()
            .max_w(px(420.0))
            .child(ui::caption(|| {
                t!("settings.linking_sends_this_tills_sales_products")
            }))
            .child(ui::field(
                || t!("settings.cloud_account_email"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("settings.cloud_account_email"), Holds::Email, c.email)
                    .on_submit(ui::entered(move |_| c.sign_in())),
            ))
            .child(ui::field(
                || t!("settings.password"),
                ui::none,
                ui::none,
                ui::password(
                    || t!("settings.password"),
                    false,
                    c.password,
                    move |input| input.on_submit(ui::entered(move |_| c.sign_in())),
                ),
            ))
            .child(
                ui::row().child(
                    ui::icon_button(
                        Kind::Primary,
                        icons::LINK,
                        || t!("settings.sign_in_to_link"),
                        move || c.sign_in(),
                    )
                    .disabled(move || {
                        c.desk.busy.get()
                            || c.email.with(|e| e.trim().is_empty())
                            || c.password.with(String::is_empty)
                    }),
                ),
            ),
    )
}

fn choices(c: Cloud) -> impl IntoElement {
    let options = c.options.get_untracked().unwrap_or(LinkOptionsDto {
        businesses: Vec::new(),
        may_join: false,
        own_business_in_cloud: false,
    });
    let (own, may_join) = (options.own_business_in_cloud, options.may_join);
    let busy = move || c.desk.busy.get();
    let mut rows = vec![
        setting(
            || t!("settings.create_a_new_cloud_business"),
            || t!("settings.use_this_tills_business_products_and"),
            ui::button(
                Kind::Primary,
                move || {
                    if own {
                        t!("settings.finish_linking_this_tills_business")
                    } else {
                        t!("settings.create_the_cloud_business_from_this")
                    }
                },
                move || c.link(LinkMode::Create, None, false),
            )
            .disabled(busy),
        )
        .into_element(),
        dynamic(move || {
            c.taken.get().then(|| {
                view()
                    .px_5()
                    .py_3()
                    .gap_2()
                    .child(ui::body(|| t!("common.another_device_is_linked_to_this")))
                    .child(ui::row().child(ui::button(
                        Kind::Danger,
                        || t!("settings.replace_it_with_this_computer"),
                        move || c.link(LinkMode::Create, None, true),
                    )))
                    .into_element()
            })
        })
        .into_element(),
    ];
    for b in options.businesses {
        let (name, join) = (b.name.clone(), b.name.clone());
        rows.push(
            setting(
                name,
                || t!("settings.an_existing_cloud_business"),
                ui::button(
                    Kind::Secondary,
                    move || t!("settings.join_name", name = join),
                    move || {
                        c.desk.problem.set(None);
                        c.joining.set(Some(b.clone()));
                    },
                )
                .disabled(move || busy() || !may_join),
            )
            .into_element(),
        );
    }
    part(
        || t!("settings.link_this_till"),
        view().gap_2().child(stack(rows)).children(
            (!may_join).then(|| ui::caption(|| t!("settings.joining_replaces_this_tills_data_with"))),
        ),
    )
}

fn join_dialog(c: Cloud, b: CloudBusinessDto) -> impl IntoElement {
    let (name, button, id) = (b.name.clone(), b.name, b.business_id);
    ui::modal(
        || t!("settings.join_a_business"),
        Width::Small,
        move || c.joining.set(None),
        view()
            .gap_4()
            .child(c.desk.trouble())
            .child(ui::body(move || {
                t!("settings.joining_replaces_everything_on_this_till", name = name)
            }))
            .child(ui::dialog_actions(
                move || c.joining.set(None),
                ui::button(
                    Kind::Danger,
                    move || t!("settings.join_name", name = button),
                    move || c.link(LinkMode::Join, Some(id.clone()), false),
                )
                .disabled(move || c.desk.busy.get()),
            )),
    )
}
