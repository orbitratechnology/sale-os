//! Short messages over the screen: something was done (often with Undo), or failed in passing.

use crate::ui::{self, Lifts, Tone};
use nsh_base::{Anchor, ToastManager, ToastMotion, ToastOptions, ToastStackState, theme, toast, toast_stack};
use nsh_core::{prelude::*, time::now};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone)]
struct Notice {
    tone: Tone,
    text: SharedString,
    /// What its buttons say and do.
    actions: Vec<Way>,
}

/// A button's words and what it does.
type Way = (SharedString, Rc<dyn Fn()>);

/// A message never changes once it is up.
impl PartialEq for Notice {
    fn eq(&self, other: &Self) -> bool {
        self.tone == other.tone && self.text == other.text
    }
}

/// Puts messages up. `Copy`, like every store.
#[derive(Clone, Copy)]
pub struct Notices {
    manager: Stored<ToastManager<u64, Notice>>,
    next: Stored<u64>,
    changed: Signal<u64>,
}

impl Notices {
    pub fn new() -> Self {
        Self {
            manager: stored(ToastManager::new(ToastMotion::sonner())),
            next: stored(0),
            changed: signal(0),
        }
    }

    /// Something was done.
    pub fn done(self, text: impl Into<SharedString>) {
        self.push(Tone::Good, text.into(), Vec::new());
    }

    /// Something was done and can be taken back.
    pub fn undo(self, text: impl Into<SharedString>, undo: impl Fn() + 'static) {
        self.push(
            Tone::Neutral,
            text.into(),
            vec![(t!("common.undo").into(), Rc::new(undo))],
        );
    }

    /// Something was done and there is more that can be done with it. The last way undoes it.
    pub fn offer(self, text: impl Into<SharedString>, ways: Vec<(String, Rc<dyn Fn()>)>) {
        let ways = ways.into_iter().map(|(name, act)| (name.into(), act)).collect();
        self.push(Tone::Neutral, text.into(), ways);
    }

    /// Something failed that has no field to stand next to.
    pub fn problem(self, text: impl Into<SharedString>) {
        self.push(Tone::Danger, text.into(), Vec::new());
    }

    fn push(self, tone: Tone, text: SharedString, actions: Vec<Way>) {
        let id = self.next.with(|n| {
            *n += 1;
            *n
        });
        // Long enough to read; longer when there is something to press or to act on.
        let secs = if !actions.is_empty() || tone == Tone::Danger {
            8
        } else {
            4
        };
        self.manager.with(|m| {
            m.push(
                id,
                Notice { tone, text, actions },
                ToastOptions::timeout(Some(Duration::from_secs(secs))),
                now(),
            )
        });
        self.bump();
    }

    fn dismiss(self, id: u64) {
        self.manager.with(|m| m.dismiss(&id, now()));
        self.bump();
    }

    fn bump(self) {
        self.changed.update(|n| *n += 1);
    }
}

impl Default for Notices {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the messages show: once, over everything else in the window.
pub fn notices(store: Notices) -> impl IntoElement {
    let state = ToastStackState::new();
    // A clock only while something shows: an idle till does no work.
    let busy = computed(move || {
        store.changed.get();
        !store.manager.with(|m| m.is_empty())
    });
    effect(move || {
        if busy.get() {
            set_interval(Duration::from_millis(100), move || {
                if store
                    .manager
                    .with(|m| m.advance(now(), state.is_expanded()).changed)
                {
                    store.bump();
                }
            });
        }
    });
    let shown = move || {
        store.changed.get();
        store.manager.with(|m| {
            m.visible(3)
                .map(|(id, n, status)| (*id, n.clone(), status))
                .collect::<Vec<_>>()
        })
    };
    // They float: nothing moves for them. In the middle at the bottom they cover neither Pay nor
    // the lock; on a phone Pay is there, so they come over the list, under the title and the row
    // to search and scan: whoever reads "No barcode in that photo" can press the camera again.
    let small = ui::phone;
    view()
        .absolute()
        .left_0()
        .right_0()
        .px_4()
        .items_center()
        .pointer_events(PointerEvents::BoxNone)
        .style_with(move |s| {
            if small() {
                s.top(px(132.0))
            } else {
                s.bottom(px(40.0))
            }
        })
        .when(!os().is_desktop(), |v| v.pt_safe_area())
        .child(
            toast_stack()
                // Escape belongs to the screen, whatever notice is up; notices leave by themselves.
                .close_on_escape(false)
                .placement(move || {
                    if small() {
                        Anchor::TopCenter
                    } else {
                        Anchor::BottomCenter
                    }
                })
                .state(state)
                .w_full()
                .max_w(px(400.0))
                .child(each(
                    shown,
                    |(id, _, _)| *id,
                    move |item, _| {
                        let (id, notice, _) = untracked(|| item.get());
                        let label = notice.text.clone();
                        let tone = notice.tone;
                        let words = ui::row()
                            .gap_3()
                            .flex_1()
                            .min_w(px(200.0))
                            .child(ui::icon(tone.sign().unwrap_or(ui::icons::INFO), move || {
                                tone.ink()
                            }))
                            .child(ui::body(notice.text.clone()).flex_1());
                        // What can be done about it goes under the words where both are long.
                        let line = ui::row()
                            .flex_wrap()
                            .justify_end()
                            .gap_x_3()
                            .gap_y_2()
                            .child(words);
                        let line = line.children(notice.actions.into_iter().map(|(name, act)| {
                            ui::button(ui::Kind::Secondary, name, move || {
                                store.dismiss(id);
                                act();
                            })
                        }));
                        toast()
                            .transition_status(move || item.get().2)
                            .role(if tone == Tone::Danger {
                                AccessibilityRole::Alert
                            } else {
                                AccessibilityRole::Status
                            })
                            .accessibility_label(move || Some(label.clone()))
                            .on_dismiss_request(move || store.dismiss(id))
                            .rounded(px(10.0))
                            .border_1()
                            .border_color(move || theme().border)
                            .px_4()
                            .py_2()
                            .min_h(px(48.0))
                            .justify_center()
                            .bg(move || theme().popover)
                            .lift(ui::Lift::Floating)
                            .transition_all()
                            .duration(ui::Pace::Fast.ms())
                            .starting_class("opacity-0 translate-y-4")
                            .ending_class("opacity-0")
                            .child(line)
                    },
                )),
        )
}
