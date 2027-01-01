//! Containers: cards, banners, badges, empty states, dialogs and the page frame.

use super::button::{Kind, button, tool_button};
use super::icons::{self, icon};
use super::picture::{Slot, mark};
use super::table::Mark;
use super::tokens::{self, Lift, Lifts, Tone};
use super::typography::{caption, figure, heading, muted, sized, strong, title};
use nsh_base::{dialog, theme};
use nsh_core::{LiveRegion, prelude::*};
use pos_domain::catalog::Tint;

/// Groups what belongs together, white on the grey page. Never one inside another: there it is an
/// [`inset`].
pub fn card() -> View {
    view().rounded(px(20.0)).bg(move || theme().card)
}

/// A part of a card or a dialog, set apart by a soft grey.
pub fn inset() -> View {
    view().rounded(px(14.0)).bg(move || theme().muted)
}

/// Parts figures from their sum, as on a receipt.
pub fn dashes() -> View {
    view()
        .h(px(0.0))
        .border_t_1()
        .border_dashed()
        .border_color(move || theme().input)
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
        .rounded_full()
        .px(px(10.0))
        .py(px(3.0))
        .bg(move || tone.soft())
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .text_color(move || tone.ink()),
        )
}

/// A word about how something is: its sign, the word and the colour, never the colour alone.
pub fn state(tone: Tone, says: impl IntoReactive<SharedString>) -> View {
    row()
        .gap(px(5.0))
        .px(px(9.0))
        .py(px(3.0))
        .rounded_full()
        .bg(move || tone.soft())
        .children(
            tone.sign()
                .map(|sign| image(sign).size(px(14.0)).tint_color(move || tone.ink())),
        )
        .child(sized(super::typography::toned(tone, says), 12.0))
}

/// A message that stays: what happened, and what to do.
pub fn banner(tone: Tone, message: impl IntoReactive<SharedString>) -> View {
    let mark = tone.sign().unwrap_or(icons::INFO);
    row()
        .gap_3()
        .px_4()
        .py_3()
        .rounded(px(14.0))
        .bg(move || tone.soft())
        .accessibility_live_region(move || {
            if tone == Tone::Danger {
                LiveRegion::Assertive
            } else {
                LiveRegion::Polite
            }
        })
        .child(icon(mark, move || tone.ink()))
        .child(super::body(message).flex_1())
}

/// How a figure moved since before, in tenths of a percent: more is good.
pub fn trend(tenths: i64, says: String, against: String) -> View {
    let (tone, sign) = if tenths < 0 {
        (Tone::Danger, icons::TRENDING_DOWN)
    } else {
        (Tone::Good, icons::TRENDING_UP)
    };
    row()
        .flex_wrap()
        .gap_2()
        .pt_1()
        .child(
            row()
                .gap(px(5.0))
                .px(px(9.0))
                .py(px(3.0))
                .rounded_full()
                .bg(move || tone.soft())
                .child(image(sign).size(px(14.0)).tint_color(move || tone.ink()))
                .child(sized(super::typography::toned(tone, says), 12.0).font_weight(FontWeight::SEMIBOLD)),
        )
        .child(caption(against))
}

/// A figure to see from afar: what it is, how much, and what else to know about it.
pub fn headline(of: Mark, name: String, value: String, detail: String) -> View {
    let spoken = format!("{name} {value}");
    let long = value.chars().count() > 9;
    let size = move || match (tokens::phone(), long) {
        (false, _) => 28.0,
        (true, false) => 22.0,
        (true, true) => 18.0,
    };
    card()
        .flex_1()
        // Two beside each other on a phone.
        .min_w(|| px(if tokens::phone() { 140.0 } else { 200.0 }))
        .p(|| px(if tokens::phone() { 14.0 } else { 20.0 }))
        .gap_1()
        .accessible(true)
        .label(SharedString::from(spoken))
        .child(
            view()
                .style_when(|| !tokens::phone(), |s| s.flex_row().items_center())
                .gap(|| px(if tokens::phone() { 8.0 } else { 12.0 }))
                .pb_2()
                .child(of.show(Slot::Small))
                .child(muted(name).flex_shrink(1.0)),
        )
        .child(
            figure(value)
                .text_size(move || px(size()))
                .line_height(move || px((size() * 1.35).round()))
                .font_weight(FontWeight::BOLD),
        )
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
        .child(mark(src, Tint::Blue, Slot::Broad).rounded_full().mb_3())
        .child(sized(strong(what), 16.0).text_center())
        .child(muted(next).text_center().max_w(px(360.0)))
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
                    Width::Small => px(440.0),
                    Width::Medium => px(600.0),
                    Width::Large => px(920.0),
                })
                .rounded(px(24.0))
                .bg(move || theme().popover)
                .lift(Lift::Dialog)
                .child(
                    row()
                        .justify_between()
                        .gap_2()
                        .pl_6()
                        .pr_4()
                        .pt_4()
                        .child(heading(name).flex_1())
                        .child(tool_button(icons::X, || t!("common.close"), cross)),
                )
                .child(
                    scroller()
                        .flex_shrink(1.0)
                        .child(view().gap_4().px_6().pt_2().pb_6().child(content)),
                ),
        )
}

/// `content`; and where something in it fails, a few plain words in its place, with the way on.
/// The rest of the window is not touched.
pub fn guarded<E: IntoElements>(content: impl Fn() -> E + 'static) -> AnyElement {
    catch_error(content, |_, again| {
        view().flex_1().items_center().justify_center().p_6().child(
            card()
                .max_w(px(440.0))
                .items_center()
                .gap_3()
                .p_6()
                .role(AccessibilityRole::Alert)
                .child(super::mark(icons::LIFE_BUOY, Tint::Amber, super::Slot::Large))
                .child(heading(|| t!("common.this_page_stopped")).text_center())
                .child(super::muted(|| t!("common.what_was_saved_is_safe")).text_center())
                .child(super::button(
                    super::Kind::Primary,
                    || t!("common.open_it_again"),
                    move || {
                        again.reset();
                    },
                )),
        )
    })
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
                .gap_2()
                .pl_6()
                .pr_4()
                .py_3()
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
        // Long words of a language take a second line on a phone.
        .flex_wrap()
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
    frame(name, mark.show(Slot::Medium), actions, content)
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

/// A few words beside a title, such as how many there are.
pub fn label(says: impl IntoReactive<SharedString>) -> View {
    view()
        .flex_shrink(0.0)
        .rounded_full()
        .px(px(10.0))
        .py(px(3.0))
        .bg(tokens::selected)
        .child(
            text(says)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .text_color(tokens::selected_ink),
        )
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
            .gap_3()
            .min_h(px(72.0))
            .px(edge)
            .py_3()
            .child(before)
            // Actions that leave no room for the name go under it, on a phone.
            .child(title(name).flex_grow(1.0).number_of_lines(1))
            .child(view().flex_shrink(1.0).max_w(relative(1.0)).child(actions))))
        .child(view().flex_1().min_h(px(0.0)).child(content))
}

/// How far a page's content stands from its edges.
pub fn edge() -> Points {
    px(if tokens::phone() { 16.0 } else { 24.0 })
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

#[derive(Debug, Clone, PartialEq, Props)]
pub struct AnewProps {
    pub children: Prop<Children>,
}

/// What it holds is made anew when it takes the place of something else. NSH changes a view into
/// the one of the same kind that follows it; a field that takes over another's place this way does
/// not appear, so its `auto_focus` gives it nothing.
#[component]
pub fn Anew(props: AnewProps) -> impl IntoElement {
    view().child(props.children)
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
                // A card beside the list, the whole place without one.
                view()
                    .bg(move || theme().card)
                    .overflow_hidden()
                    .style_when(roomy, |s| s.w(px(460.0)).my_3().mr_3().rounded(px(24.0)))
                    .style_when(|| !roomy(), |s| s.flex_1())
                    .child(view().flex_1().min_w(px(0.0)).min_h(px(0.0)).child(pane))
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
            .min_h(px(64.0))
            .pl_6()
            .pr_4()
            .py_2()
            .children(on_back.map(|back| tool_button(icons::ARROW_LEFT, || t!("common.back"), back)))
            .child(title(name).text_xl().flex_1().number_of_lines(1))
            .child(tool_button(icons::X, || t!("common.close"), on_close))))
        .child(
            scroller()
                .flex_1()
                .min_h(px(0.0))
                .child(view().gap_5().px_6().pt_1().pb_4().child(content)),
        )
        .child(actions)
}

/// What a pane's buttons stand on.
pub fn pane_actions() -> View {
    view()
        .gap_2()
        .px_6()
        .py_4()
        .border_t_1()
        .border_color(move || theme().border)
}

/// A name and its value, facing each other; a long value stands under its name on a phone.
pub fn fact(name: impl IntoReactive<SharedString>, value: impl IntoReactive<SharedString>) -> View {
    row()
        .flex_wrap()
        .justify_between()
        .gap_x_4()
        .py(px(3.0))
        .child(muted(name).flex_shrink(1.0))
        .child(super::typography::figure(value).flex_shrink(1.0))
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
    view().gap_3().child(heading(name).text_base()).child(content)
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
        .px_5()
        .py_3()
        .min_h(px(68.0))
        .child(
            view()
                .flex_1()
                .min_w(px(220.0))
                .child(strong(name))
                .child(caption(help)),
        )
        .child(control)
}
