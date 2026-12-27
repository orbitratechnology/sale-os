//! Containers: cards, banners, badges, empty states, dialogs and the page frame.

use super::button::{Kind, button, tool_button};
use super::icons::{self, icon, quiet_icon};
use super::tokens::{self, Tone};
use super::typography::{heading, muted, strong, title};
use nsh_base::{dialog, theme};
use nsh_core::{LiveRegion, prelude::*};

/// Groups what belongs together. Never one inside another.
pub fn card() -> View {
    view()
        .rounded(px(10.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
}

/// A hairline.
pub fn rule() -> View {
    view().h(px(1.0)).bg(move || theme().border)
}

pub fn row() -> View {
    view().flex_row().items_center()
}

/// Takes the space that is left in a row.
pub fn spacer() -> View {
    view().flex_1()
}

/// A short status word.
pub fn badge(tone: Tone, label: impl IntoReactive<SharedString>) -> View {
    view()
        .self_center()
        .rounded(px(6.0))
        .px(px(6.0))
        .py(px(1.0))
        .bg(move || tone.soft())
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(move || tone.ink()),
        )
}

/// A message that stays: what happened, and what to do.
pub fn banner(tone: Tone, message: impl IntoReactive<SharedString>) -> View {
    let mark = match tone {
        Tone::Neutral => icons::INFO,
        Tone::Good => icons::CIRCLE_CHECK,
        Tone::Warning => icons::TRIANGLE_ALERT,
        Tone::Danger => icons::CIRCLE_ALERT,
    };
    row()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(move || theme().radius)
        .bg(move || tone.soft())
        .accessibility_live_region(move || {
            if tone == Tone::Danger {
                LiveRegion::Assertive
            } else {
                LiveRegion::Polite
            }
        })
        .child(icon(mark, move || tone.ink()))
        .child(
            text(message)
                .flex_1()
                .text_sm()
                .text_color(move || theme().foreground),
        )
}

/// What a list shows when it has nothing: why, and what to do next.
pub fn empty(
    src: ImageAsset,
    what: impl IntoReactive<SharedString>,
    next: impl IntoReactive<SharedString>,
) -> View {
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_1()
        .p_8()
        .child(view().pb_2().child(quiet_icon(src)))
        .child(strong(what).text_center())
        .child(muted(next).text_center())
}

/// While something loads for the first time.
pub fn loading() -> View {
    view().flex_1().items_center().justify_center().p_8().child(
        image(icons::LOADER_CIRCLE)
            .size(px(20.0))
            .tint_color(move || theme().muted_foreground)
            .animate_spin(),
    )
}

/// How wide a dialog is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Width {
    #[default]
    Small,
    Medium,
    Large,
}

/// A dialog over the screen. Escape, the back button and a press outside ask `on_close`; the
/// focus goes in when it opens and back when it closes.
pub fn modal(
    name: impl Fn() -> String + Clone + 'static,
    width: Width,
    on_close: impl Fn() + Clone + 'static,
    content: impl IntoElement,
) -> impl IntoElement {
    let label = name.clone();
    let (cancel, outside, cross) = (on_close.clone(), on_close.clone(), on_close);
    dialog()
        .label(move || SharedString::from(label()))
        .animation(ModalAnimation::Fade)
        .on_cancel(cancel)
        .flex_1()
        .child(view().absolute().inset_0().bg(tokens::scrim).on_press(outside))
        .child(
            view()
                .m(auto())
                .mt_safe_area_plus(px(16.0))
                .mb_safe_area_plus(px(16.0))
                .max_h(relative(1.0))
                .flex_shrink(1.0)
                .w(relative(0.94))
                .max_w(match width {
                    Width::Small => px(400.0),
                    Width::Medium => px(560.0),
                    Width::Large => px(840.0),
                })
                .rounded(px(12.0))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_lg()
                .child(
                    row()
                        .justify_between()
                        .pl_5()
                        .pr_3()
                        .pt_3()
                        .child(heading(name).flex_1())
                        .child(tool_button(icons::X, || t!("common.close"), cross)),
                )
                .child(
                    scroll()
                        .flex_shrink(1.0)
                        .child(view().gap_4().px_5().pt_2().pb_5().child(content)),
                ),
        )
}

/// A dialog's buttons: the default action last, at the end of the row.
pub fn dialog_actions(cancel: impl Fn() + 'static, action: impl IntoElement) -> View {
    row()
        .justify_end()
        .gap_2()
        .child(button(Kind::Secondary, || t!("common.cancel"), cancel))
        .child(action)
}

/// A screen: its title and actions, then what it shows.
pub fn page(
    name: impl IntoReactive<SharedString>,
    actions: impl IntoElement,
    content: impl IntoElement,
) -> View {
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(
            row()
                .flex_wrap()
                .gap_2()
                .min_h(px(52.0))
                .px_5()
                .py_2()
                .child(title(name).flex_1())
                .child(actions),
        )
        .child(rule())
        .child(view().flex_1().min_h(px(0.0)).child(content))
}
