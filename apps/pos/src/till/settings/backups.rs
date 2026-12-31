//! Backups: made by themselves, checked and restored here, with the recovery key that opens them
//! elsewhere, and everything the till holds as a file.

use super::Desk;
use crate::clock;
use crate::till::errors::{describe, describe_code};
use crate::till::records::{self, Loaded};
use crate::till::words::{file_size, restored, sales};
use crate::ui::{self, Kind, Tone, Width, icons, part, setting, stack};
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use pos_runtime::ApiError;
use pos_runtime::api::backup;
use pos_runtime::api::backup::{BackupCheckDto, BackupDto, BackupStatusDto};

/// How many are listed before "Show more".
const FIRST: usize = 8;

#[derive(Clone, PartialEq)]
enum Open {
    Key(String),
    Restore(BackupDto),
}

#[derive(Clone, Copy)]
struct Safe {
    desk: Desk,
    now: Loaded<BackupStatusDto>,
    open: Signal<Option<Open>>,
    checks: Signal<Vec<(String, BackupCheckDto)>>,
    /// Restored: the app starts again.
    restarting: Signal<bool>,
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

    /// Which backups the cloud has is asked apart, so the page does not wait for the network.
    fn look_in_cloud(self) {
        let till = self.desk.till;
        self.desk.start(async move {
            // When it cannot be reached, what is here is still shown.
            if let Ok(found) = till
                .ask(|s| async move { backup::backup_look_in_cloud(&s).await })
                .await
                && found.cloud.is_some()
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

    fn key(self) {
        self.desk.run(
            |s| async move { backup::security_recovery_key(&s).await },
            move |answer| match answer {
                Ok(key) => self.open.set(Some(Open::Key(key))),
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn export(self) {
        self.desk.run(
            |s| async move { backup::data_export_full(&s).await },
            move |answer| match answer {
                Ok(Some(f)) => self.desk.till.notices.done(t!(
                    "settings.exported_rows_rows_from_tables_tables",
                    rows = f.rows,
                    tables = f.tables,
                    path = f.path
                )),
                Ok(None) => {}
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn restore(self, id: String, sure: bool) {
        self.desk.run(
            move |s| async move { backup::backup_restore(&s, id, sure).await },
            move |answer| match answer {
                Ok(()) => batch(|| {
                    self.open.set(None);
                    self.restarting.set(true);
                }),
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
        restarting: signal(false),
    };
    safe.look_in_cloud();
    when(move || safe.restarting.get(), || ui::banner(Tone::Good, restored)).otherwise(move || {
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
                    Open::Key(key) => key_dialog(safe, key).into_element(),
                    Open::Restore(b) => restore_dialog(safe, &b).into_element(),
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
        let why = now.encryption_problem.clone();
        warnings.push(ui::banner(Tone::Warning, move || {
            let says = match &why {
                Some(why) => t!("settings.this_till_s_data_is_not_encrypted_why", why = why),
                None => t!("settings.this_tills_data_is_not_encrypted"),
            };
            if os() == Os::Windows {
                format!("{says}\n{}", t!("settings.use_bitlocker_on_this_computer_and"))
            } else {
                says
            }
        }));
    } else if !now.recovery_key_confirmed {
        warnings.push(ui::banner(Tone::Warning, || {
            t!("settings.write_the_recovery_key_down_and")
        }));
    }
    if now.second_folder_forgotten {
        warnings.push(ui::banner(Tone::Danger, || {
            t!("recover.the_second_folder_is_not_known_any_more")
        }));
    }
    if let Some(why) = now.second_folder_problem.clone() {
        warnings.push(ui::banner(Tone::Danger, move || {
            t!("settings.the_last_copy_to_the_second", why = why)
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
    let folder = now.second_folder.clone();
    let has_folder = folder.is_some();
    view()
        .gap_5()
        .children(warnings)
        .child(stack(
            [
                Some(setting(
                    || t!("settings.back_up_now"),
                    || t!("settings.sale_os_backs_up_this_till"),
                    press(|| t!("settings.back_up_now"), Safe::back_up),
                )),
                Some(setting(
                    || t!("settings.second_folder"),
                    move || match &folder {
                        Some(f) => t!("settings.copies_also_go_to_folder", folder = f),
                        None if os() == Os::Android => format!(
                            "{}\n{}",
                            t!("settings.no_second_folder_if_this_device"),
                            t!("settings.android_does_not_give_out_the_download_folder")
                        ),
                        None => t!("settings.no_second_folder_if_this_device"),
                    },
                    if has_folder {
                        ui::row()
                            .gap_2()
                            .child(press(
                                || t!("settings.stop_copying"),
                                |s| {
                                    s.change(
                                        |s| async move { backup::backup_clear_folder(&s).await },
                                        || None,
                                    );
                                },
                            ))
                            .child(press(|| t!("settings.change"), choose_folder))
                    } else {
                        ui::row().child(press(|| t!("settings.choose_a_folder"), choose_folder))
                    },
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
                        press(|| t!("settings.show_recovery_key"), Safe::key),
                    )
                }),
                Some(setting(
                    || t!("settings.export_all_data"),
                    || t!("settings.everything_this_till_holds_sales_returns"),
                    press(|| t!("settings.export_all_data_2"), Safe::export),
                )),
            ]
            .into_iter()
            .flatten()
            .map(IntoElement::into_element),
        ))
        .child(part(|| t!("settings.saved_backups"), saved(safe, now)))
}

fn choose_folder(safe: Safe) {
    safe.change(|s| async move { backup::backup_choose_folder(&s).await }, || None);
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
    let id = b.id.clone();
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
            if b.second_folder_only {
                all.push(t!("settings.second_folder_only"));
            }
            if b.cloud_only {
                all.push(t!("settings.in_the_cloud_only"));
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
                    icons::HISTORY,
                    || t!("settings.restore_2"),
                    move || safe.desk.busy.get(),
                    move || {
                        safe.desk.problem.set(None);
                        safe.open.set(Some(Open::Restore(b.clone())));
                    },
                )),
        )
        .into_element()
}

fn key_dialog(safe: Safe, key: String) -> impl IntoElement {
    ui::modal(
        || t!("shell.recovery_key"),
        Width::Medium,
        move || safe.open.set(None),
        view()
            .gap_4()
            .child(safe.desk.trouble())
            .child(
                ui::card().p_4().child(
                    ui::figure(key)
                        .selectable(true)
                        .text_center()
                        .font_weight(FontWeight::SEMIBOLD),
                ),
            )
            .child(ui::body(|| t!("settings.write_the_recovery_key_down_and")))
            .child(ui::muted(|| t!("settings.anyone_with_this_key_and_a")))
            .child(
                ui::row()
                    .justify_end()
                    .gap_2()
                    .child(ui::button(
                        Kind::Secondary,
                        || t!("settings.hide"),
                        move || safe.open.set(None),
                    ))
                    .child(
                        ui::button(
                            Kind::Primary,
                            || t!("settings.i_have_written_it_down"),
                            move || {
                                safe.change(
                                    |s| async move { backup::security_recovery_key_confirmed(&s).await },
                                    || None,
                                );
                            },
                        )
                        .disabled(move || safe.desk.busy.get()),
                    ),
            ),
    )
}

fn restore_dialog(safe: Safe, b: &BackupDto) -> impl IntoElement + use<> {
    let linked = untracked(|| safe.now.get()).is_some_and(|n| n.linked);
    let sure = signal(false);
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
            .child(ui::dialog_actions(
                move || safe.open.set(None),
                ui::button(
                    Kind::Danger,
                    || t!("settings.restore_and_restart"),
                    move || safe.restore(id.clone(), sure.get_untracked()),
                )
                .disabled(move || safe.desk.busy.get() || !linked && !sure.get()),
            )),
    )
}
