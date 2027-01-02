//! How this shop is set up, as a file for the owner's next shop to start from (ADR-044).

use super::Desk;
use crate::ui::{self, Kind, Tone, Width, icons, part};
use nsh_core::prelude::*;
use pos_runtime::api::setup_file::{self, SetupSavedDto};

pub(super) fn next_shop(desk: Desk) -> impl IntoElement {
    let open = signal(false);
    view()
        .child(part(
            || t!("setup_file.another_shop"),
            ui::card()
                .p_4()
                .gap_3()
                .child(ui::muted(|| t!("setup_file.another_shop_help")))
                .child(
                    ui::icon_button(
                        Kind::Secondary,
                        icons::FILE_DOWN,
                        || t!("setup_file.save_this_setup"),
                        move || open.set(true),
                    )
                    .self_start(),
                ),
        ))
        .child(when(open, move || dialog(desk, move || open.set(false))))
}

fn dialog(desk: Desk, close: impl Fn() + Copy + 'static) -> impl IntoElement {
    let costs = signal(false);
    let done = signal(None::<SetupSavedDto>);
    let save = move || {
        if desk.busy.get_untracked() {
            return;
        }
        let costs = costs.get_untracked();
        desk.run(
            move |s| async move { setup_file::shop_setup_save(&s, costs).await },
            move |answer| match answer {
                Ok(Some(file)) => done.set(Some(file)),
                Ok(None) => {}
                Err(e) => desk.failed(&e),
            },
        );
    };
    ui::modal(
        || t!("setup_file.save_this_setup"),
        Width::Medium,
        close,
        view().gap_4().child(desk.trouble()).child(dynamic(move || {
            let file = done.get();
            Some(untracked(|| match file {
                Some(file) => saved(&file, close),
                None => ask(desk, costs, save, close),
            }))
        })),
    )
}

fn ask(desk: Desk, costs: Signal<bool>, save: impl Fn() + 'static, close: impl Fn() + 'static) -> View {
    let list = |name: fn() -> String, what: fn() -> String| {
        view().gap_1().child(ui::strong(name)).child(ui::muted(what))
    };
    view()
        .gap_4()
        .child(list(|| t!("setup_file.in_it"), || t!("setup_file.what_is_in_it")))
        .child(list(
            || t!("setup_file.not_in_it"),
            || t!("setup_file.what_is_not_in_it"),
        ))
        .child(ui::toggle_row(
            || t!("setup_file.with_costs"),
            || t!("setup_file.with_costs_help"),
            move || costs.get(),
            move |on| costs.set(on),
        ))
        .child(ui::banner(Tone::Warning, || t!("setup_file.not_locked")))
        .child(when(desk.busy, || ui::muted(|| t!("export.writing_the_file"))))
        .child(ui::dialog_actions(
            close,
            ui::button(Kind::Primary, || t!("export.save_the_file"), save).disabled(desk.busy),
        ))
}

fn saved(file: &SetupSavedDto, close: impl Fn() + 'static) -> View {
    view()
        .gap_4()
        .child(ui::banner(
            Tone::Good,
            t!("setup_file.saved_as", file = file.file_name),
        ))
        .child(
            view()
                .child(ui::fact(|| t!("common.products"), file.products.to_string()))
                .child(ui::fact(|| t!("setup_file.photos"), file.photos.to_string())),
        )
        .child(ui::body(|| {
            t!("setup_file.how_to_use_it", start = t!("setup_file.start_from_it"))
        }))
        .child(
            ui::row()
                .justify_end()
                .child(ui::button(Kind::Primary, || t!("common.close"), close)),
        )
}
