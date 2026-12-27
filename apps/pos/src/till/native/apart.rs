//! Reports in a window of their own, to read beside the till. It closes with the session.

use super::Native;
use crate::till::reports;
use nsh_base::theme;
use nsh_core::element::desktop::{current_window, window};
use nsh_core::prelude::*;

/// `touched`: whoever reads here is using the till, and is not locked out for being idle.
pub(super) fn reports_window(native: Native, touched: impl Fn() + Copy + 'static) -> impl IntoElement {
    window()
        .id("reports")
        .title(|| format!("{} · Sale OS", t!("common.reports")))
        .default_size(size(px(1100.0), px(720.0)))
        .restore_bounds(true)
        .open(native.reports)
        .on_open_change(move |e| native.reports.set(e.open))
        .content(move || {
            let window = current_window();
            native.beside.with(|b| *b = Some(window));
            view()
                .flex_1()
                .bg(move || theme().background)
                .on_key_down(move |_: &KeyEvent| touched())
                .on_mouse_up(move |_: &MouseEvent| touched())
                .on_wheel(move |_: &WheelEvent| touched())
                .child(reports::apart())
        })
}
