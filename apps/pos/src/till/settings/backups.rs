//! Backups: made by themselves, checked and restored here, with the recovery key that opens them
//! elsewhere, and everything the till holds as a file.

use super::Desk;
use super::export::export_dialog;
use super::owners_key::{key_dialog, new_key_dialog};
use crate::clock;
use crate::till::drives;
use crate::till::errors::{describe, describe_code};
use crate::till::records::{self, Loaded};
use crate::till::start::key::{key_field, typed};
use crate::till::words::{file_size, key_changed, restored, sales, without_a_copy};
use crate::ui::{self, Kind, Tone, Width, icons, part, setting, stack};
use nsh_base::ButtonElement;
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_domain::catalog::Tint;
use pos_runtime::ApiError;
use pos_runtime::CopiesNow;
use pos_runtime::api::backup;
use pos_runtime::api::backup::{
    BackupCheckDto, BackupDto, BackupPlaceDto, BackupStatusDto, DriveAnswerDto, DriveCodeDto, RecoveryKeyDto,
};
use pos_runtime::drives::Company;
use std::time::Duration;

/// How often the page looks what the copies do.
const LOOK: Duration = Duration::from_secs(1);
/// How many are listed before "Show more".
const FIRST: usize = 8;

#[derive(Clone, PartialEq)]
enum Open {
    Key(RecoveryKeyDto),
    NewKey,
    Export,
    Restore(BackupDto),
    /// The owner lets Sale OS into their drive.
    Drive(DriveCodeDto),
}

/// Why the app starts again.
#[derive(Clone, Copy, PartialEq)]
enum Again {
    Restored,
    NewKey,
}

#[derive(Clone, Copy)]
struct Safe {
    desk: Desk,
    now: Loaded<BackupStatusDto>,
    open: Signal<Option<Open>>,
    checks: Signal<Vec<(String, BackupCheckDto)>>,
    restarting: Signal<Option<Again>>,
    copies: Signal<CopiesNow>,
}

fn why(kind: &str) -> String {
    match kind {
        "hourly" => t!("settings.hourly"),
        "daily" => t!("settings.daily"),
        "shutdown" => t!("settings.when_the_app_closed"),
        "pre_migration" => t!("settings.before_an_update"),
        "manual" => t!("settings.made_by_hand"),
        "pre_restore" => t!("settings.before_a_restore"),
        other => other.to_owned(),
    }
}

impl Safe {
    /// Something that answers with how the backups are now.
    fn change<F>(
        self,
        ask: impl FnOnce(std::sync::Arc<pos_runtime::AppServices>) -> F + 'static,
        said: impl FnOnce() -> Option<String> + 'static,
    ) where
        F: Future<Output = Result<BackupStatusDto, ApiError>> + Send + 'static,
    {
        self.desk.run(ask, move |answer| match answer {
            Ok(_) => {
                self.open.set(None);
                if let Some(said) = said() {
                    self.desk.till.notices.done(said);
                }
                self.now.again();
            }
            Err(e) if e.code == ErrorCode::ValidationFailed => {
                self.desk.problem.set(Some(t!("backups.copies_already_go_there")));
            }
            Err(e) => self.desk.failed(&e),
        });
    }

    fn back_up(self) {
        self.desk.run(
            |s| async move { backup::backup_now(&s).await },
            move |answer| match answer {
                Ok(b) => {
                    let size = file_size(b.size_kb);
                    let n = b.sales.unwrap_or(0);
                    self.desk.till.notices.done(if n == 1 {
                        t!("settings.backed_up_n_sale_size", n = n, size = size)
                    } else {
                        t!("settings.backed_up_n_sales_size", n = n, size = size)
                    });
                    self.now.again();
                }
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    /// How far the uploads are; the page is read anew when a copy arrived, or did not.
    fn watch_copies(self) {
        let now = self.desk.till.with_services(pos_runtime::AppServices::copies_now);
        let before = self.copies.get_untracked();
        if before == now {
            return;
        }
        let news = before.changes != now.changes || before.sending.len() != now.sending.len();
        self.copies.set(now);
        if news {
            self.now.again();
        }
    }

    /// Asks for a code, then waits until the owner has answered on their phone.
    fn sign_in(self, company: Company, place: Option<String>) {
        self.desk.run(
            move |s| async move { backup::backup_drive_sign_in(&s, company, place).await },
            move |answer| match answer {
                Ok(code) => {
                    self.ask(Open::Drive(code.clone()));
                    self.wait_for_the_owner(code);
                }
                Err(e) => self.desk.problem.set(Some(drives::wrong(&e))),
            },
        );
    }

    fn wait_for_the_owner(self, code: DriveCodeDto) {
        let till = self.desk.till;
        self.desk.start(async move {
            loop {
                let answer = till
                    .ask(|s| async move { backup::backup_drive_signed_in(&s).await })
                    .await;
                // Closed, or there is another code by now.
                let this = Open::Drive(code.clone());
                if self.open.with_untracked(|open| *open != Some(this)) {
                    return;
                }
                let trouble = match answer {
                    Ok(DriveAnswerDto::Waiting) => continue,
                    Ok(DriveAnswerDto::Done) => {
                        let drive = code.company.drive();
                        till.notices.done(t!("drives.copies_go_there_now", drive = drive));
                        None
                    }
                    Ok(other) => drives::trouble(other),
                    Err(e) => Some(drives::wrong(&e)),
                };
                batch(|| {
                    self.open.set(None);
                    self.desk.problem.set(trouble);
                });
                self.now.again();
                return;
            }
        });
    }

    /// Which backups the cloud has is asked apart, so the page does not wait for the network.
    fn look_in_cloud(self) {
        let till = self.desk.till;
        self.desk.start(async move {
            // When it cannot be reached, what is here is still shown.
            if let Ok(found) = till
                .ask(|s| async move { backup::backup_look_in_cloud(&s).await })
                .await
                && (found.cloud.is_some() || found.places.iter().any(|p| p.company.is_some()))
            {
                self.now.again();
            }
        });
    }

    fn send(self) {
        self.desk.run(
            |s| async move { backup::backup_send_to_cloud(&s).await },
            move |answer| {
                match answer {
                    Ok(_) => self
                        .desk
                        .till
                        .notices
                        .done(t!("settings.backup_sent_to_the_cloud")),
                    Err(e) => self.desk.failed(&e),
                }
                self.now.again();
            },
        );
    }

    /// Reads the copy in a place back.
    fn check_place(self, id: String) {
        self.desk.run(
            move |s| async move { backup::backup_check_place(&s, id).await },
            move |answer| {
                match answer {
                    Ok(true) => self.desk.till.notices.done(t!("backups.the_copy_is_whole")),
                    Ok(false) => self
                        .desk
                        .till
                        .notices
                        .problem(t!("backups.the_copy_is_damaged_a_new_one_follows")),
                    Err(e) => self.desk.failed(&e),
                }
                self.now.again();
            },
        );
    }

    /// Saves a backup as a file, or hands it to another app on a phone; without an id a new one.
    fn save_copy(self, id: Option<String>) {
        self.desk.run(
            move |s| async move { backup::backup_save_copy(&s, id).await },
            move |answer| match answer {
                Ok(Some(name)) => {
                    // A phone shows its own sheet.
                    if os().is_desktop() {
                        self.desk.till.notices.done(t!("backups.saved_as", name = name));
                    }
                    self.now.again();
                }
                Ok(None) => self.now.again(),
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn check(self, id: String) {
        let asked = id.clone();
        self.desk.run(
            move |s| async move { backup::backup_verify(&s, asked).await },
            move |answer| match answer {
                Ok(c) => {
                    let (good, says) = match &c {
                        c if c.restorable => (true, t!("settings.whole")),
                        c if c.too_new => (false, t!("settings.from_a_newer_version")),
                        _ => (false, t!("common.damaged")),
                    };
                    self.checks.update(|all| {
                        all.retain(|(b, _)| *b != id);
                        all.push((id, c));
                    });
                    if good {
                        self.desk.till.notices.done(says);
                    } else {
                        self.desk.till.notices.problem(says);
                    }
                }
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn ask(self, what: Open) {
        batch(|| {
            self.desk.problem.set(None);
            self.open.set(Some(what));
        });
    }

    fn key(self) {
        self.desk.run(
            |s| async move { backup::security_recovery_key(&s).await },
            move |answer| match answer {
                Ok(key) => self.open.set(Some(Open::Key(key))),
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn restore(self, id: String, sure: bool, key: Option<String>) {
        self.desk.run(
            move |s| async move { backup::backup_restore(&s, id, sure, key).await },
            move |answer| match answer {
                Ok(()) => batch(|| {
                    self.open.set(None);
                    self.restarting.set(Some(Again::Restored));
                }),
                Err(e) if e.code == ErrorCode::StoreLocked => {
                    self.desk
                        .problem
                        .set(Some(t!("setup.that_key_does_not_open_this_backup")));
                }
                Err(e) => self.desk.problem.set(Some(describe(&e))),
            },
        );
    }
}

pub(super) fn backups() -> impl IntoElement {
    let desk = Desk::new();
    let safe = Safe {
        desk,
        now: records::load(
            desk.till,
            || (),
            |s, ()| async move { backup::backup_status(&s).await },
        ),
        open: signal(None),
        checks: signal(Vec::new()),
        restarting: signal(None),
        copies: signal(desk.till.with_services(pos_runtime::AppServices::copies_now)),
    };
    set_interval(LOOK, move || safe.watch_copies());
    safe.look_in_cloud();
    let again = move || {
        ui::banner(Tone::Good, move || match safe.restarting.get() {
            Some(Again::NewKey) => key_changed(),
            _ => restored(),
        })
    };
    when(move || safe.restarting.get().is_some(), again).otherwise(move || {
        let close = move || safe.open.set(None);
        view()
            .gap_5()
            .child(when(
                move || safe.open.with(Option::is_none),
                move || safe.desk.trouble(),
            ))
            .child(safe.now.show(move |now| panels(safe, now)))
            .child(dynamic(move || {
                let what = safe.open.get()?;
                Some(untracked(|| match what {
                    Open::Key(key) => key_dialog(desk, key, close, move || {
                        close();
                        safe.now.again();
                    })
                    .into_element(),
                    Open::NewKey => new_key_dialog(desk, close, move || {
                        batch(|| {
                            close();
                            safe.restarting.set(Some(Again::NewKey));
                        });
                    })
                    .into_element(),
                    Open::Export => export_dialog(desk, close).into_element(),
                    Open::Restore(b) => restore_dialog(safe, &b).into_element(),
                    Open::Drive(code) => ui::modal(
                        move || t!("drives.sign_in_to", drive = code.company.drive()),
                        Width::Medium,
                        close,
                        view()
                            .gap_5()
                            .child(drives::code(&code))
                            .child(drives::what_it_sees()),
                    )
                    .into_element(),
                }))
            }))
    })
}

fn panels(safe: Safe, now: &BackupStatusDto) -> View {
    let busy = move || safe.desk.busy.get();
    let press = move |name: fn() -> String, act: fn(Safe)| {
        ui::button(Kind::Secondary, name, move || act(safe)).disabled(busy)
    };
    let mut warnings = Vec::new();
    if !now.encrypted {
        warnings.push(ui::banner(Tone::Warning, move || {
            let says = t!("settings.this_tills_data_is_not_encrypted");
            if os() == Os::Windows {
                format!("{says}\n{}", t!("settings.use_bitlocker_on_this_computer_and"))
            } else {
                says
            }
        }));
    } else if !now.recovery_key_confirmed {
        warnings.push(ui::banner(Tone::Warning, || t!("keys.put_the_key_on_paper")));
    }
    if now.places_forgotten {
        warnings.push(ui::banner(Tone::Danger, || {
            t!("backups.the_places_are_not_known_any_more")
        }));
    }
    if let Some(code) = now.cloud.as_ref().and_then(|c| c.problem) {
        warnings.push(ui::banner(Tone::Warning, move || {
            t!(
                "settings.the_last_backup_did_not_reach_the_cloud",
                why = describe_code(code)
            )
        }));
    }
    let after = now.remind_after;
    view()
        .gap_5()
        .children(warnings)
        .child(how_safe(now))
        .child(part(|| t!("backups.where_copies_go"), places(safe, now)))
        .child(stack(
            [
                Some(setting(
                    || t!("settings.back_up_now"),
                    || t!("settings.sale_os_backs_up_this_till"),
                    press(|| t!("settings.back_up_now"), Safe::back_up),
                )),
                Some(setting(
                    || t!("backups.save_or_share_a_copy"),
                    if now.encrypted {
                        || t!("backups.save_or_share_a_copy_help")
                    } else {
                        || t!("backups.save_or_share_a_plain_copy_help")
                    },
                    press(|| t!("backups.save_or_share"), |s| s.save_copy(None)),
                )),
                Some(setting(
                    || t!("backups.remind_me"),
                    || t!("backups.remind_me_help"),
                    ui::choice(
                        || t!("backups.remind_me"),
                        || [1, 3, 7, 14, 30, 0].map(|d| (d.to_string(), days(d))).to_vec(),
                        move || after.to_string(),
                        move |chosen| {
                            let Ok(days) = chosen.parse() else { return };
                            safe.change(
                                move |s| async move { backup::backup_remind_after(&s, days).await },
                                || None,
                            );
                        },
                    ),
                )),
                now.cloud.as_ref().map(|c| {
                    let (last, encrypted) = (c.last_at.clone(), now.encrypted);
                    setting(
                        || t!("settings.backups_in_the_cloud"),
                        move || match &last {
                            _ if !encrypted => t!("settings.not_sent_this_till_is_not_encrypted"),
                            Some(at) => t!("settings.one_a_day_the_last_is_of", when = clock::moment(at)),
                            None => t!("settings.one_a_day_none_sent_yet"),
                        },
                        press(|| t!("settings.send_now"), Safe::send)
                            .disabled(move || !encrypted || safe.desk.busy.get()),
                    )
                }),
                now.encrypted.then(|| {
                    setting(
                        || t!("shell.recovery_key"),
                        || {
                            t!(
                                "settings.this_tills_data_and_its_backups",
                                key = t!("common.recovery_key")
                            )
                        },
                        ui::row()
                            .flex_shrink(1.0)
                            .flex_wrap()
                            .gap_2()
                            .child(press(|| t!("settings.show_recovery_key"), Safe::key))
                            .child(press(|| t!("keys.new_key"), |s| s.ask(Open::NewKey))),
                    )
                }),
                Some(setting(
                    || t!("settings.export_all_data"),
                    || t!("settings.everything_this_till_holds_sales_returns"),
                    press(|| t!("settings.export_all_data_2"), |s| s.ask(Open::Export)),
                )),
            ]
            .into_iter()
            .flatten()
            .map(IntoElement::into_element),
        ))
        .child(part(|| t!("settings.saved_backups"), saved(safe, now)))
}

/// How long the reminder waits.
fn days(n: u32) -> String {
    match n {
        0 => t!("backups.never"),
        1 => t!("backups.after_a_day"),
        n => t!("backups.after_n_days", n = n),
    }
}

/// The one thing to know: whether the shop would survive the loss of this device.
fn how_safe(now: &BackupStatusDto) -> View {
    let (safe_at, without) = (now.safe_at.clone(), now.days_without);
    let (tint, mark) = match (&safe_at, without) {
        (Some(_), None) => (Tint::Green, icons::SHIELD_CHECK),
        _ => (Tint::Amber, icons::TRIANGLE_ALERT),
    };
    let away = safe_at.is_some();
    ui::card().p_5().child(ui::marked(
        mark,
        tint,
        view()
            .flex_1()
            .gap_1()
            .child(ui::strong(move || match (&safe_at, without) {
                (_, Some(n)) => without_a_copy(n),
                (Some(at), None) => t!("backups.a_copy_left_this_till", when = clock::moment(at)),
                (None, None) => t!("backups.no_copy_has_left_this_till"),
            }))
            .child(ui::muted(move || {
                if away && without.is_none() {
                    t!("backups.the_shop_can_come_back")
                } else {
                    t!("backups.everything_goes_with_this_device")
                }
            })),
    ))
}

/// This device and every place, with what is known of each, and how to add one.
fn places(safe: Safe, now: &BackupStatusDto) -> View {
    let here = now.backups.iter().find(|b| b.only_in.is_none() && !b.cloud_only);
    let last = here.map(|b| b.created_at.clone());
    let device = place_row(
        view().child(ui::quiet_icon(if os().is_desktop() {
            icons::MONITOR
        } else {
            icons::SMARTPHONE
        })),
        || t!("recover.this_device"),
        move || match &last {
            Some(at) => t!("backups.last_copy", when = clock::moment(at)),
            None => t!("settings.no_backups_yet_the_first_is"),
        },
        None,
        None,
        ui::row(),
    );
    let rows = std::iter::once(device).chain(now.places.iter().map(|p| place(safe, p.clone())));
    let rows: Vec<AnyElement> = rows.map(IntoElement::into_element).collect();
    let (folders, companies, room) = (now.drives.clone(), now.sign_in_to.clone(), now.room);
    let add = room.then(|| {
        let others = folders.into_iter().map(move |d| {
            let (id, name) = (d.id, d.name);
            let brand = ui::Brand::of_folder(&name).map(|b| ui::logo(b, 20.0));
            ui::button(Kind::Secondary, name, move || {
                let id = id.clone();
                safe.change(
                    move |s| async move { backup::backup_add_drive(&s, id).await },
                    || Some(t!("backups.copies_go_there_now")),
                );
            })
            .flex_row_reverse()
            .children(brand)
            .disabled(move || safe.desk.busy.get())
        });
        let sign_in = companies.into_iter().map(move |of| {
            ui::button(
                Kind::Secondary,
                move || t!("drives.sign_in_to_button", drive = of.drive()),
                move || safe.sign_in(of, None),
            )
            .flex_row_reverse()
            .children(ui::Brand::of_folder(of.drive()).map(|b| ui::logo(b, 20.0)))
            .disabled(move || safe.desk.busy.get())
        });
        setting(
            || t!("backups.add_a_place"),
            || match os() {
                Os::Android => format!(
                    "{}\n{}",
                    t!("backups.add_a_place_help_phone"),
                    t!("settings.android_does_not_give_out_the_download_folder")
                ),
                Os::Ios => t!("backups.add_a_place_help_phone"),
                _ => t!("backups.add_a_place_help"),
            },
            ui::row()
                .flex_shrink(1.0)
                .flex_wrap()
                .gap_2()
                .child(
                    ui::button(
                        Kind::Secondary,
                        || t!("settings.choose_a_folder"),
                        move || {
                            safe.change(|s| async move { backup::backup_add_folder(&s).await }, || None);
                        },
                    )
                    .disabled(move || safe.desk.busy.get()),
                )
                .children(others)
                .children(sign_in),
        )
        .into_element()
    });
    stack(rows.into_iter().chain(add))
}

fn place_row(
    mark: View,
    name: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    state: Option<(Tone, fn() -> String)>,
    help: Option<ButtonElement>,
    end: impl IntoElement,
) -> View {
    ui::row()
        .gap_3()
        .px_5()
        .py_3()
        .min_h(px(60.0))
        .child(mark)
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .child(ui::strong(name))
                .child(ui::caption(detail))
                .children(state.map(|(tone, says)| ui::row().child(ui::badge(tone, says))))
                .children(help.map(|button| ui::row().pt_1().child(button))),
        )
        .child(end)
}

fn place(safe: Safe, p: BackupPlaceDto) -> View {
    let state: Option<(Tone, fn() -> String)> = if p.sign_in {
        Some((Tone::Warning, || t!("drives.sign_in_again")))
    } else if p.full {
        Some((Tone::Danger, || t!("drives.no_room_there")))
    } else if p.damaged {
        Some((Tone::Danger, || t!("backups.the_copy_is_damaged")))
    } else if p.problem.is_some() {
        Some((Tone::Danger, || t!("backups.the_last_copy_failed")))
    } else if p.same_disk {
        Some((Tone::Warning, || t!("backups.on_the_same_disk")))
    } else if p.away && p.company.is_some() {
        Some((Tone::Neutral, || t!("drives.no_connection_now")))
    } else if p.away {
        Some((Tone::Neutral, || t!("backups.not_there_now")))
    } else {
        None
    };
    let detail = {
        let p = p.clone();
        move || {
            let mut all = vec![match &p.last_at {
                Some(at) => t!("backups.last_copy", when = clock::moment(at)),
                None => t!("backups.no_copy_yet"),
            }];
            all.extend(
                p.checked_at
                    .as_ref()
                    .map(|at| t!("backups.checked", when = clock::moment(at))),
            );
            if p.online {
                all.push(t!("backups.one_a_day"));
            }
            let mut says = all.join(" · ");
            let under_way = safe
                .copies
                .with(|c| c.sending.iter().find(|(id, _)| *id == p.id).map(|(_, n)| *n));
            if let Some(n) = under_way {
                says = t!("drives.n_percent_is_there", n = n);
            } else if p.sign_in {
                says = format!("{says}\n{}", t!("drives.why_sign_in_again"));
            } else if let Some(why) = &p.problem {
                says = format!("{says}\n{why}");
            } else if p.same_disk {
                says = format!("{says}\n{}", t!("backups.if_the_disk_dies"));
            }
            says
        }
    };
    let (named, copy, check, gone) = (p.name.clone(), p.id.clone(), p.id.clone(), p.id.clone());
    let busy = move || safe.desk.busy.get();
    let again = p.company.filter(|_| p.sign_in).map(|of| {
        let id = p.id.clone();
        ui::button(
            Kind::Secondary,
            || t!("drives.sign_in_again"),
            move || safe.sign_in(of, Some(id.clone())),
        )
        .disabled(busy)
    });
    let on_its_own = p.company.is_some();
    let menu = ui::more_menu(move || t!("backups.actions_for", name = named))
        .child(ui::menu_action(
            icons::HISTORY,
            || t!("backups.copy_now"),
            busy,
            move || {
                let id = copy.clone();
                safe.change(
                    move |s| async move { backup::backup_copy_now(&s, id).await },
                    // A drive's goes there while the page is used.
                    move || (!on_its_own).then(|| t!("backups.copied")),
                );
            },
        ))
        .child(ui::menu_action(
            icons::CIRCLE_CHECK,
            || t!("backups.read_back_and_check"),
            busy,
            move || safe.check_place(check.clone()),
        ))
        .child(ui::menu_action(
            icons::X,
            || t!("settings.stop_copying"),
            busy,
            move || {
                let id = gone.clone();
                safe.change(
                    move |s| async move { backup::backup_remove_place(&s, id).await },
                    || None,
                );
            },
        ));
    let mark = ui::place_mark(&p.name, p.online);
    place_row(mark, p.name, detail, state, again, menu)
}

fn saved(safe: Safe, now: &BackupStatusDto) -> View {
    let all = now.backups.clone();
    if all.is_empty() {
        return ui::card()
            .p_4()
            .child(ui::muted(|| t!("settings.no_backups_yet_the_first_is")));
    }
    let every = signal(all.len() <= FIRST);
    let linked = now.linked;
    view()
        .gap_2()
        .child(dynamic(move || {
            let shown = if every.get() { all.len() } else { FIRST };
            Some(untracked(|| stack(all.iter().take(shown).map(|b| line(safe, b.clone())))).into_element())
        }))
        .child(when(
            move || !every.get(),
            move || {
                ui::row().child(ui::button(
                    Kind::Ghost,
                    || t!("common.show_more"),
                    move || every.set(true),
                ))
            },
        ))
        .children(linked.then(|| ui::caption(|| t!("settings.this_till_is_linked_to_the"))))
}

fn line(safe: Safe, b: BackupDto) -> AnyElement {
    let made = clock::moment(&b.created_at);
    let about = made.clone();
    let (id, save) = (b.id.clone(), b.id.clone());
    let checked = {
        let id = b.id.clone();
        computed(move || {
            safe.checks.with(|all| {
                all.iter()
                    .find(|(b, _)| *b == id)
                    .map(|(_, c)| (c.restorable, c.too_new))
            })
        })
    };
    let detail = {
        let b = b.clone();
        move || {
            let mut all = vec![why(&b.kind)];
            all.extend(b.sales.map(sales));
            all.push(file_size(b.size_kb));
            if let Some(place) = &b.only_in {
                all.push(t!("backups.only_in", place = place));
            }
            if b.cloud_only {
                all.push(t!("settings.in_the_cloud_only"));
            }
            if b.old_key {
                all.push(t!("keys.needs_the_old_key"));
            }
            all.join(" · ")
        }
    };
    ui::row()
        .gap_3()
        .px_5()
        .py_2()
        .min_h(px(48.0))
        .child(view().flex_1().child(ui::strong(made)).child(ui::caption(detail)))
        .child(dynamic(move || {
            checked.get().map(|(whole, new)| {
                ui::badge(if whole { Tone::Good } else { Tone::Danger }, move || {
                    match (whole, new) {
                        (true, _) => t!("settings.whole"),
                        (_, true) => t!("settings.from_a_newer_version"),
                        _ => t!("common.damaged"),
                    }
                })
                .into_element()
            })
        }))
        .child(
            ui::more_menu(move || t!("settings.actions_for_the_backup_of", when = about))
                .child(ui::menu_action(
                    icons::CIRCLE_CHECK,
                    || t!("settings.check"),
                    move || safe.desk.busy.get(),
                    move || safe.check(id.clone()),
                ))
                .child(ui::menu_action(
                    icons::HARD_DRIVE,
                    || t!("backups.save_or_share"),
                    move || safe.desk.busy.get(),
                    move || safe.save_copy(Some(save.clone())),
                ))
                .child(ui::menu_action(
                    icons::HISTORY,
                    || t!("settings.restore_2"),
                    move || safe.desk.busy.get(),
                    move || safe.ask(Open::Restore(b.clone())),
                )),
        )
        .into_element()
}

fn restore_dialog(safe: Safe, b: &BackupDto) -> impl IntoElement + use<> {
    let linked = untracked(|| safe.now.get()).is_some_and(|n| n.linked);
    let sure = signal(false);
    // From before the till got a new key.
    let old = b.old_key;
    let key = signal(String::new());
    let typed = typed(key);
    let (when_made, n, id) = (clock::moment(&b.created_at), b.sales.unwrap_or(0), b.id.clone());
    let lost = when_made.clone();
    ui::modal(
        || t!("settings.restore_a_backup"),
        Width::Medium,
        move || safe.open.set(None),
        view()
            .gap_4()
            .child(safe.desk.trouble())
            .child(ui::body(move || {
                if n == 1 {
                    t!("settings.restore_the_backup_made_when_n", when = when_made, n = n)
                } else {
                    t!(
                        "settings.restore_the_backup_made_when_n_sales_the",
                        when = when_made,
                        n = n
                    )
                }
            }))
            .child(if linked {
                ui::body(|| t!("settings.sales_returns_and_stock_changes_made")).into_element()
            } else {
                ui::tick(
                    move || t!("settings.i_understand_that_sales_returns_and", when = lost),
                    move || sure.get(),
                    move |on| sure.set(on),
                )
                .into_element()
            })
            .children(old.then(|| {
                view()
                    .gap_4()
                    .child(ui::body(|| t!("keys.made_with_the_old_key")))
                    .child(key_field(key, ui::none))
            }))
            .child(when(safe.desk.busy, || ui::muted(|| t!("settings.restoring"))))
            .child(ui::dialog_actions(
                move || safe.open.set(None),
                ui::button(
                    Kind::Danger,
                    || t!("settings.restore_and_restart"),
                    move || {
                        let key = old.then(|| key.get_untracked());
                        safe.restore(id.clone(), sure.get_untracked(), key);
                    },
                )
                .disabled(move || {
                    safe.desk.busy.get() || !linked && !sure.get() || old && !typed.get().whole
                }),
            )),
    )
}
