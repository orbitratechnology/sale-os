//! The frame around the pages: where to go, and what a page shows while it has nothing yet.

use super::state::{Loaded, Page, office};
use super::{account, products, registers, sales};
use crate::ui::{self, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_cloud_client::Status;
use pos_domain::catalog::Tint;

/// As narrow as a phone: the pages are named at the bottom.
pub fn phone() -> bool {
    window().width.0 < 760.0
}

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

fn sidebar() -> impl IntoElement {
    let office = office();
    view()
        .w(px(220.0))
        .flex_shrink(0.0)
        .bg(move || theme().card)
        .border_r_1()
        .border_color(move || theme().border)
        .child(
            view()
                .px_4()
                .pt_4()
                .pb_3()
                .gap_3()
                .child(
                    view()
                        .child(
                            ui::strong(move || {
                                match office.business() {
                                    // With several, the picker below names it.
                                    Some(b) if office.only_one() => b.name,
                                    _ => "Sale OS".to_owned(),
                                }
                            })
                            .number_of_lines(1),
                        )
                        .child(ui::caption(|| t!("office.back_office"))),
                )
                .child(office.picker()),
        )
        .child(
            view()
                .role(AccessibilityRole::Navigation)
                .label(|| SharedString::from(t!("shell.go_to")))
                .flex_1()
                .px_2()
                .gap(px(2.0))
                .children(Page::ALL.map(|p| {
                    ui::nav_item(
                        icon(p),
                        tint(p),
                        move || p.name(),
                        computed(move || office.page() == p),
                        None,
                        move || office.go(p),
                    )
                })),
        )
        .child(
            view()
                .p_2()
                .gap_1()
                .border_t_1()
                .border_color(move || theme().border)
                .child(ui::caption(move || office.email()).number_of_lines(1).px_2())
                .child(
                    ui::icon_button(
                        Kind::Ghost,
                        icons::LOG_OUT,
                        || t!("office.sign_out"),
                        move || office.sign_out(),
                    )
                    .justify_start(),
                ),
        )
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
        ui::row()
            .gap_2()
            .flex_wrap()
            .child(when(phone, move || office.picker()))
            .child(actions),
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
