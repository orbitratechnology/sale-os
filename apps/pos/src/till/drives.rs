//! Letting Sale OS into the owner's drive on the web: the page they open on their phone and the code
//! they type in there. No password is typed on the till.

use super::errors::describe;
use super::qr::qr;
use crate::ui::{self, Kind, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_runtime::ApiError;
use pos_runtime::api::backup::{DriveAnswerDto, DriveCodeDto};

/// `google.com/device`: as a person types it.
fn typed(page: &str) -> String {
    let page = page.split_once("://").map_or(page, |(_, rest)| rest);
    page.strip_prefix("www.")
        .unwrap_or(page)
        .trim_end_matches('/')
        .to_owned()
}

/// What the owner does now, and that the till waits for it.
pub(super) fn code(of: &DriveCodeDto) -> View {
    let (page, says, open) = (of.page.clone(), typed(&of.page), of.page.clone());
    let (drive, minutes) = (of.company.drive(), of.minutes);
    let step = |n: u8, text: AnyElement| {
        ui::row()
            .items_start()
            .gap_3()
            .child(ui::strong(format!("{n}")).w(px(14.0)))
            .child(view().flex_1().min_w(px(0.0)).gap_1().child(text))
    };
    let address = view()
        .gap_1()
        .child(ui::body(|| t!("drives.open_this_page_on_your_phone")))
        .child(ui::strong(says).selectable(true));
    let typing = view()
        .gap_2()
        .child(ui::body(|| t!("drives.type_this_code_there")))
        .child(
            ui::inset().px_4().py_3().self_start().child(
                ui::figure(of.user_code.clone())
                    .selectable(true)
                    .font_family("monospace")
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_xl(),
            ),
        );
    let agree = ui::body(move || t!("drives.choose_your_account_and_allow", drive = drive));
    view()
        .gap_5()
        .children(ui::Brand::of_folder(drive).map(|b| ui::logo(b, 40.0)))
        .child(
            ui::row()
                .flex_wrap()
                .items_start()
                .gap_5()
                .child(qr(
                    || t!("drives.the_page_as_a_code"),
                    move || Some(page.clone()),
                    || 148.0,
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(240.0))
                        .gap_4()
                        .child(step(1, address.into_element()))
                        .child(step(2, typing.into_element()))
                        .child(step(3, agree.into_element())),
                ),
        )
        // The till may be the only phone there is.
        .children((!os().is_desktop()).then(|| {
            ui::row().child(ui::icon_button(
                Kind::Secondary,
                icons::EXTERNAL_LINK,
                || t!("drives.open_the_page_here"),
                move || drop(open_url(open.clone())),
            ))
        }))
        .child(
            ui::row()
                .gap_3()
                .role(AccessibilityRole::Status)
                .child(
                    image(icons::LOADER_CIRCLE)
                        .size(px(18.0))
                        .tint_color(move || theme().muted_foreground)
                        .animate_spin(),
                )
                .child(ui::muted(move || t!("drives.waiting_for_you", n = minutes)).flex_1()),
        )
}

/// What Sale OS sees there, before anyone signs in.
pub(super) fn what_it_sees() -> impl IntoElement {
    ui::muted(|| t!("drives.only_its_own_files"))
}

/// Why nothing came of it; none while it goes on, or when it worked.
pub(super) fn trouble(answer: DriveAnswerDto) -> Option<String> {
    match answer {
        DriveAnswerDto::Waiting | DriveAnswerDto::Done => None,
        DriveAnswerDto::Declined => Some(t!("drives.it_was_not_allowed")),
        DriveAnswerDto::Expired => Some(t!("drives.the_code_ran_out")),
    }
}

/// The same for an error on the way.
pub(super) fn wrong(e: &ApiError) -> String {
    match e.code {
        ErrorCode::SyncOffline => t!("drives.no_connection"),
        ErrorCode::StoreIo => t!("drives.it_did_not_work"),
        _ => describe(e),
    }
}

#[cfg(test)]
mod tests {
    use super::typed;

    #[test]
    fn an_address_is_short_to_type() {
        assert_eq!(typed("https://www.google.com/device"), "google.com/device");
        assert_eq!(
            typed("https://microsoft.com/devicelogin"),
            "microsoft.com/devicelogin"
        );
    }
}
