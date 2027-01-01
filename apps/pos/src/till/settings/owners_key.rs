//! The recovery key: shown to the owner, printed as a sheet, typed back from the paper as a proof
//! that it is there, and replaced by a new one.

use super::{Desk, fault};
use crate::clock;
use crate::till::errors::describe;
use crate::till::receipts::failure;
use crate::ui::{self, Holds, Kind, Tone, Width, icons};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_domain::catalog::Tint;
use pos_runtime::api::backup;
use pos_runtime::api::backup::{KeyPartDto, KeySheetWordsDto, RecoveryKeyDto};
use pos_runtime::api::device::PrintedDto;

/// The words of the sheet, in the language the till is used in.
fn sheet(number: &str) -> KeySheetWordsDto {
    let today = clock::today();
    KeySheetWordsDto {
        title: t!("shell.recovery_key"),
        about: format!("{} · {today}", t!("keys.key_n", n = number)),
        steps: vec![
            t!("keys.sheet_keep_it_safe"),
            t!("keys.sheet_how_to_use_it"),
            t!("keys.sheet_paper_fades"),
        ],
    }
}

fn print(desk: Desk, number: String) {
    let words = sheet(&number);
    desk.run(
        move |s| async move { backup::security_key_sheet_print(&s, words).await },
        move |answer| match answer {
            Ok(PrintedDto::Printed) => desk.till.notices.done(t!("keys.the_sheet_was_printed")),
            Ok(PrintedDto::Failed { why }) => desk.problem.set(Some(failure(Some(&why)))),
            Ok(PrintedDto::Uncertain) => desk.problem.set(Some(t!("keys.look_whether_it_printed"))),
            Err(e) if e.code == ErrorCode::DeviceUnavailable => {
                desk.problem.set(Some(t!("keys.no_receipt_printer")));
            }
            Err(e) => desk.failed(&e),
        },
    );
}

/// The key, and then two of its groups typed back. `kept` hears that the owner has it on paper.
pub(super) fn key_dialog(
    desk: Desk,
    key: RecoveryKeyDto,
    close: impl Fn() + Copy + 'static,
    kept: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let checking = signal(false);
    let key = stored(key);
    ui::modal(
        || t!("shell.recovery_key"),
        Width::Medium,
        close,
        view().gap_4().child(desk.trouble()).child(
            when(checking, move || {
                type_back(desk, key.get(), move || checking.set(false), kept)
            })
            .otherwise(move || shown(desk, &key.get(), checking)),
        ),
    )
}

fn shown(desk: Desk, key: &RecoveryKeyDto, checking: Signal<bool>) -> View {
    let number = key.number.clone();
    let of = number.clone();
    let groups = (1..).zip(&key.groups).map(|(n, group)| {
        ui::row()
            .gap_3()
            .min_w(px(190.0))
            .flex_1()
            .child(ui::caption(format!("{n}")).w(px(16.0)))
            .child(
                ui::figure(group.clone())
                    .selectable(true)
                    .font_family("monospace")
                    .font_weight(FontWeight::SEMIBOLD),
            )
    });
    view()
        .gap_4()
        .child(ui::strong(move || t!("keys.key_n", n = of)))
        .child(
            ui::inset()
                .p_4()
                .flex_row()
                .flex_wrap()
                .gap_x_6()
                .gap_y_2()
                .children(groups),
        )
        .child(ui::body(|| t!("keys.print_it_or_write_it_down")))
        .child(ui::muted(|| t!("settings.anyone_with_this_key_and_a")))
        .child(
            ui::row()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(
                    ui::icon_button(
                        Kind::Secondary,
                        icons::PRINTER,
                        || t!("keys.print_the_sheet"),
                        move || print(desk, number.clone()),
                    )
                    .disabled(move || desk.busy.get()),
                )
                .child(ui::button(
                    Kind::Primary,
                    || t!("keys.i_have_it_on_paper"),
                    move || {
                        batch(|| {
                            desk.problem.set(None);
                            checking.set(true);
                        });
                    },
                )),
        )
}

/// Eight characters of the key and one that checks them.
const KEY_GROUP: usize = 9;

/// Two groups from the paper: what was only meant to be written down is not there.
fn type_back(
    desk: Desk,
    key: RecoveryKeyDto,
    back: impl Fn() + Copy + 'static,
    kept: impl Fn() + Copy + 'static,
) -> View {
    let typed = key.ask.map(|n| (n, signal(String::new())));
    let wrong = signal(None::<u8>);
    let send = move || {
        if desk.busy.get_untracked() || typed.iter().any(|(_, t)| t.with_untracked(String::is_empty)) {
            return;
        }
        wrong.set(None);
        let parts = typed.map(|(group, t)| KeyPartDto {
            group,
            typed: t.get_untracked(),
        });
        desk.run(
            move |s| async move { backup::security_recovery_key_confirmed(&s, parts.to_vec()).await },
            move |answer| match answer {
                Ok(_) => {
                    desk.till.notices.done(t!("keys.the_paper_is_right"));
                    kept();
                }
                Err(e) => match fault(&e).1.and_then(|n| n.parse().ok()) {
                    Some(n) => wrong.set(Some(n)),
                    None => desk.failed(&e),
                },
            },
        );
    };
    let fields = typed.iter().enumerate().map(|(at, (n, text))| {
        let (n, text) = (*n, *text);
        ui::field(
            move || t!("keys.group_n", n = n),
            ui::none,
            move || (wrong.get() == Some(n)).then(|| t!("keys.not_what_the_key_says")),
            ui::text_input(
                move || t!("keys.group_n", n = n),
                Holds::Groups(KEY_GROUP, 1),
                text,
            )
            .auto_focus(at == 0)
            .on_submit(ui::entered(move |_| send())),
        )
    });
    view()
        .gap_4()
        .child(ui::body(|| t!("keys.type_two_groups_from_your_paper")))
        .children(fields)
        .child(
            ui::row()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(ui::button(Kind::Secondary, || t!("common.back"), back).disabled(desk.busy))
                .child(
                    ui::button(Kind::Primary, || t!("keys.check_it"), send).disabled(move || {
                        desk.busy.get() || typed.iter().any(|(_, t)| t.with(|t| t.trim().is_empty()))
                    }),
                ),
        )
}

/// A new key in place of one that was lost or seen. `changed`: the app starts again.
pub(super) fn new_key_dialog(
    desk: Desk,
    close: impl Fn() + Copy + 'static,
    changed: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let pin = signal(String::new());
    let go = move || {
        let typed = pin.get_untracked();
        if typed.is_empty() {
            return;
        }
        pin.set(String::new());
        desk.run(
            move |s| async move { backup::security_recovery_key_change(&s, typed).await },
            move |answer| match answer {
                Ok(()) => changed(),
                Err(e) => desk.problem.set(Some(describe(&e))),
            },
        );
    };
    ui::modal(
        || t!("keys.a_new_recovery_key"),
        Width::Medium,
        close,
        view()
            .gap_4()
            .child(desk.trouble())
            .child(ui::marked(
                icons::KEY_ROUND,
                Tint::Amber,
                ui::body(|| t!("keys.when_a_new_key_helps")).flex_1(),
            ))
            .child(ui::banner(Tone::Warning, || {
                t!("keys.older_copies_need_the_old_key")
            }))
            .child(ui::field(
                || t!("recover.owners_pin"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("recover.owners_pin"), Holds::Pin, pin)
                    .auto_focus(true)
                    .on_submit(ui::entered(move |_| go())),
            ))
            .child(when(desk.busy, || ui::muted(|| t!("keys.changing_the_key"))))
            .child(ui::dialog_actions(
                close,
                ui::button(Kind::Primary, || t!("keys.change_and_restart"), go)
                    .disabled(move || desk.busy.get() || pin.with(String::is_empty)),
            )),
    )
}
