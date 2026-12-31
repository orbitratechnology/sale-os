//! The recovery key as someone types it from paper: followed group by group, so that a slip is
//! found where it is, or scanned from the printed sheet.

use crate::till::camera;
use crate::ui;
use nsh_core::prelude::*;
use pos_runtime::api::recover::{KeyTypedDto, recovery_key_typed};

/// How far the key is typed.
pub(in crate::till) fn typed(key: Signal<String>) -> Memo<KeyTypedDto> {
    computed(move || key.with(|k| recovery_key_typed(k)))
}

/// Where the key is typed. `problem` is what else is wrong with it.
pub(in crate::till) fn key_field(
    key: Signal<String>,
    problem: impl Fn() -> Option<String> + Clone + 'static,
) -> impl IntoElement {
    let so_far = typed(key);
    let note = move || {
        let t = so_far.get();
        Some(if t.whole {
            t!("keys.all_of_it_is_there")
        } else if t.old {
            t!("keys.an_older_key")
        } else if t.right > 0 {
            t!("keys.n_of_8_groups_are_right", n = t.right)
        } else {
            t!("keys.eight_groups_from_the_paper")
        })
    };
    ui::field(
        || t!("shell.recovery_key"),
        note,
        move || {
            let slip = so_far.get().wrong;
            slip.map(|n| t!("keys.group_n_is_wrong", n = n))
                .or_else(problem.clone())
        },
        camera::beside_text(
            ui::text_input(|| t!("shell.recovery_key"), key)
                .font_family("monospace")
                .multiline(true)
                .auto_focus(true)
                .auto_correct(false)
                .min_h(|| px(64.0)),
            key,
        ),
    )
}

/// Which key it is, for who has more than one paper.
pub(in crate::till) fn number(of: Option<&String>) -> Option<impl IntoElement + use<>> {
    let of = of.cloned()?;
    Some(ui::strong(move || t!("keys.it_opens_with_key_n", n = of)))
}
