//! Everything the till holds, as one file: locked with a password unless the owner says otherwise.

use super::Desk;
use crate::ui::{self, Holds, Kind, Tone, Width};
use nsh_core::prelude::*;
use pos_runtime::api::backup::{self, DataExportDto, EXPORT_PASSWORD_SHORTEST};

pub(super) fn export_dialog(desk: Desk, close: impl Fn() + Copy + 'static) -> impl IntoElement {
    let locked = signal(true);
    let password = signal(backup::export_password_suggested().unwrap_or_default());
    let done = signal(None::<DataExportDto>);
    let short = computed(move || {
        locked.get() && password.with(|p| p.trim().chars().count() < EXPORT_PASSWORD_SHORTEST)
    });
    let save = move || {
        if desk.busy.get_untracked() || short.get_untracked() {
            return;
        }
        let password = locked.get_untracked().then(|| password.get_untracked());
        desk.run(
            move |s| async move { backup::data_export_full(&s, password).await },
            move |answer| match answer {
                Ok(Some(file)) => done.set(Some(file)),
                Ok(None) => {}
                Err(e) => desk.failed(&e),
            },
        );
    };
    ui::modal(
        || t!("settings.export_all_data"),
        Width::Medium,
        close,
        view().gap_4().child(desk.trouble()).child(dynamic(move || {
            let file = done.get();
            Some(untracked(|| match file {
                Some(file) => saved(&file, locked.get().then(|| password.get()), close),
                None => ask(desk, locked, password, short, save, close),
            }))
        })),
    )
}

fn ask(
    desk: Desk,
    locked: Signal<bool>,
    password: Signal<String>,
    short: Memo<bool>,
    save: impl Fn() + Copy + 'static,
    close: impl Fn() + 'static,
) -> View {
    view()
        .gap_4()
        .child(ui::body(|| {
            t!("settings.everything_this_till_holds_sales_returns")
        }))
        .child(ui::toggle_row(
            || t!("export.lock_it_with_a_password"),
            || t!("export.what_opens_it"),
            move || locked.get(),
            move |on| locked.set(on),
        ))
        .child(when(locked, || ui::logo(ui::Brand::SevenZip, 28.0)))
        .child(
            when(locked, move || {
                ui::field(
                    || t!("settings.password"),
                    || Some(t!("export.write_the_password_down")),
                    move || {
                        short
                            .get()
                            .then(|| t!("export.at_least_n_characters", n = EXPORT_PASSWORD_SHORTEST))
                    },
                    ui::text_input(|| t!("settings.password"), Holds::Words(128), password)
                        .font_family("monospace")
                        .auto_correct(false)
                        .on_submit(ui::entered(move |_| save())),
                )
            })
            .otherwise(|| ui::banner(Tone::Warning, || t!("export.anyone_can_read_it"))),
        )
        .child(when(desk.busy, || ui::muted(|| t!("export.writing_the_file"))))
        .child(ui::dialog_actions(
            close,
            ui::button(Kind::Primary, || t!("export.save_the_file"), save)
                .disabled(move || desk.busy.get() || short.get()),
        ))
}

/// Where it is, and its password once more: nothing else tells it.
fn saved(file: &DataExportDto, password: Option<String>, close: impl Fn() + 'static) -> View {
    let says = t!(
        "settings.exported_rows_rows_from_tables_tables",
        rows = file.rows,
        tables = file.tables,
        path = file.path
    );
    view()
        .gap_4()
        .child(ui::banner(Tone::Good, says))
        .children(password.map(|password| {
            view()
                .gap_3()
                .child(ui::body(|| t!("export.write_the_password_down")))
                .child(
                    ui::inset().p_4().child(
                        ui::figure(password)
                            .selectable(true)
                            .font_family("monospace")
                            .text_center()
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
                )
        }))
        .child(
            ui::row()
                .justify_end()
                .child(ui::button(Kind::Primary, || t!("common.close"), close)),
        )
}
