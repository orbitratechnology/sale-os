//! The registers linked to the business, and cutting one off that was lost or sold.

use super::shell::{page, shown};
use super::state::{Page, office};
use crate::ui::{self, Brief, Kind, Width, icons};
use crate::{clock, words};
use nsh_core::prelude::*;
use pos_cloud_client::{self as cloud, Device};
use pos_domain::catalog::Tint;

pub fn registers() -> impl IntoElement {
    let office = office();
    let all = office.load(move || office.open(), |_| cloud::devices());
    let leaving = signal(None::<Device>);
    page(
        Page::Registers,
        view(),
        ui::scroller()
            .flex_1()
            .child(view().px(ui::edge).py_5().child(shown(all, move |devices| {
                let shop = untracked(|| office.open());
                let here = || devices.iter().filter(|d| Some(d.business_id) == shop);
                let mut linked: Vec<_> = here().filter(|d| d.linked()).cloned().collect();
                linked.sort_by(|a, b| a.register_code.cmp(&b.register_code));
                let mut gone: Vec<_> = here().filter(|d| !d.linked()).cloned().collect();
                gone.sort_by(|a, b| b.revoked_at.cmp(&a.revoked_at));
                view()
                    .max_w(px(760.0))
                    .gap_6()
                    .child(if linked.is_empty() {
                        ui::empty(
                            icons::MONITOR,
                            || t!("office.no_registers"),
                            || t!("office.no_business_help"),
                        )
                    } else {
                        ui::stack(linked.into_iter().map(|d| {
                            let asked = d.clone();
                            let row = ui::setting(
                                name(&d),
                                about(&d),
                                ui::button(
                                    Kind::Secondary,
                                    || t!("office.disconnect"),
                                    move || leaving.set(Some(asked.clone())),
                                )
                                .accessibility_label({
                                    let spoken = format!("{} {}", t!("office.disconnect"), name(&d));
                                    move || Some(SharedString::from(spoken.clone()))
                                }),
                            );
                            ui::row()
                                .pl_5()
                                .child(ui::mark(icons::MONITOR, Tint::Blue, ui::Slot::Small))
                                .child(row.flex_1())
                                .into_element()
                        }))
                    })
                    .children((!gone.is_empty()).then(|| {
                        ui::part(
                            || t!("office.disconnected"),
                            ui::card().px_4().py_1().child(ui::lines(
                                || t!("office.disconnected"),
                                gone.iter().map(past).collect(),
                            )),
                        )
                    }))
            })))
            .child(dynamic(move || {
                let d = leaving.get()?;
                Some(untracked(|| disconnecting(d, leaving, all)))
            })),
    )
}

fn name(d: &Device) -> String {
    format!("{} ({})", d.register_name, d.register_code)
}

fn system(d: &Device) -> String {
    match d.os_info.as_deref() {
        Some("windows") => "Windows".into(),
        Some("macos") => "macOS".into(),
        Some("linux") => "Linux".into(),
        Some("android") => "Android".into(),
        Some("ios") => "iOS".into(),
        other => other.unwrap_or_default().into(),
    }
}

fn about(d: &Device) -> String {
    let seen = match &d.last_seen_at {
        Some(at) => t!("office.last_seen", time = clock::moment(at)),
        None => t!("reports.not_heard_from_yet"),
    };
    words::joined([seen, system(d), format!("Sale OS {}", d.app_version)])
}

fn past(d: &Device) -> Brief {
    Brief {
        mark: Some(ui::Mark::Icon(icons::STORE, Tint::Slate)),
        title: name(d),
        detail: system(d),
        value: String::new(),
        state: d
            .revoked_at
            .as_ref()
            .map(|at| (ui::Tone::Neutral, clock::moment(at))),
    }
}

fn disconnecting(
    d: Device,
    leaving: Signal<Option<Device>>,
    all: super::state::Loaded<Vec<Device>>,
) -> impl IntoElement {
    let office = office();
    let (busy, problem) = (signal(false), signal(None::<String>));
    let title = t!("office.disconnect_name", name = name(&d));
    let go = move || {
        let said = t!("office.name_is_disconnected", name = name(&d));
        let id = d.device_id;
        busy.set(true);
        spawn(async move {
            let done = office.ask(cloud::disconnect(id)).await;
            batch(|| {
                busy.try_set(false);
                match done {
                    Ok(()) => {
                        office.notices.done(said);
                        all.refetch();
                        leaving.set(None);
                    }
                    Err(e) => {
                        problem.try_set(Some(e.says()));
                    }
                }
            });
        });
    };
    ui::modal(
        move || title.clone(),
        Width::Small,
        move || leaving.set(None),
        view()
            .gap_4()
            .child(ui::body(|| t!("office.disconnect_help")))
            .child(when(
                move || problem.get().is_some(),
                move || ui::banner(ui::Tone::Danger, move || problem.get().unwrap_or_default()),
            ))
            .child(ui::dialog_actions(
                move || leaving.set(None),
                ui::button(Kind::Danger, || t!("office.disconnect"), go).disabled(move || busy.get()),
            )),
    )
}
