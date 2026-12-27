//! The camera as a scanner, on phones and tablets: a photo of a barcode goes where a scan goes.

use super::checkout::cart::{cart, new_scan};
use super::native::native;
use super::notices::Notices;
use super::state::till;
use crate::scan::photo;
use crate::ui::{self, icons};
use nsh_base::theme;
use nsh_core::geometry::DevicePixels;
use nsh_core::prelude::*;
use nsh_extra::camera::{self, DENIED, PhotoRequest};
use pos_runtime::dto::ScanSourceDto;

/// `field` with a button beside it that scans with the camera, where there is one.
pub fn beside(field: impl IntoElement) -> View {
    ui::row()
        .flex_1()
        .min_w(px(200.0))
        .gap_2()
        .child(field)
        .child(button())
}

/// Scans with the camera; not there on a device without one.
pub fn button() -> impl IntoElement {
    button_for(|| ())
}

/// The same, for one of several places a scan could go: `choose` makes it this one.
pub fn button_for(choose: impl Fn() + Copy + 'static) -> impl IntoElement {
    let here = native();
    when(
        move || here.has_camera(),
        move || {
            let scan = scanner();
            let press = move || {
                choose();
                scan();
            };
            ui::tool_button(icons::CAMERA, || t!("common.scan_with_the_camera"), press)
                .w(ui::tall_height())
                .min_h(ui::tall_height())
                .border_1()
                .border_color(move || theme().border)
        },
    )
}

fn scanner() -> impl Fn() + Copy + 'static {
    let (store, cart) = (till(), cart());
    let notices: Notices = store.notices;
    move || {
        store.start(async move {
            let mut request = PhotoRequest::default();
            request.max_dimension = Some(DevicePixels(photo::LONGEST_SIDE));
            let taken = match camera::take_photo(request).await {
                Ok(Some(photo)) => photo,
                Ok(None) => return,
                Err(e) if e.code.as_deref() == Some(DENIED) => {
                    return notices.problem(t!("common.sale_os_may_not_use_the_camera"));
                }
                Err(e) => {
                    tracing::warn!("no photo to scan: {e}");
                    return notices.problem(t!("common.the_camera_did_not_give_a_photo"));
                }
            };
            let bytes = taken.data;
            let Some(code) = background(async move { photo::read(&bytes) })
                .await
                .ok()
                .flatten()
            else {
                return notices.problem(t!("common.no_barcode_in_that_photo"));
            };
            if !store.heard(&code) {
                cart.submit(code, new_scan(), ScanSourceDto::Scanner);
            }
        });
    }
}
