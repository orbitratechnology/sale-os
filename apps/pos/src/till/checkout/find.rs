//! One field for everything that is looked up: a barcode or SKU typed or scanned into it, or a
//! few letters of a name.

use super::cart::{Cart, Message, cart, new_scan};
use crate::till::{money, words};
use crate::ui::{self, Lifts, Tone, icons};
use nsh_base::theme;
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::dto::{AddViaDto, CatalogHitDto, ScanSourceDto};
use std::time::{Duration, Instant};

/// A pause this long means someone stopped typing.
const PAUSE: Duration = Duration::from_millis(80);
const MOST: u32 = 8;

/// Whether a field was filled at a scanner's speed.
#[derive(Clone, Copy)]
pub struct Pace(Stored<Option<Instant>>);

impl Pace {
    pub fn new() -> Self {
        Self(stored(None))
    }

    /// Called with every change, before the field holds it.
    pub fn typed(self, was_empty: bool) {
        if was_empty {
            self.0.with(|b| *b = Some(Instant::now()));
        }
    }

    pub fn scanned(self, code: &str, max_gap_ms: u32) -> bool {
        let keys = u32::try_from(code.chars().count()).unwrap_or(u32::MAX);
        keys >= 4
            && self.0.with(|b| {
                b.is_some_and(|b| b.elapsed() <= Duration::from_millis(u64::from(max_gap_ms)) * keys)
            })
    }
}

#[derive(Clone, Copy)]
struct Search {
    cart: Cart,
    query: Signal<String>,
    hits: Signal<Vec<CatalogHitDto>>,
    /// What the hits answer; `None` while the answer is on its way.
    answered: Signal<Option<String>>,
    at: Signal<usize>,
    /// Someone moved through the list: Enter takes what they stopped at.
    moved: Signal<bool>,
    turn: Stored<u64>,
    pace: Pace,
    field: ElementRef,
}

impl Search {
    fn typed(self, text: &str) {
        self.pace.typed(self.query.with_untracked(String::is_empty));
        self.query.set(text.to_owned());
        self.look(text.trim().to_owned());
    }

    fn look(self, text: String) {
        let turn = self.turn.with(|t| {
            *t += 1;
            *t
        });
        self.moved.set(false);
        self.answered.set(None);
        if text.is_empty() {
            self.hits.set(Vec::new());
            return;
        }
        spawn(async move {
            timer(PAUSE).await;
            if self.turn.with(|t| *t) != turn {
                return;
            }
            let query = text.clone();
            let found = self
                .cart
                .till
                .ask(move |s| async move { api::sale::catalog_search(&s, query, MOST).await })
                .await
                .unwrap_or_default();
            // An answer to an older question changes nothing.
            if self.turn.with(|t| *t) == turn {
                batch(|| {
                    self.at.set(0);
                    self.hits.set(found);
                    self.answered.set(Some(text));
                });
            }
        });
    }

    fn close(self) {
        self.turn.with(|t| *t += 1);
        batch(|| {
            self.query.set(String::new());
            self.hits.set(Vec::new());
            self.answered.set(None);
        });
    }

    /// Nothing holds what was typed; the hits are only called something like it.
    fn alike(self) -> bool {
        self.hits
            .with(|h| h.first().is_some_and(|h| h.matched_by == "similar"))
    }

    fn step(self, down: bool) {
        let last = self.hits.with_untracked(Vec::len).saturating_sub(1);
        self.moved.set(true);
        self.at.update(|a| {
            *a = if down {
                (*a + 1).min(last)
            } else {
                a.saturating_sub(1)
            };
        });
    }

    fn pick(self, at: usize) {
        let Some(hit) = self.hits.with_untracked(|h| h.get(at).cloned()) else {
            return;
        };
        self.close();
        self.cart
            .add(hit.variant_id, hit.name, hit.unit, AddViaDto::Search);
        self.cart.rest();
    }

    /// Enter. A name takes the product it found; a code goes the way of a scan, so that pack
    /// barcodes and scale labels count for what they say.
    fn submit(self, text: &str) {
        let code = text.trim().to_owned();
        if code.is_empty() {
            self.cart.rest();
            return;
        }
        let current = self.answered.with_untracked(|a| a.as_deref() == Some(&code));
        let by_name = self
            .hits
            .with_untracked(|h| h.first().is_some_and(|h| h.matched_by == "search"));
        // Only called something like it: Enter shows the nearest, and only a second one takes it.
        let alike = self.alike();
        if current && alike && !self.moved.get_untracked() {
            self.at.set(0);
            self.moved.set(true);
            // Enter took the keyboard away; the next one is the answer.
            self.field.focus();
            return;
        }
        let digits = code.len() >= 6 && code.bytes().all(|b| b.is_ascii_digit());
        if self.moved.get_untracked() || (current && by_name && !digits) {
            self.pick(self.at.get_untracked());
            return;
        }
        let gap = untracked(|| self.cart.till.preferences().scanner_max_key_gap_ms);
        let quick = self.pace.scanned(&code, gap);
        self.close();
        let source = if quick {
            ScanSourceDto::Scanner
        } else {
            ScanSourceDto::Manual
        };
        self.cart.submit(code, new_scan(), source);
        self.cart.rest();
    }
}

pub fn find() -> impl IntoElement {
    let c = cart();
    let s = Search {
        cart: c,
        query: signal(String::new()),
        hits: signal(Vec::new()),
        answered: signal(None),
        at: signal(0),
        moved: signal(false),
        turn: stored(0),
        pace: Pace::new(),
        field: element_ref(),
    };
    // F2, and "Search for it" with its text.
    let seen = stored(untracked(|| c.find_asked()));
    effect(move || {
        let asked = c.find_asked();
        if seen.with(|n| std::mem::replace(n, asked)) != asked {
            spawn(async move {
                let text = c.take_find_text();
                if !text.is_empty() {
                    s.typed(&text);
                }
                s.field.focus();
            });
        }
    });

    let open = computed(move || {
        s.hits.with(|h| !h.is_empty()) || s.answered.with(|a| a.as_ref().is_some_and(|a| !a.is_empty()))
    });
    let anchor = element_ref();
    // A code nobody knows: the field shakes its head.
    let shake = motion();
    effect(move || {
        if matches!(c.message(), Some(Message::NotFound { .. })) {
            let _ = shake.play(ui::refuses());
        }
    });
    view()
        .element_ref(&anchor)
        .bind_motion(&shake)
        .child(
            ui::text_box(|| t!("checkout.find_or_scan"))
                .element_ref(&s.field)
                .value(move || s.query.get())
                .on_change(move |text: &str| s.typed(text))
                .on_submit(move |text: &str| s.submit(text))
                .placeholder(|| t!("checkout.find_or_scan_f2"))
                .auto_correct(false)
                .auto_capitalize(AutoCapitalize::None)
                .disabled(move || c.paying() || c.done())
                .role(AccessibilityRole::Combobox)
                .accessibility_state(move || AccessibilityState {
                    expanded: Some(open.get()),
                    has_popup: true,
                    ..AccessibilityState::default()
                })
                .min_h(ui::tall_height)
                .rounded(px(14.0))
                .pl(px(46.0)),
        )
        .child(
            view()
                .absolute()
                .left(px(16.0))
                .top_0()
                .bottom_0()
                .justify_center()
                .pointer_events(PointerEvents::None)
                .child(ui::quiet_icon(icons::SEARCH).size(px(20.0))),
        )
        .child(when(open, move || results(s, anchor)))
}

fn results(s: Search, anchor: ElementRef) -> impl IntoElement {
    // The field keeps the keyboard; these keys move through the list.
    let list_key = KeyOptions {
        when: When::Always,
        repeat: true,
        ..KeyOptions::default()
    };
    on_key_with("down", list_key, move |_| s.step(true));
    on_key_with("up", list_key, move |_| s.step(false));
    on_key_with("escape", list_key, move |_| s.close());
    let count = computed(move || s.hits.with(Vec::len));
    overlay()
        .anchor(&anchor)
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(4.0))
        .margin(px(8.0))
        .on_press_outside(move |_: &Point<Points>| s.close())
        .on_cancel(move || s.close())
        .w(move || px(560.0).min(window().width - px(32.0)))
        .p(px(6.0))
        .rounded(px(18.0))
        .bg(move || theme().popover)
        .lift(ui::Lift::Floating)
        .role(AccessibilityRole::Listbox)
        .label(|| SharedString::from(t!("checkout.search_results")))
        .child(when(
            move || s.alike(),
            || {
                view()
                    .px_2()
                    .pt_1()
                    .pb_2()
                    .child(ui::muted(|| t!("checkout.nothing_is_called_that")))
            },
        ))
        .child(
            when(
                move || count.get() > 0,
                move || {
                    each(
                        s.hits,
                        |h| h.variant_id,
                        move |hit, at| {
                            let on =
                                computed(move || s.at.get() == at.get() && (s.moved.get() || !s.alike()));
                            result(s, computed(move || hit.get()), on, move || untracked(|| at.get()))
                        },
                    )
                },
            )
            .otherwise(|| view().p_3().child(ui::muted(|| t!("checkout.nothing_matches")))),
        )
}

fn result(
    s: Search,
    hit: Memo<CatalogHitDto>,
    on: Memo<bool>,
    at: impl Fn() -> usize + 'static,
) -> impl IntoElement {
    let store = s.cart.till;
    view()
        .role(AccessibilityRole::Option)
        .accessibility_state(move || AccessibilityState {
            selected: on.get(),
            ..AccessibilityState::default()
        })
        .on_press(move || s.pick(at()))
        .focusable(false)
        .flex_row()
        .items_center()
        .gap_3()
        .px_2()
        .py_1()
        .min_h(px(60.0))
        .rounded(px(12.0))
        .hover(|s| s.bg(move || theme().accent))
        .style_when(on, |s| s.bg(ui::selected))
        .child(ui::picture(move || hit.with(|h| h.look), ui::Slot::Medium))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(ui::strong(move || hit.with(|h| full_name(&h.name, &h.label))).number_of_lines(1))
                .child(when(
                    move || hit.with(|h| h.sku.is_some() || h.shelf.is_some()),
                    move || {
                        ui::caption(move || {
                            hit.with(|h| {
                                words::joined([
                                    h.sku.clone().unwrap_or_default(),
                                    h.shelf
                                        .as_ref()
                                        .map(|s| t!("catalog.shelf_name", name = s))
                                        .unwrap_or_default(),
                                ])
                            })
                        })
                    },
                )),
        )
        .child(when(
            move || hit.with(|h| h.on_hand.is_some()),
            move || {
                let left = computed(move || hit.with(|h| h.on_hand.unwrap_or_default()));
                let gone = computed(move || money::none_left(left.get()));
                ui::toned(Tone::Neutral, move || {
                    if gone.get() {
                        t!("checkout.none_in_stock")
                    } else {
                        t!("checkout.qty_in_stock", qty = money::quantity(left.get()))
                    }
                })
                .style_when(gone, |s| s.text_color(move || Tone::Danger.ink()))
            },
        ))
        .child(
            ui::figure(move || hit.with(|h| store.money(h.price)))
                .min_w(px(80.0))
                .text_right(),
        )
}

/// A product's name with its variant: "T-shirt · Blue, M".
pub fn full_name(name: &str, label: &str) -> String {
    if label.is_empty() {
        name.to_owned()
    } else {
        format!("{name} · {label}")
    }
}
