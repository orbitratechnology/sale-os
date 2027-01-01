//! Where the shop's data is: on this device, in copies, over the internet, and who can read it.
//! It says what is so on this till now, and nothing it cannot answer for.

use super::Desk;
use crate::till::native::updates;
use crate::till::records;
use crate::till::state::Screen;
use crate::ui::{self, Kind, icons, part, stack};
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;
use pos_runtime::api::backup::{self, BackupStatusDto};
use pos_runtime::api::shop::ShopPart;
use pos_runtime::api::sync::{self, SyncStatusDto};

pub(super) fn your_data() -> impl IntoElement {
    let desk = Desk::new();
    let now = records::load(
        desk.till,
        || (),
        |s, ()| async move { Ok((backup::backup_status(&s).await?, sync::sync_status(&s).await?)) },
    );
    let open = move |page: &str| {
        let to = Screen::Settings {
            group: Some(page.to_owned()),
        };
        desk.till.go(to);
    };
    now.show(move |(backups, cloud)| {
        view()
            .gap_5()
            .child(in_short(backups, cloud))
            .child(part(
                || t!("data.where_it_is"),
                stack(places(backups, cloud).map(IntoElement::into_element)),
            ))
            .child(part(
                || t!("data.over_the_internet"),
                stack(internet(backups, cloud).map(IntoElement::into_element)),
            ))
            .child(part(
                || t!("data.who_can_read_it"),
                stack(readers(cloud).map(IntoElement::into_element)),
            ))
            .child(
                ui::row()
                    .flex_wrap()
                    .gap_2()
                    .child(ui::button(
                        Kind::Secondary,
                        || t!("settings.backups"),
                        move || open("backups"),
                    ))
                    .child(ui::button(
                        Kind::Secondary,
                        || t!("tills.several_tills"),
                        move || open("tills"),
                    ))
                    .child(ui::button(
                        Kind::Secondary,
                        || t!("common.cloud"),
                        move || open("cloud"),
                    )),
            )
    })
}

/// Whether the cloud has this till's sales.
fn linked(cloud: &SyncStatusDto) -> bool {
    matches!(cloud.link_state.as_str(), "linked" | "linking") && !shop(cloud)
}

/// Whether it is one of several tills that need no cloud.
fn shop(cloud: &SyncStatusDto) -> bool {
    cloud.part != ShopPart::Alone
}

fn in_short(backups: &BackupStatusDto, cloud: &SyncStatusDto) -> View {
    let (linked, shop, encrypted) = (linked(cloud), shop(cloud), backups.encrypted);
    let good = encrypted && !linked;
    ui::card().p_5().child(ui::marked(
        if encrypted { icons::LOCK } else { icons::LOCK_OPEN },
        if encrypted { Tint::Green } else { Tint::Amber },
        view()
            .flex_1()
            .gap_1()
            .child(ui::strong(move || {
                if linked {
                    t!("data.here_and_in_your_cloud")
                } else if shop {
                    t!("data.on_the_shops_tills")
                } else {
                    t!("data.it_stays_with_you")
                }
            }))
            .child(ui::muted(move || {
                if good && shop {
                    t!("data.on_the_shops_tills_what")
                } else if good {
                    t!("data.no_account_no_cloud")
                } else if linked {
                    t!("data.the_cloud_has_the_sales")
                } else {
                    t!("settings.this_tills_data_is_not_encrypted")
                }
            })),
    ))
}

/// One thing that is so.
fn says(
    mark: impl IntoElement,
    name: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
) -> View {
    ui::row()
        .items_start()
        .gap_3()
        .px_5()
        .py_3()
        .child(view().mt(px(2.0)).child(mark))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .child(ui::strong(name))
                .child(ui::caption(detail)),
        )
}

fn places(backups: &BackupStatusDto, cloud: &SyncStatusDto) -> impl Iterator<Item = View> + use<> {
    let (encrypted, part) = (backups.encrypted, cloud.part);
    let device = says(
        ui::quiet_icon(if os().is_desktop() {
            icons::MONITOR
        } else {
            icons::SMARTPHONE
        }),
        || t!("recover.this_device"),
        move || {
            if encrypted {
                t!("data.everything_encrypted_here")
            } else {
                t!("data.everything_open_here")
            }
        },
    );
    let copies = backups.places.clone().into_iter().map(move |p| {
        let online = p.online;
        says(ui::place_mark(&p.name, online), p.name, move || {
            match (encrypted, online) {
                (true, true) => t!("data.encrypted_backups_on_a_drive"),
                (true, false) => t!("data.encrypted_backups"),
                (false, _) => t!("data.open_backups"),
            }
        })
    });
    let cloud = linked(cloud).then(|| {
        says(
            ui::quiet_icon(icons::CLOUD),
            || t!("data.the_shops_cloud"),
            || t!("data.what_the_cloud_has"),
        )
    });
    let others = match part {
        ShopPart::Alone => None,
        ShopPart::Main => Some(says(
            ui::quiet_icon(icons::MONITOR_SMARTPHONE),
            || t!("data.the_other_tills"),
            || t!("data.the_other_tills_what"),
        )),
        ShopPart::Joined => Some(says(
            ui::quiet_icon(icons::MONITOR),
            || t!("data.the_main_till"),
            || t!("data.the_main_till_what"),
        )),
    };
    std::iter::once(device).chain(others).chain(copies).chain(cloud)
}

fn internet(backups: &BackupStatusDto, cloud: &SyncStatusDto) -> impl Iterator<Item = View> + use<> {
    let drives = backups.places.iter().any(|p| p.online);
    let linked = linked(cloud);
    let sent = [
        linked.then(|| {
            says(
                ui::quiet_icon(icons::CLOUD),
                || t!("data.to_your_cloud"),
                || t!("data.to_your_cloud_what"),
            )
        }),
        drives.then(|| {
            says(
                ui::quiet_icon(icons::HARD_DRIVE),
                || t!("data.to_your_drive"),
                || t!("data.to_your_drive_what"),
            )
        }),
        updates::known().then(|| {
            says(
                ui::quiet_icon(icons::DOWNLOAD),
                || t!("data.newer_versions"),
                || t!("data.newer_versions_what"),
            )
        }),
    ];
    let nothing = sent.iter().all(Option::is_none).then(|| {
        says(
            ui::quiet_icon(icons::CLOUD_OFF),
            || t!("data.nothing_goes_out"),
            || t!("data.nothing_goes_out_what"),
        )
    });
    nothing.into_iter().chain(sent.into_iter().flatten())
}

fn readers(cloud: &SyncStatusDto) -> impl Iterator<Item = View> + use<> {
    let linked = linked(cloud);
    [
        says(
            ui::quiet_icon(icons::USERS),
            || t!("data.you_and_your_staff"),
            || t!("data.you_and_your_staff_what"),
        ),
        says(
            ui::quiet_icon(icons::KEY_ROUND),
            || t!("data.whoever_has_the_key"),
            || t!("data.whoever_has_the_key_what"),
        ),
        says(
            ui::quiet_icon(icons::SHIELD_CHECK),
            || t!("data.the_makers_of_sale_os"),
            move || {
                if linked {
                    t!("data.the_makers_linked")
                } else {
                    t!("data.the_makers_not_linked")
                }
            },
        ),
        says(
            ui::quiet_icon(icons::CREDIT_CARD),
            || t!("data.card_numbers"),
            || t!("data.card_numbers_what"),
        ),
    ]
    .into_iter()
}
