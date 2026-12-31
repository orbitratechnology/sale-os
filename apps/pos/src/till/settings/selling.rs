//! How this till's checkout is laid out: by the kind of shop, or as it was chosen for this device.

use super::{general, payments};
use crate::till::checkout::{cart, layout};
use crate::till::state::till;
use crate::ui::{self, part};
use nsh_core::prelude::*;

pub(super) fn selling() -> impl IntoElement {
    let c = cart::cart();
    view()
        .gap_6()
        .child(when(
            move || till().owns(),
            || part(|| t!("setup.kind_of_shop"), general::kind_of_shop()),
        ))
        .child(when(
            move || till().owns(),
            || part(|| t!("server.orders_mode"), general::orders()),
        ))
        .child(when(
            move || till().owns(),
            || part(|| t!("payments.qr_payments"), payments::code()),
        ))
        .child(part(
            || t!("layout.checkout_layout"),
            view()
                .gap_4()
                .child(ui::muted(|| t!("layout.this_device_only")))
                .child(layout::chooser(c))
                .child(ui::row().child(layout::as_the_shop(c))),
        ))
}
