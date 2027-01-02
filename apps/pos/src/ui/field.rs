//! Form controls. Every one has a visible label, and says its problem in words next to it.

use super::holds::Holds;
use super::icons::{self, quiet_icon};
use super::tokens::{self, Lift, Lifts, Tone};
use super::touch::touch;
use super::typography::{caption, strong, toned};
use crate::scan::detector::{Config, Scan};
use crate::scan::field::{Burst, Caught};
use nsh_base::{
    SelectElement, SelectEntry, SelectItem, TabsElement, checkbox, input, radio, select, switch, tab, tabs,
    theme,
};
use nsh_core::element::measure_text;
use nsh_core::{LiveRegion, prelude::*};
use std::rc::Rc;
use std::time::Duration;

/// A labelled control, with help under it that gives way to an error.
pub fn field(
    label: impl IntoReactive<SharedString>,
    note: impl Fn() -> Option<String> + 'static,
    error: impl Fn() -> Option<String> + Clone + 'static,
    control: impl IntoElement,
) -> View {
    let shown = error.clone();
    let note = Rc::new(note);
    view().gap(px(6.0)).child(strong(label)).child(control).child(
        when(
            move || error().is_some(),
            move || {
                let error = shown.clone();
                toned(Tone::Danger, move || error().unwrap_or_default())
                    .accessibility_live_region(|| LiveRegion::Polite)
            },
        )
        .otherwise(move || {
            // No help, no gap. It follows what is typed, such as the change for the cash given.
            let note = note.clone();
            dynamic(move || note().map(caption))
        }),
    )
}

/// No help or error.
pub fn none() -> Option<String> {
    None
}

/// Which text field has the keyboard, if any: what is typed there is no command, and keys such as
/// Delete are the field's.
///
/// A scanner types into a field like a person. In one that cannot hold a code, the till takes the
/// code out again and gives it to where scans go ([`Typing::catch_scans`]).
#[derive(Clone, Copy)]
pub struct Typing {
    field: Signal<Option<u64>>,
    /// The pad that has the keyboard, if it is one: its keys are heard for a scanner's.
    pad: Signal<Option<u64>>,
    next: Stored<u64>,
    scans: Stored<Option<Rc<Scans>>>,
    /// The keys and the text of the field that has the keyboard, or had it last.
    burst: Stored<Burst>,
    held: Stored<Option<Held>>,
}

struct Scans {
    config: Box<dyn Fn() -> Config>,
    /// Whether a field for words is one that cannot hold a code now; one for amounts never can.
    words_too: Box<dyn Fn() -> bool>,
    take: Box<dyn Fn(Scan)>,
}

/// What a field holds, to read and to put back.
#[derive(Clone)]
struct Held {
    get: Rc<dyn Fn() -> String>,
    set: Rc<dyn Fn(String)>,
    amount: bool,
}

impl Typing {
    /// Made by the window, above every field.
    pub fn provide() -> Self {
        let typing = Self {
            field: signal(None),
            pad: signal(None),
            next: stored(0),
            scans: stored(None),
            burst: stored(Burst::default()),
            held: stored(None),
        };
        provide_context(typing);
        typing
    }

    pub fn any(self) -> bool {
        self.field.get().is_some()
    }

    /// Somebody types in a text field, which tells scans from typing by itself.
    pub fn in_text(self) -> bool {
        self.any() && !self.on_a_pad()
    }

    /// A PIN pad has the keyboard: only speed tells a scanner from the person there.
    pub fn on_a_pad(self) -> bool {
        self.pad.get().is_some()
    }

    /// Codes scanned into a field go to `take`: always from one for an amount, and from one for
    /// words while `words_too` says so.
    pub fn catch_scans(
        self,
        config: impl Fn() -> Config + 'static,
        words_too: impl Fn() -> bool + 'static,
        take: impl Fn(Scan) + 'static,
    ) {
        self.scans.with(|s| {
            *s = Some(Rc::new(Scans {
                config: Box::new(config),
                words_too: Box::new(words_too),
                take: Box::new(take),
            }));
        });
    }

    /// The keyboard is somebody's until the current owner ends: a PIN pad takes digits as a field
    /// does.
    pub fn hold() {
        if let Some(this) = use_context::<Self>() {
            let id = this.next.with(|n| {
                *n += 1;
                *n
            });
            batch(|| {
                this.field.set(Some(id));
                this.pad.set(Some(id));
            });
            cleanup(move || {
                for held in [this.field, this.pad] {
                    if untracked(|| held.try_get()) == Some(Some(id)) {
                        held.try_set(None);
                    }
                }
            });
        }
    }

    fn follow(input: Input, held: Option<Held>) -> Input {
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
        let silence = stored(None);
        input
            .known_as(&element_ref())
            .on_focus(move || {
                this.field.set(Some(id));
                this.held.with(|h| h.clone_from(&held));
                let config = this.scans.with(|s| s.clone()).map(|s| untracked(|| (s.config)()));
                this.burst.with(|b| {
                    b.clear();
                    b.set_up(config.unwrap_or_default());
                });
            })
            .on_key_press(move |key: &str| {
                let Some(held) = this.held.with(|h| h.clone()) else {
                    return;
                };
                let waits = this.burst.with(|b| {
                    b.typed(key, || untracked(|| (held.get)()));
                    b.ends_by_silence().then(|| b.idle_ms())
                });
                spawn(async move {
                    next_frame().await;
                    this.burst.with(Burst::done);
                });
                if let Some(ms) = waits {
                    silence.with(|s| {
                        *s = Some(set_timeout(Duration::from_millis(ms.unsigned_abs()), move || {
                            this.took(this.burst.with(Burst::silence));
                        }));
                    });
                }
            })
            .on_blur(move || {
                release();
                this.took(this.burst.with(|b| b.ended(true)));
            })
    }

    /// Whether the Enter a field just had was a scanner's; the code is on its way then.
    fn enter_was_a_scan(self) -> bool {
        let caught = self.burst.with(|b| b.ended(false));
        self.took(caught)
    }

    fn took(self, caught: Option<Caught>) -> bool {
        let (Some(caught), Some(held)) = (caught, self.held.with(|h| h.clone())) else {
            return false;
        };
        let Some(scans) = self.scans.with(|s| s.clone()) else {
            return false;
        };
        if !(held.amount || untracked(|| (scans.words_too)())) {
            return false;
        }
        (held.set)(caught.before);
        (scans.take)(caught.scan);
        true
    }
}

/// A reference to a text field.
pub trait Known {
    /// Puts `name` on it, in place of `element_ref`: the field is given the keyboard back by that name
    /// when the till took it just as somebody went there.
    fn known_as(self, name: &ElementRef) -> Self;
}

impl Known for Input {
    fn known_as(self, name: &ElementRef) -> Self {
        let name = *name;
        self.element_ref(&name)
            .on_focus(move || crate::scan::field_has_it(name))
    }
}

/// What Enter does in a field, unless a scanner sent it.
pub fn entered(act: impl Fn(&str) + 'static) -> impl Fn(&str) + 'static {
    let typing = use_context::<Typing>();
    move |text: &str| {
        if !typing.is_some_and(Typing::enter_was_a_scan) {
            act(text);
        }
    }
}

/// The look every text field has. One made by itself keeps what is scanned into it, and its owner
/// takes what is typed.
pub fn text_box(name: impl Fn() -> String + 'static, holds: Holds) -> Input {
    holds.dress(dressed(name, None))
}

/// A text field that is told what it holds, so that a code scanned into it can be taken out again.
/// Only what `holds` keeps gets in, and it reads as it should once it was left.
pub fn told_box(
    name: impl Fn() -> String + 'static,
    holds: Holds,
    get: impl Fn() -> String + Clone + 'static,
    set: impl Fn(String) + Clone + 'static,
) -> Input {
    let held = Held {
        get: Rc::new(get.clone()),
        set: Rc::new(set.clone()),
        amount: holds.number(),
    };
    let (typed, came, left) = (set.clone(), get.clone(), get.clone());
    // What only passes through a field does not change what it holds.
    let before = stored(String::new());
    holds
        .dress(dressed(name, Some(held)))
        .value(get)
        .on_change(move |next: &str| typed(holds.keeps(next)))
        .on_focus(move || before.with(|b| *b = untracked(&came)))
        .on_blur(move || {
            // One that goes from the screen with the keyboard in it is left too: nothing of it is there
            // to be read any more.
            let Some(was) = before.try_with(|b| b.clone()) else {
                return;
            };
            let now = untracked(&left);
            if was != now
                && let Some(settled) = holds.settles(&now)
            {
                set(settled);
            }
        })
}

fn dressed(name: impl Fn() -> String + 'static, held: Option<Held>) -> Input {
    Typing::follow(input(), held)
        .label(name)
        .min_h(tokens::control_height)
        .px(px(14.0))
        .py_1()
        .text_size(|| px(if touch() { 16.0 } else { 14.0 }))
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
pub fn text_input(name: impl Fn() -> String + 'static, holds: Holds, value: Signal<String>) -> Input {
    told_box(name, holds, move || value.get(), move |next| value.set(next))
}

/// A field with its name, for what stands by itself in a signal: it says what is wrong with what was
/// typed once it was left, and Enter goes on.
pub struct Entry {
    name: Rc<dyn Fn() -> String>,
    holds: Holds,
    value: Signal<String>,
    note: Rc<dyn Fn() -> Option<String>>,
    error: Rc<dyn Fn() -> Option<String>>,
    example: Option<Rc<dyn Fn() -> String>>,
    first: bool,
    me: Option<ElementRef>,
    go: Option<Rc<dyn Fn()>>,
}

pub fn entry(name: impl Fn() -> String + 'static, holds: Holds, value: Signal<String>) -> Entry {
    Entry {
        name: Rc::new(name),
        holds,
        value,
        note: Rc::new(none),
        error: Rc::new(none),
        example: None,
        first: false,
        me: None,
        go: None,
    }
}

impl Entry {
    /// Help under it.
    pub fn note(mut self, note: impl Fn() -> Option<String> + 'static) -> Self {
        self.note = Rc::new(note);
        self
    }

    /// What the form has against it, before what the field finds itself.
    pub fn error(mut self, error: impl Fn() -> Option<String> + 'static) -> Self {
        self.error = Rc::new(error);
        self
    }

    /// Shown while it is empty.
    pub fn example(mut self, example: impl Fn() -> String + 'static) -> Self {
        self.example = Some(Rc::new(example));
        self
    }

    /// It has the keyboard when it appears.
    pub fn first(mut self, first: bool) -> Self {
        self.first = first;
        self
    }

    /// Who holds it can give it the keyboard.
    pub fn held(mut self, me: &ElementRef) -> Self {
        self.me = Some(*me);
        self
    }

    /// What Enter does here; otherwise it goes to the next field.
    pub fn go(mut self, go: impl Fn() + 'static) -> Self {
        self.go = Some(Rc::new(go));
        self
    }

    pub fn show(self) -> View {
        let Self {
            name,
            holds,
            value,
            note,
            error,
            example,
            first,
            me,
            go,
        } = self;
        let here = signal(false);
        let (label, spoken) = (name.clone(), name);
        let me = me.unwrap_or_else(element_ref);
        let last = go.is_some();
        let input = text_input(move || spoken(), holds, value)
            .known_as(&me)
            .auto_focus(first)
            .on_focus(move || here.set(true))
            .on_blur(move || here.set(false))
            .return_key_type(if last {
                ReturnKeyType::Done
            } else {
                ReturnKeyType::Next
            })
            .on_submit(entered(move |_| match &go {
                Some(go) => go(),
                None => onwards(me),
            }));
        let input = match example {
            Some(example) => input.placeholder(move || example()),
            None => input,
        };
        field(
            move || label(),
            move || note(),
            move || {
                error().or_else(|| {
                    // Nobody is told off in the middle of a word.
                    (!here.get()).then(|| value.with(|v| holds.wrong(v))).flatten()
                })
            },
            input,
        )
    }
}

impl IntoElement for Entry {
    fn into_element(self) -> AnyElement {
        self.show().into_element()
    }
}

/// The keyboard goes from the field `from` to what comes after it, as with Tab.
pub fn onwards(from: ElementRef) {
    from.focus_past(None, true);
}

/// A password, which its owner may look at while it is typed.
pub fn password(
    name: impl Fn() -> String + Clone + 'static,
    new: bool,
    value: Signal<String>,
    with: impl FnOnce(Input) -> Input,
) -> View {
    let shown = signal(false);
    let input = text_input(name, Holds::Password { new }, value)
        .masked(move || !shown.get())
        .pr(px(48.0));
    view()
        .justify_center()
        .child(with(input))
        .child(view().absolute().right(px(4.0)).child(dynamic(move || {
            let (icon, says): (_, fn() -> String) = if shown.get() {
                (icons::EYE_OFF, || t!("fields.hide_it"))
            } else {
                (icons::EYE, || t!("fields.show_it"))
            };
            Some(super::tool_button(icon, says, move || shown.set(!shown.get_untracked())).into_element())
        })))
}

/// One of a few choices, from a list. `value` is the choice's stable id.
pub fn choice(
    name: impl Fn() -> String + 'static,
    items: impl Fn() -> Vec<(String, String)> + Clone + 'static,
    value: impl Fn() -> String + Clone + 'static,
    on_change: impl Fn(String) + 'static,
) -> SelectElement {
    picker(name, false, plain(items), value, on_change)
}

/// The same from a long list, such as every country: it is searched by name and by the other words
/// each item has.
pub fn choice_of(
    name: impl Fn() -> String + 'static,
    items: impl Fn() -> Vec<SelectItem> + Clone + 'static,
    value: impl Fn() -> String + Clone + 'static,
    on_change: impl Fn(String) + 'static,
) -> SelectElement {
    picker(name, false, items, value, on_change)
}

fn plain(
    items: impl Fn() -> Vec<(String, String)> + Clone + 'static,
) -> impl Fn() -> Vec<SelectItem> + Clone + 'static {
    move || {
        items()
            .into_iter()
            .map(|(id, title)| SelectItem::new(id, title))
            .collect()
    }
}

/// More than this are searched, not read.
const MANY: usize = 12;

/// A choice in a row of filters: it carries its own name, "Status  Active".
pub fn filter(
    name: impl Fn() -> String + Clone + 'static,
    items: impl Fn() -> Vec<(String, String)> + Clone + 'static,
    value: impl Fn() -> String + Clone + 'static,
    on_change: impl Fn(String) + 'static,
) -> SelectElement {
    picker(name, true, plain(items), value, on_change)
}

/// The search field above a list.
pub fn search(name: impl Fn() -> String + Clone + 'static, value: Signal<String>) -> impl IntoElement {
    let shown = name.clone();
    view()
        .flex_1()
        .min_w(px(200.0))
        .justify_center()
        .child(
            text_input(name, Holds::Search, value)
                .placeholder(shown)
                .pl(px(42.0)),
        )
        .child(
            view()
                .absolute()
                .left(px(14.0))
                .pointer_events(nsh_core::PointerEvents::None)
                .child(quiet_icon(icons::SEARCH)),
        )
}

fn picker(
    name: impl Fn() -> String + 'static,
    says_name: bool,
    items: impl Fn() -> Vec<SelectItem> + Clone + 'static,
    value: impl Fn() -> String + Clone + 'static,
    on_change: impl Fn(String) + 'static,
) -> SelectElement {
    let name = std::rc::Rc::new(name);
    let spoken = name.clone();
    let (all, chosen, many) = (items.clone(), value.clone(), items.clone());
    let now = computed(move || {
        let v = chosen();
        all().into_iter().find(|i| *i.value == *v).map(|i| i.title)
    });
    let missing = move || now.with(Option::is_none);
    let shown = move || now.get().unwrap_or_else(|| t!("fields.choose").into());
    select()
        .items(items)
        .searchable(move || many().len() > MANY)
        .search_placeholder(|| Some(SharedString::from(t!("fields.type_to_search"))))
        .search_accessibility_label(|| Some(SharedString::from(t!("fields.type_to_search"))))
        .search_style(|s| {
            s.min_h(tokens::control_height)
                .mb(px(4.0))
                .px(px(12.0))
                .rounded(px(10.0))
                .bg(move || theme().accent)
                .text_color(move || theme().foreground)
                .text_size(|| px(if touch() { 16.0 } else { 14.0 }))
                .placeholder_color(move || color(theme().muted_foreground))
        })
        .empty(
            view()
                .p_4()
                .child(super::muted(|| t!("fields.nothing_fits")).text_center()),
        )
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
                s.p(px(6.0))
                    .rounded(px(16.0))
                    .bg(move || theme().popover)
                    .text_color(move || theme().popover_foreground),
            )
        })
        .popup_starting_style(tokens::unborn)
        .popup_ending_style(|s| s.opacity(0.0))
        .item_class("rounded-[10px] focus:bg-accent selected:font-semibold disabled:opacity-50")
        .trigger(
            view()
                .min_h(tokens::control_height)
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px(px(14.0))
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
                        .style_when(!says_name, |s| s.flex_1())
                        .style_when(missing, |s| s.text_color(move || theme().muted_foreground)),
                )
                .child(quiet_icon(icons::CHEVRON_DOWN)),
        )
        .render_item(|item: &SelectEntry| {
            view()
                .min_h(tokens::control_height)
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
        // Long words share the width there is, on two lines if they must.
        .max_w(relative(1.0))
        .p(px(4.0))
        .gap(px(2.0))
        .rounded(px(14.0))
        .bg(move || theme().accent)
        .indicator_style(|s| {
            s.top(px(4.0))
                .bottom(px(4.0))
                .rounded(px(10.0))
                .bg(tokens::raised)
                .lift(Lift::Resting)
        });
    for (id, label) in items {
        let label: Rc<dyn Fn() -> String> = label.into();
        let (value, on_change) = (value.clone(), on_change.clone());
        // No word is taken apart for want of room.
        let widest = {
            let label = label.clone();
            move || {
                let font = format!("600 {}px Figtree", if touch() { 15 } else { 14 });
                let words = label();
                let words = words.split_whitespace().map(|w| measure_text(&font, w).0);
                words.fold(0.0_f32, f32::max).ceil()
            }
        };
        let side = || if super::phone() { 10.0 } else { 16.0 };
        let selected = {
            let value = value.clone();
            move || value() == id
        };
        row = row.child(
            tab()
                .selected(selected)
                .on_press(move |_: &()| on_change(id))
                .min_h(tokens::snug_height)
                .justify_center()
                .flex_shrink(1.0)
                .px(move || px(side()))
                .min_w(move || px(widest() + 2.0 * side()))
                .rounded(px(10.0))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(strong(move || label()).text_center().text_color(move || {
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

/// The parts of a page: side by side where there is room for their names in every language, else a
/// menu. `name` is what they are parts of.
pub fn parts<T: Copy + PartialEq + 'static>(
    name: impl Fn() -> String + Clone + 'static,
    value: impl Fn() -> T + Clone + 'static,
    items: impl Fn() -> Vec<(T, Box<dyn Fn() -> String>)> + Clone + 'static,
    on_change: impl Fn(T) + Clone + 'static,
) -> impl IntoElement {
    when(|| window().width.0 < 900.0, {
        let (value, items, on_change) = (value.clone(), items.clone(), on_change.clone());
        move || {
            let (named, all, now) = (items.clone(), items.clone(), value.clone());
            let on_change = on_change.clone();
            choice(
                name.clone(),
                move || {
                    let names = named().into_iter().map(|(_, says)| says());
                    names.enumerate().map(|(i, says)| (i.to_string(), says)).collect()
                },
                {
                    let items = items.clone();
                    move || {
                        let at = items().iter().position(|(id, _)| *id == now());
                        at.map(|i| i.to_string()).unwrap_or_default()
                    }
                },
                move |chosen| {
                    let part = chosen
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| all().into_iter().nth(i));
                    if let Some((id, _)) = part {
                        on_change(id);
                    }
                },
            )
            .min_w(px(200.0))
        }
    })
    .otherwise(move || segmented(value.clone(), items(), on_change.clone()))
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
        .gap_3()
        .min_h(tokens::control_height)
        .rounded(px(10.0))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .indicator_style(|s| {
            s.size(px(22.0))
                .flex_shrink(0.0)
                .items_center()
                .justify_center()
                .rounded(px(7.0))
                .border_1()
                .border_color(move || theme().muted_foreground)
                .checked(|s| {
                    s.bg(move || theme().primary)
                        .border_color(move || theme().primary)
                })
        })
        .indicator(
            image(icons::CHECK)
                .size(px(16.0))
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
        .gap_1()
        .p_4()
        .rounded(px(14.0))
        .border(px(1.5))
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
        .child(strong(name))
        .child(super::muted(says))
}

/// One of a list of things, each a row with what it is and where: the printers that were found.
pub fn pick_row(
    src: ImageAsset,
    name: impl Fn() -> String + 'static,
    says: impl Fn() -> String + 'static,
    chosen: Memo<bool>,
    on_choose: impl Fn() + 'static,
) -> impl IntoElement {
    framed(chosen, on_choose)
        .flex_row()
        .items_center()
        .gap_3()
        .px_4()
        .py_2()
        .min_h(tokens::row_height)
        .rounded(px(14.0))
        .child(quiet_icon(src))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(strong(name))
                .child(caption(says)),
        )
        .child(when(chosen, || {
            image(icons::CIRCLE_CHECK)
                .size(px(20.0))
                .tint_color(move || theme().primary)
        }))
}

/// One of several kinds of something, by its picture.
pub fn look_card(
    look: pos_domain::catalog::Look,
    name: impl Fn() -> String + 'static,
    chosen: Memo<bool>,
    on_choose: impl Fn() + 'static,
) -> nsh_base::RadioElement {
    framed(chosen, on_choose)
        // Four beside each other, or as many as a phone has room for.
        .basis(relative(0.23))
        .min_w(px(124.0))
        .max_w(px(260.0))
        .items_center()
        .gap_2()
        .px_2()
        .py_3()
        .child(super::picture(move || look, super::Slot::Large))
        .child(strong(name).text_center().number_of_lines(2))
}

/// The frame of a choice that is seen: it takes its part of a row that wraps.
fn framed(chosen: Memo<bool>, on_choose: impl Fn() + 'static) -> nsh_base::RadioElement {
    radio()
        .checked(chosen)
        .on_change(move |_: &bool| on_choose())
        .flex_grow(1.0)
        .rounded(px(18.0))
        .border(px(1.5))
        .border_color(move || {
            if chosen.get() {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if chosen.get() {
                tokens::selected()
            } else {
                theme().card
            }
        })
        .hover(move |s| {
            s.border_color(move || {
                if chosen.get() {
                    theme().primary
                } else {
                    theme().input
                }
            })
        })
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_offset(px(2.0))
                .outline_color(move || theme().ring)
        })
}

/// The same with a picture of what is chosen, for what is easier seen than said.
pub fn picture_card(
    name: impl Fn() -> String + 'static,
    says: impl IntoReactive<SharedString>,
    chosen: Memo<bool>,
    on_choose: impl Fn() + 'static,
    looks: impl IntoElement,
) -> nsh_base::RadioElement {
    framed(chosen, on_choose)
        .w(px(140.0))
        .max_w(px(260.0))
        .gap_2()
        .p(px(10.0))
        .child(looks)
        .child(
            view()
                .px(px(4.0))
                .pb(px(4.0))
                .gap(px(2.0))
                .child(strong(name))
                .child(caption(says)),
        )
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
        .min_h(tokens::row_height)
        .rounded(px(10.0))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .track_style(|s| {
            s.w(px(48.0))
                .flex_shrink(0.0)
                .p(px(3.0))
                .rounded_full()
                .bg(move || theme().input)
                .transition_colors()
                .checked(|s| s.bg(move || theme().primary))
        })
        .thumb_style(|s| {
            s.size(px(22.0))
                .rounded_full()
                .bg(tokens::white)
                .lift(Lift::Resting)
                .transition_transform()
                .checked(|s| s.translate_x(px(20.0)))
        })
        .child(view().flex_1().child(strong(label)).child(caption(help)))
}
