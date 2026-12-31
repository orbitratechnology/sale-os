//! Several tills in one shop without a cloud: making this computer the main till, letting others in
//! with a code, and what is said of a till that joined one. Selling never waits.

use super::Desk;
use super::cloud::{sending, settling};
use super::device::stays_on;
use crate::clock;
use crate::till::join;
use crate::till::qr::qr;
use crate::till::records::{self, Loaded};
use crate::ui::{self, Kind, Tone, Width, icons, part, setting, stack};
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;
use pos_runtime::api::shop::{self, InvitationDto, ShopPart, ShopStatusDto, ShopTillDto};
use std::time::Duration;

const LOOK: Duration = Duration::from_secs(3);

/// What is asked before it is done.
#[derive(Clone, PartialEq)]
enum Sure {
    Make,
    Join,
    Remove(ShopTillDto),
    Leave,
}

#[derive(Clone, Copy)]
struct Tills {
    desk: Desk,
    now: Loaded<ShopStatusDto>,
    sure: Signal<Option<Sure>>,
    /// The app starts again.
    leaving: Signal<bool>,
    /// How many there were when a code was shown.
    before: Signal<Vec<String>>,
}

impl Tills {
    fn close(self) {
        batch(|| {
            self.sure.set(None);
            self.desk.problem.set(None);
        });
    }

    fn make(self) {
        self.desk.run(
            |s| async move { shop::shop_make_main(&s).await },
            move |answer| self.restarts(answer),
        );
    }

    fn leave(self) {
        self.desk.run(
            |s| async move { shop::shop_leave(&s).await },
            move |answer| self.restarts(answer),
        );
    }

    fn restarts(self, answer: Result<(), pos_runtime::ApiError>) {
        match answer {
            Ok(()) => batch(|| {
                self.sure.set(None);
                self.leaving.set(true);
            }),
            Err(e) => self.desk.failed(&e),
        }
    }

    fn invite(self) {
        self.desk.run(
            |s| async move { shop::shop_invite(&s).await },
            move |answer| match answer {
                Ok(_) => self.now.again(),
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn take_back(self) {
        self.desk.run(
            |s| async move { shop::shop_take_back(&s).await },
            move |answer| match answer {
                Ok(()) => self.now.again(),
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn remove(self, of: &ShopTillDto) {
        let id = of.device_id.clone();
        self.desk.run(
            move |s| async move { shop::shop_send_away(&s, id).await },
            move |answer| match answer {
                Ok(_) => {
                    self.sure.set(None);
                    self.now.again();
                }
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    /// Says so when one more is there than when it was looked last.
    fn hear(self, now: &ShopStatusDto) {
        let known = self.before.get_untracked();
        if !known.is_empty() {
            for t in &now.tills {
                if !known.contains(&t.device_id) {
                    let name = called(t);
                    self.desk.till.notices.done(t!("tills.till_joined", name = name));
                }
            }
        }
        self.before
            .set(now.tills.iter().map(|t| t.device_id.clone()).collect());
    }
}

/// "Till 2 (R02)".
fn called(t: &ShopTillDto) -> String {
    format!("{} ({})", t.name, t.code)
}

pub(super) fn tills() -> impl IntoElement {
    let desk = Desk::new();
    let t = Tills {
        desk,
        now: records::load(
            desk.till,
            || (),
            |s, ()| async move { shop::shop_status(&s).await },
        ),
        sure: signal(None),
        leaving: signal(false),
        before: signal(Vec::new()),
    };
    set_interval(LOOK, move || {
        // Kept as it is while something is asked or under way.
        if !t.leaving.get_untracked() && !t.desk.busy.get_untracked() {
            t.now.again();
        }
    });
    effect(move || {
        if let Some(now) = t.now.get() {
            untracked(|| t.hear(&now));
        }
    });
    when(
        move || t.leaving.get(),
        || ui::banner(Tone::Good, || t!("tills.starting_again")),
    )
    .otherwise(move || {
        view()
            .gap_5()
            .child(when(
                move || t.sure.with(Option::is_none),
                move || t.desk.trouble(),
            ))
            .child(t.now.show(move |now| match now.part {
                ShopPart::Alone => alone(t, now),
                ShopPart::Main => main(t, now),
                ShopPart::Joined => joined(t, now),
            }))
            .child(dynamic(move || {
                t.sure
                    .get()
                    .map(|what| untracked(|| dialog(t, what)).into_element())
            }))
    })
}

fn alone(t: Tills, now: &ShopStatusDto) -> View {
    let about = ui::card().p_5().child(ui::marked(
        icons::MONITOR_SMARTPHONE,
        Tint::Blue,
        view()
            .flex_1()
            .min_w(px(0.0))
            .gap_1()
            .child(ui::strong(|| t!("tills.sell_at_several_tills")))
            .child(ui::muted(|| t!("tills.they_share")))
            .child(ui::caption(|| t!("tills.photos_stay"))),
    ));
    if now.in_a_cloud {
        return view()
            .gap_5()
            .child(about)
            .child(ui::banner(Tone::Neutral, || t!("tills.the_cloud_does_it")));
    }
    let make = now.may_be_main.then(|| {
        setting(
            || t!("tills.make_this_the_main_till"),
            || t!("tills.make_it_help"),
            ui::button(
                Kind::Primary,
                || t!("tills.make_it"),
                move || t.sure.set(Some(Sure::Make)),
            ),
        )
    });
    let join = setting(
        || t!("tills.join_the_main_till"),
        || t!("tills.join_help"),
        ui::button(
            Kind::Secondary,
            || t!("tills.join"),
            move || t.sure.set(Some(Sure::Join)),
        ),
    );
    view()
        .gap_5()
        .child(about)
        .child(stack(
            make.into_iter().chain([join]).map(IntoElement::into_element),
        ))
        .children((!now.may_be_main).then(|| ui::caption(|| t!("tills.a_computer_is_the_main_till"))))
}

fn main(t: Tills, now: &ShopStatusDto) -> View {
    let (name, why) = (now.shop.clone(), now.problem.clone());
    let at_work = why.is_none();
    let reached = !now.addresses.is_empty();
    view()
        .gap_5()
        .children(why.map(|why| ui::banner(Tone::Danger, move || t!("tills.it_is_not_at_work", why = why))))
        .child(
            ui::card().p_5().child(ui::marked(
                icons::MONITOR,
                Tint::Blue,
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_1()
                    .child(ui::strong(move || t!("tills.this_is_the_main_till", shop = name)))
                    .child(ui::muted(|| t!("tills.leave_it_on"))),
            )),
        )
        .children((at_work && !reached).then(|| ui::banner(Tone::Warning, || t!("tills.in_no_network"))))
        .children(at_work.then(|| {
            part(
                || t!("tills.let_a_till_join"),
                match now.invitation.clone() {
                    Some(code) => inviting(t, code),
                    None => stack([setting(
                        || t!("tills.show_a_code"),
                        || t!("tills.show_a_code_help"),
                        ui::icon_button(
                            Kind::Primary,
                            icons::QR_CODE,
                            || t!("tills.show_a_code"),
                            move || t.invite(),
                        )
                        .disabled(move || t.desk.busy.get()),
                    )
                    .into_element()]),
                },
            )
        }))
        .children((!now.tills.is_empty()).then(|| {
            part(
                || t!("tills.the_tills"),
                stack(now.tills.iter().map(|of| listed(t, of.clone()))),
            )
        }))
        .child(part(|| t!("tills.keep_it_at_work"), stays_on([])))
        .child(settling())
        .child(stack([setting(
            || t!("tills.stop_being_the_main_till"),
            || t!("tills.stop_help"),
            ui::button(
                Kind::Ghost,
                || t!("tills.stop_being_the_main_till"),
                move || t.sure.set(Some(Sure::Leave)),
            ),
        )
        .into_element()]))
}

/// The code, to scan and to type.
fn inviting(t: Tills, code: InvitationDto) -> View {
    let until = clock::time(&code.until).unwrap_or_default();
    let scan = code.scan;
    ui::card()
        .p_5()
        .gap_4()
        .child(ui::body(|| t!("tills.on_the_other_till")))
        .child(
            ui::row()
                .flex_wrap()
                .items_start()
                .gap_5()
                .child(qr(
                    || t!("tills.the_code_to_scan"),
                    move || Some(scan.clone()),
                    || 172.0,
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(240.0))
                        .gap_3()
                        .child(ui::body(|| t!("tills.or_type")))
                        .child(
                            ui::inset().px_4().py_3().self_start().child(
                                ui::figure(code.code)
                                    .selectable(true)
                                    .font_family("monospace")
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_xl(),
                            ),
                        )
                        .child(ui::muted(move || t!("tills.good_until", time = until)))
                        .child(
                            ui::row()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    ui::button(
                                        Kind::Secondary,
                                        || t!("tills.show_a_new_code"),
                                        move || t.invite(),
                                    )
                                    .disabled(move || t.desk.busy.get()),
                                )
                                .child(
                                    ui::button(
                                        Kind::Ghost,
                                        || t!("tills.take_it_back"),
                                        move || t.take_back(),
                                    )
                                    .disabled(move || t.desk.busy.get()),
                                ),
                        ),
                ),
        )
}

/// Heard from so lately, in minutes, that it is there.
const THERE: u64 = 10;

fn listed(t: Tills, of: ShopTillDto) -> AnyElement {
    let (name, itself, seen) = (called(&of), of.itself, of.last_seen_at.clone());
    let there = seen
        .as_deref()
        .and_then(clock::minutes_since)
        .is_some_and(|n| n < THERE);
    setting(
        name,
        move || match &seen {
            _ if itself => t!("tills.this_one"),
            Some(_) if there => t!("tills.connected"),
            Some(at) => t!("tills.last_heard", when = clock::moment(at)),
            None => t!("settings.not_yet"),
        },
        view().children((!itself).then(|| {
            let named = called(&of);
            ui::button(
                Kind::Ghost,
                || t!("common.remove"),
                move || t.sure.set(Some(Sure::Remove(of.clone()))),
            )
            .accessibility_label(move || Some(SharedString::from(t!("tills.remove_name", name = named))))
        })),
    )
    .into_element()
}

fn joined(t: Tills, now: &ShopStatusDto) -> View {
    let (name, away) = (now.shop.clone(), now.sent_away);
    let again = move || {
        ui::row().child(ui::button(
            Kind::Primary,
            || t!("tills.join_the_main_till"),
            move || t.sure.set(Some(Sure::Join)),
        ))
    };
    view()
        .gap_5()
        .children(away.then(|| {
            view()
                .gap_3()
                .child(ui::banner(Tone::Danger, || t!("tills.it_was_removed")))
                .child(again())
        }))
        .children((!away).then(|| {
            ui::card().p_5().child(ui::marked(
                icons::MONITOR_SMARTPHONE,
                Tint::Blue,
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_1()
                    .child(ui::strong(move || t!("tills.this_till_is_of", shop = name)))
                    .child(ui::muted(|| t!("tills.it_sends_to_the_main_till"))),
            ))
        }))
        .children((!away).then(sending))
        .child(stack([setting(
            || t!("tills.leave_the_shop"),
            || t!("tills.leave_help"),
            ui::button(
                Kind::Ghost,
                || t!("tills.leave_the_shop"),
                move || t.sure.set(Some(Sure::Leave)),
            ),
        )
        .into_element()]))
}

fn dialog(t: Tills, what: Sure) -> AnyElement {
    let close = move || t.close();
    let busy = move || t.desk.busy.get();
    let ask = move |name: fn() -> String, words: View, action: AnyElement| {
        ui::modal(
            name,
            Width::Medium,
            close,
            view()
                .gap_4()
                .child(t.desk.trouble())
                .child(words)
                .child(ui::dialog_actions(close, action)),
        )
        .into_element()
    };
    match what {
        Sure::Make => ask(
            || t!("tills.make_this_the_main_till"),
            view()
                .gap_4()
                .child(ui::body(|| t!("tills.it_keeps_everything")))
                .children(
                    (os() == Os::Windows).then(|| ui::banner(Tone::Neutral, || t!("tills.windows_asks"))),
                ),
            ui::button(Kind::Primary, || t!("tills.make_it"), move || t.make())
                .disabled(busy)
                .into_element(),
        ),
        Sure::Join => join::dialog(close, move || {
            batch(|| {
                t.sure.set(None);
                t.leaving.set(true);
            });
        })
        .into_element(),
        Sure::Remove(of) => {
            let name = called(&of);
            ui::modal(
                {
                    let name = name.clone();
                    move || t!("tills.remove_name", name = name)
                },
                Width::Small,
                close,
                view()
                    .gap_4()
                    .child(t.desk.trouble())
                    .child(ui::body(|| t!("tills.remove_help")))
                    .child(ui::dialog_actions(
                        close,
                        ui::button(
                            Kind::Danger,
                            move || t!("tills.remove_name", name = name),
                            move || t.remove(&of),
                        )
                        .disabled(busy),
                    )),
            )
            .into_element()
        }
        Sure::Leave => {
            let main = untracked(|| t.now.get()).is_some_and(|n| n.part == ShopPart::Main);
            let name = if main {
                || t!("tills.stop_being_the_main_till")
            } else {
                || t!("tills.leave_the_shop")
            };
            let help = move || {
                if main {
                    t!("tills.stop_help")
                } else {
                    t!("tills.leave_help")
                }
            };
            ask(
                name,
                view().child(ui::body(help)),
                ui::button(Kind::Danger, name, move || t.leave())
                    .disabled(busy)
                    .into_element(),
            )
        }
    }
}
