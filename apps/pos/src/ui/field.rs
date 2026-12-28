//! Form controls. Every one has a visible label, and says its problem in words next to it.

use super::icons::{self, quiet_icon};
use super::tokens::{self, Lift, Lifts, Tone};
use super::typography::{caption, strong, toned};
use nsh_base::{
    SelectElement, SelectEntry, SelectItem, TabsElement, checkbox, input, radio, select, switch, tab, tabs,
    theme,
};
use nsh_core::{LiveRegion, prelude::*};

/// A labelled control, with help under it that gives way to an error.
pub fn field(
    label: impl IntoReactive<SharedString>,
    note: impl Fn() -> Option<String> + 'static,
    error: impl Fn() -> Option<String> + Clone + 'static,
    control: impl IntoElement,
) -> View {
    let shown = error.clone();
    view().gap_1().child(strong(label)).child(control).child(
        when(
            move || error().is_some(),
            move || {
                let error = shown.clone();
                toned(Tone::Danger, move || error().unwrap_or_default())
                    .accessibility_live_region(|| LiveRegion::Polite)
            },
        )
        .otherwise(move || {
            // No help, no gap.
            dynamic(note_line(&note))
        }),
    )
}

fn note_line(note: &(impl Fn() -> Option<String> + 'static)) -> impl Fn() -> Option<Text> + 'static {
    let text = untracked(note);
    move || text.clone().map(caption)
}

/// No help or error.
pub fn none() -> Option<String> {
    None
}

/// Which text field has the keyboard, if any: what is typed there is never a barcode, and keys
/// such as Delete are the field's.
#[derive(Clone, Copy)]
pub struct Typing {
    field: Signal<Option<u64>>,
    next: Stored<u64>,
}

impl Typing {
    /// Made by the window, above every field.
    pub fn provide() -> Self {
        let typing = Self {
            field: signal(None),
            next: stored(0),
        };
        provide_context(typing);
        typing
    }

    pub fn any(self) -> bool {
        self.field.get().is_some()
    }

    fn follow(input: Input) -> Input {
        let Some(this) = use_context::<Self>() else {
            return input;
        };
        let id = this.next.with(|n| {
            *n += 1;
            *n
        });
        // A field that goes away while it has the keyboard reports no blur.
        let release = move || {
            if untracked(|| this.field.try_get()) == Some(Some(id)) {
                this.field.try_set(None);
            }
        };
        cleanup(release);
        input.on_focus(move || this.field.set(Some(id))).on_blur(release)
    }
}

/// The look every text field has.
pub fn text_box(name: impl Fn() -> String + 'static) -> Input {
    Typing::follow(input())
        .label(name)
        .min_h(tokens::control_height())
        .px_3()
        .py_1()
        .text_sm()
        .text_color(move || theme().foreground)
        .placeholder_color(move || color(theme().muted_foreground))
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().input)
        .rounded(move || theme().radius)
        .focus(|s| s.border_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.5))
}

/// A text field that keeps `value`.
pub fn text_input(name: impl Fn() -> String + 'static, value: Signal<String>) -> Input {
    text_box(name)
        .value(move || value.get())
        .on_change(move |next: &str| value.set(next.to_owned()))
}

/// A field for an amount or a count: digits line up at the right, and phones show digits.
pub fn number_text(name: impl Fn() -> String + 'static, value: Signal<String>) -> Input {
    text_input(name, value)
        .keyboard_type(KeyboardType::Decimal)
        .text_right()
        .tabular_nums()
}

/// One of a few choices, from a list. `value` is the choice's stable id.
pub fn choice(
    name: impl Fn() -> String + 'static,
    items: impl Fn() -> Vec<(String, String)> + Clone + 'static,
    value: impl Fn() -> String + Clone + 'static,
    on_change: impl Fn(String) + 'static,
) -> SelectElement {
    picker(name, false, items, value, on_change)
}

/// A choice in a row of filters: it carries its own name, "Status  Active".
pub fn filter(
    name: impl Fn() -> String + Clone + 'static,
    items: impl Fn() -> Vec<(String, String)> + Clone + 'static,
    value: impl Fn() -> String + Clone + 'static,
    on_change: impl Fn(String) + 'static,
) -> SelectElement {
    picker(name, true, items, value, on_change)
}

/// The search field above a list.
pub fn search(name: impl Fn() -> String + Clone + 'static, value: Signal<String>) -> impl IntoElement {
    let shown = name.clone();
    view()
        .flex_1()
        .min_w(px(200.0))
        .justify_center()
        .child(text_input(name, value).placeholder(shown).pl(px(34.0)))
        .child(
            view()
                .absolute()
                .left(px(11.0))
                .pointer_events(nsh_core::PointerEvents::None)
                .child(quiet_icon(icons::SEARCH)),
        )
}

fn picker(
    name: impl Fn() -> String + 'static,
    says_name: bool,
    items: impl Fn() -> Vec<(String, String)> + Clone + 'static,
    value: impl Fn() -> String + Clone + 'static,
    on_change: impl Fn(String) + 'static,
) -> SelectElement {
    let name = std::rc::Rc::new(name);
    let spoken = name.clone();
    let (all, chosen) = (items.clone(), value.clone());
    let shown = move || {
        let v = chosen();
        all()
            .into_iter()
            .find(|(id, _)| *id == v)
            .map(|(_, title)| title)
            .unwrap_or_default()
    };
    select()
        .items(move || {
            items()
                .into_iter()
                .map(|(id, title)| SelectItem::new(id, title))
                .collect::<Vec<_>>()
        })
        .value(move || Some(SharedString::from(value())))
        .on_change(move |next: &Option<SharedString>| {
            if let Some(next) = next {
                on_change(next.to_string());
            }
        })
        .accessibility_label(move || Some(SharedString::from(spoken())))
        .offset(px(4.0))
        .popup_style(|s| {
            super::menu::floating(
                s.p_1()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().popover)
                    .text_color(move || theme().popover_foreground),
            )
        })
        .popup_starting_style(tokens::unborn)
        .popup_ending_style(|s| s.opacity(0.0))
        .item_class("rounded-md focus:bg-accent selected:font-medium disabled:opacity-50")
        .trigger(
            view()
                .min_h(tokens::control_height())
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .rounded(move || theme().radius)
                .border_1()
                .border_color(move || theme().input)
                .bg(move || theme().card)
                .hover(|s| s.bg(move || theme().accent))
                .children(says_name.then(|| super::muted(move || name())))
                .child(
                    super::body(shown)
                        .number_of_lines(1)
                        .flex_shrink(1.0)
                        .style_when(!says_name, |s| s.flex_1()),
                )
                .child(quiet_icon(icons::CHEVRON_DOWN)),
        )
        .render_item(|item: &SelectEntry| {
            view()
                .min_h(tokens::control_height())
                .justify_center()
                .px_2()
                .child(super::body(item.title.clone()))
        })
}

/// One of two to four choices, all in sight.
pub fn segmented<T: Copy + PartialEq + 'static>(
    value: impl Fn() -> T + Clone + 'static,
    items: Vec<(T, Box<dyn Fn() -> String>)>,
    on_change: impl Fn(T) + Clone + 'static,
) -> TabsElement {
    let mut row = tabs()
        .flex_row()
        .self_start()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
        .indicator_style(|s| {
            s.top(px(2.0))
                .bottom(px(2.0))
                .rounded(px(6.0))
                .bg(move || theme().card)
                .lift(Lift::Resting)
        });
    for (id, label) in items {
        let (value, on_change) = (value.clone(), on_change.clone());
        let selected = {
            let value = value.clone();
            move || value() == id
        };
        row = row.child(
            tab()
                .selected(selected)
                .on_press(move |_: &()| on_change(id))
                .min_h(tokens::snug_height())
                .justify_center()
                .px_3()
                .rounded(px(6.0))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(text(label).text_sm().text_color(move || {
                    if value() == id {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                })),
        );
    }
    row
}

/// Something to tick, with its words.
pub fn tick(
    label: impl Fn() -> String + Clone + 'static,
    on: impl Fn() -> bool + 'static,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    let name = label.clone();
    checkbox()
        .checked(on)
        .accessibility_label(move || Some(SharedString::from(name())))
        .on_change(move |next: &bool| on_change(*next))
        .flex_row()
        .items_center()
        .gap_2()
        .min_h(tokens::control_height())
        .rounded(px(6.0))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .indicator_style(|s| {
            s.size(px(16.0))
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .border_1()
                .border_color(move || theme().muted_foreground)
                .checked(|s| {
                    s.bg(move || theme().primary)
                        .border_color(move || theme().primary)
                })
        })
        .indicator(
            image(icons::CHECK)
                .size(px(12.0))
                .tint_color(move || theme().primary_foreground),
        )
        .child(super::body(label).flex_shrink(1.0))
}

/// One of a few answers that need more than a word each: its name over what it means. They
/// stand in a `radio_group`.
pub fn option_card(
    name: impl Fn() -> String + 'static,
    says: impl IntoReactive<SharedString>,
    chosen: Memo<bool>,
    on_choose: impl Fn() + 'static,
) -> impl IntoElement {
    radio()
        .checked(chosen)
        .on_change(move |_: &bool| on_choose())
        .flex_1()
        .min_w(px(140.0))
        .px_3()
        .py_2()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || {
            if chosen.get() {
                theme().primary
            } else {
                theme().input
            }
        })
        .bg(move || {
            if chosen.get() {
                tokens::selected()
            } else {
                theme().card
            }
        })
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(caption(name))
        .child(super::body(says))
}

/// A setting that is on or off, with its explanation. Pressing the words works too.
pub fn toggle_row(
    label: impl Fn() -> String + Clone + 'static,
    help: impl Fn() -> String + 'static,
    on: impl Fn() -> bool + 'static,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    let name = label.clone();
    switch()
        .checked(on)
        .accessibility_label(move || Some(SharedString::from(name())))
        .on_change(move |next: &bool| on_change(*next))
        .flex_row_reverse()
        .items_center()
        .justify_between()
        .gap_4()
        .min_h(tokens::row_height())
        .rounded(px(6.0))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .track_style(|s| {
            s.w(px(36.0))
                .flex_shrink(0.0)
                .p(px(2.0))
                .rounded_full()
                .bg(move || theme().input)
                .transition_colors()
                .checked(|s| s.bg(move || theme().primary))
        })
        .thumb_style(|s| {
            s.size(px(16.0))
                .rounded_full()
                .bg(move || theme().background)
                .lift(Lift::Resting)
                .transition_transform()
                .checked(|s| s.translate_x(px(16.0)))
        })
        .child(view().flex_1().child(strong(label)).child(caption(help)))
}
