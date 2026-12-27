//! One module per screen.

use super::state::Screen;
use crate::ui::{self, icons};
use nsh_core::prelude::*;

/// Checkout, which stays under the other screens.
pub fn till_screen() -> impl IntoElement {
    ui::page(|| t!("common.till"), view(), ui::loading())
}

pub fn screen(at: Screen) -> impl IntoElement {
    let name = at.clone();
    ui::page(
        move || name.title(),
        view(),
        ui::empty(icons::PACKAGE, move || at.title(), || t!("common.loading")),
    )
}
