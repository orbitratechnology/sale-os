//! Containers: cards, banners, badges, empty states, dialogs and the page frame.

use super::button::{Kind, button, tool_button};
use super::icons::{self, icon};
use super::picture::{Slot, mark};
use super::table::Mark;
use super::tokens::{self, Lift, Lifts, Tone};
use super::typography::{caption, figure, heading, muted, strong, title};
use nsh_base::{dialog, theme};
use nsh_core::{LiveRegion, prelude::*};
use pos_domain::catalog::Tint;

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

pub fn upright_rule() -> View {
    view().w(px(1.0)).bg(move || theme().border)
}

/// Things beside each other, in the middle of the row.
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

/// A word about how something is: its sign, the word and the colour, never the colour alone.
pub fn state(tone: Tone, says: impl IntoReactive<SharedString>) -> View {
    row()
        .gap_1()
        .children(
            tone.sign()
                .map(|sign| image(sign).size(px(14.0)).tint_color(move || tone.ink())),
        )
        .child(super::typography::toned(tone, says).text_xs())
}

/// A message that stays: what happened, and what to do.
pub fn banner(tone: Tone, message: impl IntoReactive<SharedString>) -> View {
    let mark = tone.sign().unwrap_or(icons::INFO);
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

/// A figure to see from afar: what it is, how much, and what else to know about it.
pub fn headline(of: Mark, name: String, value: String, detail: String) -> View {
    let spoken = format!("{name} {value}");
    card()
        .flex_1()
        .min_w(px(180.0))
        .p_4()
        .gap_1()
        .accessible(true)
        .label(SharedString::from(spoken))
        .child(
            row()
                .gap_2()
                .child(of.show(Slot::Small))
                .child(muted(name).flex_1()),
        )
        .child(figure(value).text_2xl().font_weight(FontWeight::SEMIBOLD))
        .children((!detail.is_empty()).then(|| caption(detail)))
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
        .child(mark(src, Tint::Slate, Slot::Large).mb_3())
        .child(strong(what).text_center())
        .child(muted(next).text_center())
}

/// How far a long task is, in percent.
pub fn progress(
    name: impl Fn() -> String + 'static,
    percent: impl Fn() -> u32 + 'static,
) -> impl IntoElement {
    nsh_base::progress()
        .value(move || f32::from(u8::try_from(percent().min(100)).unwrap_or(100)))
        .accessibility_label(move || Some(SharedString::from(name())))
        .track_class("h-2 w-full rounded-full bg-muted overflow-hidden")
        .indicator_class("h-2 rounded-full bg-primary")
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

/// Over everything in the window, while nothing else can be done.
pub fn cover() -> View {
    view()
        .absolute()
        .inset_0()
        .items_center()
        .justify_center()
        .bg(move || theme().background)
}

/// How wide a dialog is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Width {
    #[default]
    Small,
    Medium,
    Large,
}

/// How many dialogs are open. The window's own keys wait while there is one.
#[derive(Clone, Copy)]
pub struct Overlays(Signal<u32>);

impl Overlays {
    /// Made by the window, above everything that opens dialogs.
    pub fn provide() -> Self {
        let overlays = Self(signal(0));
        provide_context(overlays);
        overlays
    }

    pub fn any(self) -> bool {
        self.0.get() > 0
    }

    /// Counts one more until the current owner ends.
    pub(super) fn hold() {
        if let Some(Self(count)) = use_context::<Self>() {
            count.update(|n| *n += 1);
            cleanup(move || {
                if let Some(n) = count.try_get() {
                    count.try_set(n.saturating_sub(1));
                }
            });
        }
    }
}

/// A dialog over the screen. Escape, the back button and a press outside ask `on_close`; the
/// focus goes in when it opens and back when it closes.
pub fn modal(
    name: impl Fn() -> String + Clone + 'static,
    width: Width,
    on_close: impl Fn() + Clone + 'static,
    content: impl IntoElement,
) -> impl IntoElement {
    Overlays::hold();
    let label = name.clone();
    let (cancel, outside, cross) = (on_close.clone(), on_close.clone(), on_close);
    dialog()
        .label(move || SharedString::from(label()))
        .animation(ModalAnimation::Fade)
        .on_cancel(cancel)
        .flex_1()
        .pt_safe_area_plus(px(16.0))
        .pb_safe_area_plus(px(16.0))
        .child(view().absolute().inset_0().bg(tokens::scrim).on_press(outside))
        .child(
            view()
                .mx(auto())
                .my(auto())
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
                .lift(Lift::Dialog)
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
                    scroller()
                        .flex_shrink(1.0)
                        .child(view().gap_4().px_5().pt_2().pb_5().child(content)),
                ),
        )
}

/// A dialog that takes the whole window: its name and `tools` at the top, then `content`. Escape and
/// the back button ask `on_close`.
pub fn whole_window(
    name: impl Fn() -> String + Clone + 'static,
    on_close: impl Fn() + Clone + 'static,
    tools: impl IntoElement,
    content: impl IntoElement,
) -> impl IntoElement {
    Overlays::hold();
    let label = name.clone();
    dialog()
        .label(move || SharedString::from(label()))
        .animation(ModalAnimation::Fade)
        .on_cancel(on_close.clone())
        .flex_1()
        .bg(move || theme().background)
        .pt_safe_area_plus(px(0.0))
        .child(
            row()
                .gap_1()
                .pl_4()
                .pr_2()
                .py_2()
                .child(heading(name).flex_1())
                .child(tools)
                .child(tool_button(icons::X, || t!("common.close"), on_close)),
        )
        .child(content)
}

/// A dialog's buttons: the default action last, at the end of the row.
pub fn dialog_actions(cancel: impl Fn() + 'static, action: impl IntoElement) -> View {
    row()
        .justify_end()
        .gap_2()
        .child(button(Kind::Secondary, || t!("common.cancel"), cancel))
        .child(action)
}

/// A screen: its mark, the same as in the sidebar, its title and actions, then what it shows.
pub fn page(
    mark: Mark,
    name: impl IntoReactive<SharedString>,
    actions: impl IntoElement,
    content: impl IntoElement,
) -> View {
    frame(name, mark.show(Slot::Small), actions, content)
}

/// A screen under another one: with the way back before its title.
pub fn page_under(
    name: impl IntoReactive<SharedString>,
    back: impl Fn() -> String + Clone + 'static,
    on_back: impl Fn() + 'static,
    actions: impl IntoElement,
    content: impl IntoElement,
) -> View {
    let back = tool_button(icons::ARROW_LEFT, back, on_back);
    frame(name, back, actions, content)
}

/// A part that scrolls. On a phone, dragging it puts the keyboard away, and a tap on a button in
/// it counts while the keyboard is up.
pub fn scroller() -> Scroll {
    scroll()
        .keyboard_dismiss_mode(nsh_core::KeyboardDismissMode::OnDrag)
        .keyboard_taps(nsh_core::KeyboardTaps::Handled)
}

/// What runs along the top of the window: it moves the window, and stays clear of the system's
/// window buttons, which stand over it on Windows and macOS.
pub fn bar(content: View) -> nsh_base::TitleBarElement {
    nsh_base::title_bar().child(content.flex_1().min_w(px(0.0)))
}

fn frame(
    name: impl IntoReactive<SharedString>,
    before: impl IntoElement,
    actions: impl IntoElement,
    content: impl IntoElement,
) -> View {
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(bar(row()
            .flex_wrap()
            .content_center()
            .gap_2()
            .min_h(px(52.0))
            .px_5()
            .py_2()
            .child(before)
            // Actions that leave no room for the name go under it, on a phone.
            .child(title(name).flex_grow(1.0).number_of_lines(1))
            .child(view().flex_shrink(1.0).max_w(relative(1.0)).child(actions))))
        .child(rule())
        .child(view().flex_1().min_h(px(0.0)).child(content))
}

/// Gives a view the keyboard once it is on screen. In a part that is shown later, an effect runs
/// before the view exists and its `focus()` reaches nothing, so this waits for the next frame.
/// Text fields do not need it: they have `auto_focus`.
pub fn focus_as_it_appears(what: ElementRef) {
    spawn(async move {
        next_frame().await;
        what.focus();
    });
}

/// Wide enough to show a record beside the list it is from.
pub fn roomy() -> bool {
    window().width.0 >= 1120.0
}

/// A list, and what was opened from it: beside it where there is room, else in its place. The
/// list stays as it was left.
pub fn split(
    list: impl IntoElement,
    open: impl Fn() -> bool + 'static,
    pane: impl Fn() -> Option<AnyElement> + 'static,
) -> View {
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_row()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .style_when(move || open() && !roomy(), |s| s.hidden())
                .child(list),
        )
        .child(dynamic(move || {
            pane().map(|pane| {
                view()
                    .flex_row()
                    .style_when(roomy, |s| s.w(px(440.0)))
                    .style_when(|| !roomy(), |s| s.flex_1())
                    .child(when(roomy, upright_rule))
                    .child(view().flex_1().min_w(px(0.0)).child(pane))
                    .into_element()
            })
        }))
}

/// A record opened from a list: its name, the way back, what it says, and what can be done.
pub fn pane(
    name: impl IntoReactive<SharedString>,
    on_back: Option<Box<dyn Fn()>>,
    on_close: impl Fn() + 'static,
    content: impl IntoElement,
    actions: impl IntoElement,
) -> View {
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(bar(row()
            .gap_2()
            .min_h(px(52.0))
            .pl_5()
            .pr_3()
            .py_2()
            .children(on_back.map(|back| tool_button(icons::ARROW_LEFT, || t!("common.back"), back)))
            .child(title(name).flex_1().number_of_lines(1))
            .child(tool_button(icons::X, || t!("common.close"), on_close))))
        .child(rule())
        .child(
            scroller()
                .flex_1()
                .min_h(px(0.0))
                .child(view().gap_5().px_5().py_4().child(content)),
        )
        .child(actions)
}

/// What a pane's buttons stand on.
pub fn pane_actions() -> View {
    view()
        .gap_2()
        .px_5()
        .py_3()
        .border_t_1()
        .border_color(move || theme().border)
}

/// A name and its value, facing each other.
pub fn fact(name: impl IntoReactive<SharedString>, value: impl IntoReactive<SharedString>) -> View {
    row()
        .justify_between()
        .gap_4()
        .py(px(3.0))
        .child(muted(name).flex_shrink(1.0))
        .child(super::typography::figure(value))
}

/// The one [`fact`] that counts.
pub fn sum(name: impl IntoReactive<SharedString>, value: impl IntoReactive<SharedString>) -> View {
    row()
        .justify_between()
        .gap_4()
        .py(px(3.0))
        .child(strong(name).flex_shrink(1.0))
        .child(super::typography::figure(value).font_weight(FontWeight::SEMIBOLD))
}

/// A part of a page, under its name.
pub fn part(name: impl IntoReactive<SharedString>, content: impl IntoElement) -> View {
    view().gap_2().child(strong(name)).child(content)
}

/// Things under each other in one frame, with a line between them.
pub fn stack(rows: impl IntoIterator<Item = AnyElement>) -> View {
    let mut frame = card();
    for (n, row) in rows.into_iter().enumerate() {
        if n > 0 {
            frame = frame.child(rule());
        }
        frame = frame.child(row);
    }
    frame
}

/// What is said on the left and what is chosen on the right; under each other on a phone.
pub fn setting(
    name: impl IntoReactive<SharedString>,
    help: impl IntoReactive<SharedString>,
    control: impl IntoElement,
) -> View {
    row()
        .flex_wrap()
        .content_center()
        .justify_between()
        .gap_x_4()
        .gap_y_2()
        .px_4()
        .py_3()
        .child(
            view()
                .flex_1()
                .min_w(px(220.0))
                .child(strong(name))
                .child(caption(help)),
        )
        .child(control)
}
