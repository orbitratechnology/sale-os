//! ADR-023: the till's data is encrypted and this device does not have the key (a new Windows
//! account, a reinstalled computer, a data folder brought from elsewhere). The owner types the
//! recovery key; the runtime checks it, keeps it in the keychain and restarts the app.

use crate::till::errors::describe;
use crate::till::state::till;
use crate::ui::{self, Kind, Tone};
use nsh_core::prelude::*;
use pos_runtime::api;

/// The key's length in characters, without its separators.
const LENGTH: usize = 64;

#[component]
pub fn Unlock() -> impl IntoElement {
    let store = till();
    let key = signal(String::new());
    let problem = signal(None::<String>);
    let busy = signal(false);
    let done = signal(false);
    let whole = computed(move || {
        key.with(|k| k.chars().filter(|c| !c.is_whitespace() && *c != '-').count() == LENGTH)
    });
    let unlock = move || {
        if busy.get_untracked() || !whole.get_untracked() {
            return;
        }
        let typed = key.get_untracked();
        busy.set(true);
        problem.set(None);
        spawn(async move {
            let answer = store
                .ask(move |s| async move { api::backup::db_unlock(&s, typed).await })
                .await;
            busy.set(false);
            match answer {
                Ok(()) => done.set(true),
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    };
    ui::card()
        .w(relative(1.0))
        .max_w(px(560.0))
        .p_6()
        .gap_4()
        .child(ui::heading(|| t!("shell.this_tills_data_is_locked")))
        .child(ui::body(|| {
            t!(
                "shell.sale_os_keeps_this_tills_data",
                key = t!("common.recovery_key")
            )
        }))
        .child(
            when(done, || {
                ui::banner(Tone::Good, || {
                    if os().is_desktop() {
                        t!("shell.unlocked_sale_os_is_restarting")
                    } else {
                        t!("shell.unlocked_open_again")
                    }
                })
            })
            .otherwise(move || {
                view()
                    .gap_4()
                    .child(ui::field(
                        || t!("shell.recovery_key"),
                        ui::none,
                        move || problem.get(),
                        ui::text_input(|| t!("shell.recovery_key"), key)
                            .font_family("monospace")
                            .multiline(true)
                            .auto_focus(true)
                            .auto_correct(false)
                            .min_h(|| px(64.0)),
                    ))
                    .child(
                        ui::button(Kind::Primary, || t!("shell.unlock"), unlock)
                            .disabled(move || busy.get() || !whole.get())
                            .self_end(),
                    )
                    .child(ui::caption(|| t!("shell.without_the_recovery_key_the_data")))
            }),
        )
}
