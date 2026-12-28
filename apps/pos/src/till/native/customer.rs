//! The customer's screen: what is being bought, what it comes to and the change, on a second
//! display. It shows only what the receipt will.

use super::Native;
use crate::till::checkout::cart::{Cart, Paid};
use crate::till::money;
use crate::till::state::Till;
use crate::ui::{self, Tone, icons};
use nsh_base::theme;
use nsh_core::desktop::{WindowAttributes, WindowMode};
use nsh_core::element::desktop::{current_window, displays, window as declare};
use nsh_core::prelude::*;
use pos_domain::CartLineId;
use pos_domain::catalog::{Look, Tint};

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Face {
    Welcome,
    Cart { lines: Vec<Line>, total: String },
    Paid { total: String, change: Option<String> },
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Line {
    id: CartLineId,
    look: Look,
    name: String,
    detail: String,
    total: String,
}

/// What the till does, as its customer sees it.
pub(super) fn face(till: Till, cart: Option<Cart>) -> Face {
    let Some(cart) = cart else {
        return Face::Welcome;
    };
    if let Some(paid) = cart.paid() {
        return paid_face(till, &paid);
    }
    cart.read(|c| {
        if c.lines.is_empty() {
            return Face::Welcome;
        }
        Face::Cart {
            lines: c
                .lines
                .iter()
                .map(|l| Line {
                    id: l.line_id,
                    look: l.look,
                    name: l.name.clone(),
                    detail: format!("{} × {}", money::quantity(l.quantity), till.money(l.unit_price)),
                    total: till.money(l.total),
                })
                .collect(),
            total: till.money(c.total),
        }
    })
    .unwrap_or(Face::Welcome)
}

fn paid_face(till: Till, paid: &Paid) -> Face {
    Face::Paid {
        total: till.money(paid.total),
        change: (!paid.change.is_zero()).then(|| till.money(paid.change)),
    }
}

/// The window, full screen on the second display, or an ordinary one to move there by hand.
pub(super) fn window(native: Native) -> View {
    view().child(dynamic(move || {
        native.customer.get().then(|| {
            let second = untracked(displays).into_iter().find(|d| !d.primary);
            let beside = second.is_some();
            // Keys and scans stay with the till, also as this opens.
            let mut attributes = WindowAttributes::default();
            attributes.focusable = Some(false);
            attributes.activate = Some(false);
            let window = declare()
                .id("customer")
                .title(move || format!("{} · Sale OS", t!("native.customer_screen")))
                .default_size(size(px(960.0), px(600.0)))
                .attributes(attributes)
                .on_open_change(move |e| {
                    if !e.open {
                        native.show_customer_screen(false);
                    }
                })
                .content(move || content(native, beside));
            match second {
                Some(display) => window.display(display.id).default_mode(WindowMode::FullScreen),
                None => window.restore_bounds(true),
            }
            .into_element()
        })
    }))
}

fn content(native: Native, beside: bool) -> impl IntoElement {
    keep_keys_at_the_till(native, beside);
    let face = native.face;
    let shows = computed(move || {
        face.with(|f| match f {
            Face::Welcome => 0,
            Face::Cart { .. } => 1,
            Face::Paid { .. } => 2,
        })
    });
    view()
        .flex_1()
        .bg(move || theme().background)
        .p(px(40.0))
        .child(dynamic(move || {
            Some(match shows.get() {
                1 => cart(face),
                2 => paid(untracked(|| face.get())),
                _ => welcome(native),
            })
        }))
}

/// Some systems give a new window the keyboard whatever it asks for. On a display of its own it
/// never keeps it; over the till it may be taken hold of, to move it there.
fn keep_keys_at_the_till(native: Native, beside: bool) {
    let window = current_window();
    let handed = stored(false);
    // Not `on_focus_change`: it is silent when the window opens focused.
    let focused = computed(move || window.state().is_some_and(|s| s.focused));
    effect(move || {
        if focused.get() && (beside || !handed.with(|h| std::mem::replace(h, true))) {
            native.take_the_keys();
        }
    });
}

fn welcome(native: Native) -> AnyElement {
    centred()
        .child(ui::mark(icons::STORE, Tint::Blue, ui::Slot::Huge))
        .child(ui::big(move || native.till.workspace().business_name))
        .child(ui::muted(|| t!("native.welcome")))
        .into_element()
}

fn cart(face: Memo<Face>) -> AnyElement {
    let lines = computed(move || {
        face.with(|f| match f {
            Face::Cart { lines, .. } => lines.clone(),
            _ => Vec::new(),
        })
    });
    let total = move || {
        face.with(|f| match f {
            Face::Cart { total, .. } => total.clone(),
            _ => String::new(),
        })
    };
    let list = element_ref();
    // The newest line is what the customer looks for.
    let count = computed(move || lines.with(Vec::len));
    effect(move || {
        count.get();
        list.scroll_to_end(true);
    });
    view()
        .flex_1()
        .gap_6()
        .child(ui::scroller().element_ref(&list).flex_1().child(each(
            lines,
            |l| l.id,
            |line: ReadSignal<Line>, _| row(line),
        )))
        .child(
            ui::card()
                .flex_row()
                .items_center()
                .px_6()
                .py_4()
                .justify_between()
                .child(ui::title(|| t!("common.total")))
                .child(ui::big(total)),
        )
        .into_element()
}

fn row(line: ReadSignal<Line>) -> impl IntoElement {
    ui::row()
        .bind_motion(&motion().entering(ui::arrives()))
        .py_3()
        .gap_4()
        .border_b_1()
        .border_color(move || theme().border)
        .child(ui::picture(move || line.with(|l| l.look), ui::Slot::Large))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(ui::heading(move || line.with(|l| l.name.clone())))
                .child(ui::muted(move || line.with(|l| l.detail.clone()))),
        )
        .child(ui::heading(move || line.with(|l| l.total.clone())).tabular_nums())
}

fn paid(face: Face) -> AnyElement {
    let Face::Paid { total, change } = face else {
        return centred().into_element();
    };
    let thanks = centred()
        .child(ui::icon(icons::CIRCLE_CHECK, move || Tone::Good.ink()).size(px(48.0)))
        .child(ui::title(|| t!("native.thank_you")));
    match change {
        Some(change) => thanks
            .child(
                view()
                    .bind_motion(&motion().entering(ui::arrives()))
                    .items_center()
                    .px_8()
                    .py_4()
                    .rounded(px(12.0))
                    .bg(|| Tone::Good.soft())
                    .child(ui::toned(Tone::Good, || t!("native.change")))
                    .child(ui::big(move || change.clone())),
            )
            .child(ui::muted(move || t!("native.paid_total", total = total))),
        None => thanks.child(ui::big(move || total.clone())),
    }
    .into_element()
}

fn centred() -> View {
    view().flex_1().items_center().justify_center().gap_4()
}
