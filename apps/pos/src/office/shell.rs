//! The frame around the pages: where to go, and what a page shows while it has nothing yet.

use super::state::{Loaded, Page, office};
use super::{account, products, registers, sales};
pub use crate::ui::phone;
use crate::ui::{self, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_cloud_client::Status;
use pos_domain::catalog::Tint;

fn icon(page: Page) -> ImageAsset {
    match page {
        Page::Sales => icons::CHART_COLUMN,
        Page::Products => icons::PACKAGE,
        Page::Registers => icons::MONITOR,
        Page::Account => icons::USER,
    }
}

/// As the same things look on a till.
fn tint(page: Page) -> Tint {
    match page {
        Page::Sales => Tint::Teal,
        Page::Products => Tint::Amber,
        Page::Registers | Page::Account => Tint::Slate,
    }
}

pub fn shell() -> impl IntoElement {
    let office = office();
    view()
        .flex_1()
        .min_h(px(0.0))
        .pt_safe_area()
        .flex_row()
        .child(when(|| !phone(), sidebar))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(dynamic(move || {
                    let page = office.page();
                    Some(untracked(|| match page {
                        Page::Sales => sales::sales().into_element(),
                        Page::Products => products::products().into_element(),
                        Page::Registers => registers::registers().into_element(),
                        Page::Account => account::account().into_element(),
                    }))
                }))
                .child(when(phone, move || {
                    ui::tab_row().children(Page::ALL.map(|p| {
                        ui::tab_item(
                            icon(p),
                            move || p.name(),
                            computed(move || office.page() == p),
                            move || office.go(p),
                        )
                    }))
                })),
        )
}

/// The same rail as a till's.
fn sidebar() -> impl IntoElement {
    let office = office();
    let name = move || office.business().map_or_else(|| "Sale OS".to_owned(), |b| b.name);
    view()
        .w(px(92.0))
        .flex_shrink(0.0)
        .bg(move || theme().card)
        .child(
            view()
                .items_center()
                .pt_4()
                .pb_3()
                .child(ui::monogram(name).tooltip(ui::tip(name))),
        )
        .child(
            view()
                .role(AccessibilityRole::Navigation)
                .label(|| SharedString::from(t!("shell.go_to")))
                .flex_1()
                .px_2()
                .gap_1()
                .children(Page::ALL.map(|p| {
                    ui::rail_item(
                        icon(p),
                        move || p.name(),
                        computed(move || office.page() == p),
                        None,
                        move || office.go(p),
                    )
                })),
        )
        .child(
            view().px_2().pb_3().child(
                ui::rail_item(
                    icons::LOG_OUT,
                    || t!("office.sign_out"),
                    computed(|| false),
                    None,
                    move || office.sign_out(),
                )
                .tooltip(ui::tip(move || office.email())),
            ),
        )
}

/// Which business it is about: a choice among several.
fn whose() -> impl IntoElement {
    let office = office();
    view()
        .child(when(
            move || office.only_one() && !phone(),
            move || {
                ui::row()
                    .gap_2()
                    .pr_2()
                    .child(ui::quiet_icon(icons::STORE))
                    .child(
                        ui::strong(move || office.business().map(|b| b.name).unwrap_or_default())
                            .number_of_lines(1),
                    )
            },
        ))
        .child(office.picker())
}

/// A page about the business that is looked at. Without one in use it says why, and what to do.
pub fn page(which: Page, actions: impl IntoElement, content: impl IntoElement) -> impl IntoElement {
    let office = office();
    let content = view()
        .flex_1()
        .min_h(px(0.0))
        .style_when(move || office.open().is_none(), |s| s.hidden())
        .child(content);
    ui::page(
        ui::Mark::Icon(icon(which), tint(which)),
        move || which.name(),
        ui::row().gap_2().flex_wrap().child(whose()).child(actions),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(when(
                move || office.open().is_none(),
                move || {
                    dynamic(move || {
                        Some(match office.business() {
                            None => ui::empty(
                                icons::STORE,
                                || t!("office.no_business"),
                                || t!("office.no_business_help"),
                            ),
                            Some(b) => ui::empty(
                                icons::BAN,
                                b.name,
                                if b.status == Status::Deleted {
                                    t!("office.is_being_deleted_see_account")
                                } else {
                                    t!("office.is_suspended")
                                },
                            ),
                        })
                    })
                },
            ))
            .child(content),
    )
}

/// What `loaded` says, in a part that scrolls. The figures stay while they are read again, but
/// not once that failed: they would be of something else than was asked for.
pub fn shown<T: 'static, E: IntoElement>(loaded: Loaded<T>, show: impl Fn(&T) -> E + 'static) -> View {
    let show = std::rc::Rc::new(show);
    view().child(dynamic(move || {
        if let Some(e) = loaded.error() {
            return Some(
                view()
                    .gap_3()
                    .items_start()
                    .child(ui::banner(Tone::Danger, e.says()))
                    .child(ui::icon_button(
                        Kind::Secondary,
                        icons::REFRESH_CW,
                        || t!("shell.try_again"),
                        move || loaded.refetch(),
                    ))
                    .into_element(),
            );
        }
        let value = loaded.get();
        let show = show.clone();
        Some(untracked(|| match value {
            Some(value) => show(&value).into_element(),
            None => ui::loading().into_element(),
        }))
    }))
}
