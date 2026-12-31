//! A till whose data is damaged: Sale OS finds its newest good backup, says what comes back, and an
//! owner's PIN puts it in place. On a screen of its own when the data does not open, in a dialog
//! when the till still runs.

use super::back::{Asking, facts};
use super::key::{key_field, number, typed};
use crate::clock;
use crate::till::errors::describe;
use crate::till::words::restored;
use crate::ui::{self, Kind, Tone, setting, stack};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_runtime::ApiError;
use pos_runtime::api::recover as api;
use pos_runtime::api::recover::{FoundBackupDto, RepairDto};

#[derive(Clone, PartialEq)]
enum At {
    Looking,
    /// None that is good was found, or another is wanted.
    Choosing(Vec<FoundBackupDto>),
    Key(FoundBackupDto),
    Found(RepairDto),
}

#[derive(Clone, Copy)]
struct Repair {
    asking: Asking,
    at: Signal<At>,
    key: Signal<String>,
    pin: Signal<String>,
    pin_field: ElementRef,
    done: Signal<bool>,
}

impl Repair {
    fn look(self) {
        self.asking.ask(
            |s| async move { api::repair_offer(&s).await },
            move |answer| match answer {
                Ok(Some(found)) => self.at.set(At::Found(found)),
                Ok(None) => self.at.set(At::Choosing(Vec::new())),
                Err(e) => {
                    self.at.set(At::Choosing(Vec::new()));
                    self.asking.problem.set(Some(describe(&e)));
                }
            },
        );
    }

    fn chosen(self, answer: Result<Option<Vec<FoundBackupDto>>, ApiError>) {
        match answer {
            Ok(Some(found)) if found.is_empty() => {
                self.asking.problem.set(Some(t!("recover.no_backups_there")));
            }
            Ok(Some(found)) => self.at.set(At::Choosing(found)),
            Ok(None) => {}
            Err(e) => self.asking.problem.set(Some(describe(&e))),
        }
    }

    fn check(self, of: FoundBackupDto, typed: bool) {
        let key = typed.then(|| self.key.get_untracked());
        let id = of.id.clone();
        self.asking.ask(
            move |s| async move { api::repair_check(&s, id, key).await },
            move |answer| match answer {
                Ok(found) => self.at.set(At::Found(found)),
                Err(e) if e.code == ErrorCode::StoreLocked && !typed => self.at.set(At::Key(of)),
                Err(e) => self.asking.failed(&e),
            },
        );
    }

    fn go(self, id: String) {
        let (key, pin) = (self.key.get_untracked(), self.pin.get_untracked());
        if pin.is_empty() {
            return;
        }
        self.pin.set(String::new());
        self.asking.ask(
            move |s| async move { api::repair(&s, id, Some(key), pin).await },
            move |answer| match answer {
                Ok(_) => self.done.set(true),
                Err(e) => {
                    self.asking.problem.set(Some(describe(&e)));
                    self.pin_field.focus();
                }
            },
        );
    }
}

pub fn repair() -> impl IntoElement {
    let r = Repair {
        asking: Asking::new(),
        at: signal(At::Looking),
        key: signal(String::new()),
        pin: signal(String::new()),
        pin_field: element_ref(),
        done: signal(false),
    };
    r.look();
    when(r.done, || ui::banner(Tone::Good, restored)).otherwise(move || {
        view()
            .gap_4()
            .child(ui::body(|| t!("recover.nothing_was_deleted")))
            .child(r.asking.trouble())
            .child(dynamic(move || {
                let at = r.at.get();
                Some(untracked(|| match at {
                    At::Looking => view().child(ui::muted(|| t!("recover.looking_for_a_good_backup"))),
                    At::Choosing(found) => choosing(r, found),
                    At::Key(of) => with_key(r, of),
                    At::Found(found) => offered(r, found),
                }))
            }))
    })
}

fn others(r: Repair) -> View {
    ui::row()
        .flex_wrap()
        .gap_2()
        .child(
            ui::button(
                Kind::Secondary,
                || t!("recover.a_stick_or_folder"),
                move || {
                    r.asking.ask(
                        |s| async move { api::recover_choose_folder(&s).await },
                        move |answer| r.chosen(answer),
                    );
                },
            )
            .disabled(r.asking.busy),
        )
        .child(
            ui::button(
                Kind::Secondary,
                || t!("recover.one_file"),
                move || {
                    r.asking.ask(
                        |s| async move { api::recover_choose_file(&s).await },
                        move |answer| match answer {
                            Ok(Some(one)) => r.check(one, false),
                            Ok(None) => {}
                            Err(e) => r.asking.problem.set(Some(describe(&e))),
                        },
                    );
                },
            )
            .disabled(r.asking.busy),
        )
}

fn choosing(r: Repair, found: Vec<FoundBackupDto>) -> View {
    let none = found.is_empty();
    let rows = found.into_iter().take(12).map(move |of| {
        let made = clock::moment(&of.created_at);
        let (named, of_kb) = (made.clone(), of.size_kb);
        setting(
            made,
            move || crate::till::words::file_size(of_kb),
            ui::button(
                Kind::Secondary,
                || t!("setup.choose"),
                move || r.check(of.clone(), false),
            )
            .accessibility_label(move || {
                Some(SharedString::from(t!("setup.choose_the_backup_of", when = named)))
            })
            .disabled(r.asking.busy),
        )
        .into_element()
    });
    let rows: Vec<AnyElement> = rows.collect();
    view()
        .gap_4()
        .children(none.then(|| ui::body(|| t!("recover.no_good_backup_was_found"))))
        .children((!none).then(|| stack(rows)))
        .child(others(r))
}

fn with_key(r: Repair, of: FoundBackupDto) -> View {
    let typed = typed(r.key);
    view()
        .gap_4()
        .child(ui::body(|| {
            t!("recover.type_the_key", key = t!("common.recovery_key"))
        }))
        .children(number(of.key.as_ref()))
        .child(key_field(r.key, ui::none))
        .child(
            ui::button(
                Kind::Primary,
                || t!("common.next"),
                move || r.check(of.clone(), true),
            )
            .disabled(move || r.asking.busy.get() || !typed.get().whole)
            .self_end(),
        )
}

fn offered(r: Repair, found: RepairDto) -> View {
    let (since, whole) = (found.sales_since, found.whole);
    let id = found.till.backup.id.clone();
    let by_key = id.clone();
    view()
        .gap_4()
        .child(ui::strong(|| t!("recover.a_good_backup_was_found")))
        .child(ui::inset().p_4().child(facts(&found.till)))
        .child(ui::body(move || match since {
            0 if whole => t!("recover.nothing_was_sold_since"),
            0 => t!("recover.nothing_since_can_be_read"),
            1 => t!("recover.one_sale_since_comes_back"),
            n => t!("recover.n_sales_since_come_back", n = n),
        }))
        .children((!whole).then(|| ui::banner(Tone::Warning, || t!("recover.some_sales_may_be_missing"))))
        .child(ui::field(
            || t!("recover.owners_pin"),
            ui::none,
            ui::none,
            ui::text_input(|| t!("recover.owners_pin"), r.pin)
                .masked(true)
                .keyboard_type(KeyboardType::Number)
                .auto_focus(true)
                .element_ref(&r.pin_field)
                .on_submit(ui::entered(move |_| r.go(by_key.clone()))),
        ))
        .child(when(r.asking.busy, || {
            ui::muted(|| t!("setup.bringing_the_till_back"))
        }))
        .child(
            ui::row()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(
                    ui::button(
                        Kind::Ghost,
                        || t!("recover.another_backup"),
                        move || r.at.set(At::Choosing(Vec::new())),
                    )
                    .disabled(r.asking.busy),
                )
                .child(
                    ui::button(
                        Kind::Primary,
                        || t!("recover.repair_and_restart"),
                        move || r.go(id.clone()),
                    )
                    .disabled(move || r.asking.busy.get() || r.pin.with(String::is_empty)),
                ),
        )
}
