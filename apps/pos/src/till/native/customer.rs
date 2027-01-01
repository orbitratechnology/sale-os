//! The customer's screen: what is being bought, what it comes to and the change, on a second
//! display. It shows only what the receipt will, in the shop's colour and under its logo.

use super::Native;
use crate::till::checkout::cart::{Cart, Paid};
use crate::till::checkout::{amount, charge_rows};
use crate::till::photos;
use crate::till::qr::qr;
use crate::till::state::Till;
use crate::till::words;
use crate::ui::{self, Tone, icons};
use nsh_core::desktop::{WindowAttributes, WindowMode};
use nsh_core::element::desktop::{current_window, displays, window as declare};
use nsh_core::prelude::*;
use pos_domain::catalog::{Look, Tint};
use pos_domain::pricing::in_cash;
use pos_domain::{CartLineId, Money};
use pos_runtime::api;
use pos_runtime::api::sale::ShelfDto;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Face {
    Welcome,
    Cart(Bill),
    Paid {
        total: String,
        change: Option<String>,
        /// The number that will be called out.
        order: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Bill {
    lines: Vec<Line>,
    /// What was scanned or changed last.
    newest: Option<CartLineId>,
    subtotal: String,
    /// What the discounts take off.
    saved: Option<String>,
    /// The service charge and the levy.
    charges: Vec<(String, String)>,
    total: String,
    /// What cash comes to, where that is not the total.
    in_cash: Option<String>,
    /// What the customer's bank app reads, and how much it pays.
    code: Option<(String, String)>,
    paying: bool,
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
    let (newest, paying) = (cart.chosen(), cart.paying());
    let code = cart.pay_code().map(|(code, what)| (code, till.money(what)));
    cart.read(|c| {
        if c.lines.is_empty() {
            return Face::Welcome;
        }
        let saved = c.line_discount_total.minor() + c.order_discount_total.minor();
        Face::Cart(Bill {
            lines: c
                .lines
                .iter()
                .map(|l| Line {
                    id: l.line_id,
                    look: l.look,
                    name: words::item(&l.name, &l.label),
                    detail: words::joined([
                        format!("{} × {}", amount(l), till.money(l.unit_price)),
                        l.deal.clone().unwrap_or_default(),
                    ]),
                    total: till.money(l.total),
                })
                .collect(),
            newest: newest.or_else(|| c.lines.last().map(|l| l.line_id)),
            subtotal: till.money(c.subtotal),
            saved: (saved > 0).then(|| till.money(Money::from_minor(saved))),
            charges: charge_rows(c.charges.as_ref(), &c.currency_code, |m| till.money(m)),
            total: till.money(c.total),
            in_cash: Some(in_cash(c.total, c.cash_step))
                .filter(|m| *m != c.total)
                .map(|m| till.money(m)),
            code: code.clone(),
            paying,
        })
    })
    .unwrap_or(Face::Welcome)
}

fn paid_face(till: Till, paid: &Paid) -> Face {
    Face::Paid {
        total: till.money(paid.total),
        change: (!paid.change.is_zero()).then(|| till.money(paid.change)),
        order: paid.order,
    }
}

/// The window, where there is no second display to fill.
const WIDE: f32 = 960.0;
const HIGH: f32 = 600.0;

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
                .title(move || {
                    let shop = native.till.workspace().business_name;
                    format!("{} · {shop}", t!("native.customer_screen"))
                })
                .default_size(size(px(WIDE), px(HIGH)))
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
            Face::Cart(_) => 1,
            Face::Paid { .. } => 2,
        })
    });
    let offers = signal(Vec::<Offer>::new());
    // Once someone has signed in, and again each time the next customer is waited for: prices
    // change.
    effect(move || {
        if native.till.session().is_some() && shows.get() == 0 {
            read_offers(native.till, offers);
        }
    });
    let at = signal(size(px(WIDE), px(HIGH)));
    let d = Display(at);
    let faces = move || {
        dynamic(move || {
            Some(match shows.get() {
                1 => cart(d, native, face),
                2 => paid(d, native, untracked(|| face.get())),
                _ => welcome(d, native, offers),
            })
        })
    };
    view()
        .flex_1()
        .bg(ui::card_colour)
        .on_layout(move |now: &Bounds<Points>| at.set(now.size))
        // A customer sees no fault of ours: the face is drawn anew.
        .child(catch_error(faces, |_, again| {
            set_timeout(Duration::from_secs(1), move || again.reset());
            view()
        }))
}

/// The display it stands on, measured: what is asked about "the window" from inside a value that
/// follows others would be the till's.
#[derive(Clone, Copy)]
struct Display(Signal<Size<Points>>);

impl Display {
    fn width(self) -> f32 {
        self.0.with(|at| at.width.0)
    }

    fn height(self) -> f32 {
        self.0.with(|at| at.height.0)
    }

    /// How much larger than on a screen of 1280 × 720 everything is: it is read from the other
    /// side of the counter, on whatever display there is.
    fn scale(self) -> f32 {
        (self.width() / 1280.0).min(self.height() / 720.0).clamp(0.3, 3.0)
    }

    /// `length` on this display.
    fn at(self, length: f32) -> impl Fn() -> Points + Copy + 'static {
        move || px(length * self.scale())
    }

    /// One that stands upright has the bill under the picture.
    fn upright(self) -> bool {
        self.width() < self.height() * 1.1
    }

    /// How wide the bill is, beside what is looked at.
    fn bill(self) -> f32 {
        (560.0 * self.scale()).min(self.width() * 0.5)
    }

    /// The width in the half beside the bill.
    fn beside_bill(self) -> f32 {
        let bill = if self.upright() { 0.0 } else { self.bill() };
        self.width() - bill - 72.0 * self.scale()
    }

    fn words(self, says: Text, size: f32) -> Text {
        says.text_size(self.at(size)).line_height(self.at(size * 1.25))
    }

    fn amount(self, says: impl Fn() -> String + 'static, size: f32) -> Text {
        self.words(ui::figure(says), size).font_weight(FontWeight::BOLD)
    }

    /// An amount as large as `most`, or as `room` has for it.
    fn fitting(
        self,
        says: impl Fn() -> String + Clone + 'static,
        most: f32,
        room: impl Fn() -> f32 + 'static,
    ) -> Text {
        let long = says.clone();
        let size = computed(move || {
            // No digit is wider than this share of its height.
            let wide = |c: char| if c.is_ascii_digit() { 0.64 } else { 0.32 };
            let digits: f32 = long().chars().map(wide).sum();
            (most * self.scale()).min(room() / digits.max(1.0)).max(20.0)
        });
        ui::figure(says)
            .text_size(move || px(size.get()))
            .line_height(move || px(size.get() * 1.25))
            .font_weight(FontWeight::BOLD)
    }
}

/// Two parts: what is looked at on its colour, and what is read beside it on white.
fn halves(
    d: Display,
    colour: impl Fn() -> AdaptiveColor + 'static,
    left: impl IntoElement,
    right: impl IntoElement,
) -> View {
    view()
        .flex_1()
        .flex_row()
        .style_when(move || d.upright(), |s| s.flex_col())
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .p(d.at(36.0))
                .bg(colour)
                .child(left),
        )
        .child(right)
}

/// The shop's logo on this display.
fn logo(d: Display, native: Native, high: f32, on_colour: bool) -> View {
    ui::shop_mark(
        move || native.till.logo(),
        move || native.till.workspace().business_name,
        move || high * d.scale(),
        on_colour,
    )
}

/// The shop and the time, on every face.
fn top(d: Display, native: Native) -> impl IntoElement {
    ui::row()
        .flex_shrink(0.0)
        .gap(d.at(14.0))
        .child(logo(d, native, 56.0, false))
        .child(
            d.words(ui::strong(move || native.till.workspace().business_name), 22.0)
                .flex_1()
                .number_of_lines(1),
        )
        .child(clock(d))
}

fn clock(d: Display) -> Text {
    let now = signal(crate::clock::time_now());
    set_interval(Duration::from_secs(5), move || now.set(crate::clock::time_now()));
    d.words(ui::strong(move || now.get()), 20.0).tabular_nums()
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

/// Something the shop sells, shown while nobody is served.
#[derive(Debug, Clone, PartialEq)]
struct Offer {
    look: Look,
    name: String,
    price: String,
}

/// The quick items, or else what there is.
fn read_offers(till: Till, offers: Signal<Vec<Offer>>) {
    spawn(async move {
        for shelf in [ShelfDto::Quick, ShelfDto::All] {
            let page = till
                .ask(move |s| async move { api::sale::catalog_shelf(&s, shelf, 0, 24).await })
                .await;
            let Ok(page) = page else { return };
            let all: Vec<_> = page
                .products
                .into_iter()
                .filter_map(|p| {
                    let least = p.variants.iter().min_by_key(|v| v.price)?;
                    Some(Offer {
                        look: p.look,
                        price: till.price_of(least.price, least.unit),
                        name: p.name,
                    })
                })
                .collect();
            if !all.is_empty() {
                offers.try_set(all);
                return;
            }
        }
    });
}

/// How long one product stays, and one of the shop's own pictures: there may be words on it.
const EACH: Duration = Duration::from_secs(6);
const EACH_PICTURE: Duration = Duration::from_secs(10);

/// One of the shop's own pictures, as it fills the room it has.
pub(in crate::till) fn picture(till: Till, id: uuid::Uuid, fit: ResizeMode) -> View {
    let read = signal(None);
    spawn(async move {
        let jpeg = till
            .ask(move |s| async move { api::display_picture_get(&s, id).await })
            .await;
        if let Ok(Some(jpeg)) = jpeg {
            read.try_set(Some(photos::shown(&jpeg)));
        }
    });
    view().absolute().inset_0().child(dynamic(move || {
        let picture = read.get()?;
        Some(
            image(picture)
                .size_full()
                .object_fit(fit)
                .fade_duration(350.0)
                .into_element(),
        )
    }))
}

/// The waiting screen as it will be, small, for who is changing it.
pub(in crate::till) fn preview(native: Native) -> impl IntoElement {
    let at = signal(size(px(480.0), px(270.0)));
    let offers = signal(Vec::<Offer>::new());
    read_offers(native.till, offers);
    let screen = view()
        .w_full()
        .aspect_ratio(16.0 / 9.0)
        .rounded(px(20.0))
        .overflow_hidden()
        .border_1()
        .border_color(move || nsh_base::theme().border)
        .role(AccessibilityRole::Image)
        .label(|| SharedString::from(t!("branding.as_your_customers_see_it")))
        .on_layout(move |now: &Bounds<Points>| at.set(now.size))
        .child(view().flex_1().accessibility_elements_hidden(true).child(welcome(
            Display(at),
            native,
            offers,
        )));
    // The limit is on a frame of its own: on the same view, the page keeps the height of the full width free.
    view().w_full().max_w(px(640.0)).child(screen)
}

/// What is beside the greeting.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Beside {
    Products,
    Pictures,
    Nothing,
}

fn welcome(d: Display, native: Native, offers: Signal<Vec<Offer>>) -> AnyElement {
    let till = native.till;
    let beside = computed(move || match till.workspace().brand.idle.as_str() {
        "pictures" if !till.pictures().is_empty() => Beside::Pictures,
        // Nothing to sell yet, or nobody has signed in since the till was started.
        "nothing" => Beside::Nothing,
        _ if offers.with(Vec::is_empty) => Beside::Nothing,
        _ => Beside::Products,
    });
    let said = move || {
        let lines = till.workspace().brand.greeting;
        if lines.is_empty() {
            vec![t!("native.welcome")]
        } else {
            lines
        }
    };
    let alone = move || beside.get() == Beside::Nothing;
    let greeting = view()
        .flex_1()
        .justify_center()
        .gap(d.at(20.0))
        .style_when(alone, |s| s.items_center())
        .child(logo(d, native, 132.0, true))
        .child(each(
            move || said().into_iter().enumerate().collect::<Vec<_>>(),
            |(at, _)| *at,
            move |line, _| {
                // The first line is the greeting; what is under it says more.
                let first = untracked(|| line.get().0) == 0;
                d.words(ui::title(move || line.get().1), if first { 68.0 } else { 34.0 })
                    .font_weight(FontWeight::BOLD)
                    .style_when(alone, |s| s.text_center())
                    .text_color(ui::on_primary)
            },
        ))
        .child(
            d.words(ui::strong(move || till.workspace().business_name), 30.0)
                .number_of_lines(2)
                .text_color(ui::on_primary),
        );
    halves(
        d,
        ui::primary,
        view()
            .flex_1()
            .child(clock(d).text_color(ui::on_primary))
            .child(greeting),
        dynamic(move || {
            Some(match beside.get() {
                Beside::Products => products(d, offers),
                Beside::Pictures => own_pictures(till),
                Beside::Nothing => return None,
            })
        }),
    )
    .into_element()
}

fn half() -> View {
    view().flex_1().min_w(px(0.0)).min_h(px(0.0))
}

/// The shop's pictures, one after another, each whole.
fn own_pictures(till: Till) -> AnyElement {
    let turn = signal(0_usize);
    set_interval(EACH_PICTURE, move || turn.update(|t| *t = t.wrapping_add(1)));
    half()
        .bg(ui::card_colour)
        .child(dynamic(move || {
            let all = till.pictures();
            let id = *all.get(turn.get() % all.len().max(1))?;
            Some(picture(till, id, ResizeMode::Contain).into_element())
        }))
        .into_element()
}

/// What the shop sells, one after another, with its price.
fn products(d: Display, offers: Signal<Vec<Offer>>) -> AnyElement {
    let turn = signal(0_usize);
    set_interval(EACH, move || turn.update(|t| *t = t.wrapping_add(1)));
    let shown = computed(move || {
        let turn = turn.get();
        offers.with(|all| all.get(turn % all.len().max(1)).cloned())
    });
    half()
        .child(dynamic(move || {
            shown.get().map(|offer| {
                let look = offer.look;
                let colour = look.colour;
                view()
                    .flex_1()
                    .bg(move || ui::tint_soft(colour))
                    .p(d.at(36.0))
                    .items_center()
                    .justify_center()
                    .gap(d.at(20.0))
                    .child(
                        view()
                            .bind_motion(&motion().entering(ui::arrives()))
                            .items_center()
                            .gap(d.at(20.0))
                            .child(large_picture(d, move || look))
                            .child(
                                d.words(ui::heading(offer.name), 38.0)
                                    .text_center()
                                    .number_of_lines(2),
                            )
                            .child(d.amount(move || offer.price.clone(), 30.0)),
                    )
                    .into_element()
            })
        }))
        .into_element()
}

/// As large as the half it stands in lets it be.
fn large_picture(d: Display, look: impl Fn() -> Look + 'static) -> View {
    let side = move || {
        if d.upright() {
            (d.height() * 0.28).min(d.width() * 0.6)
        } else {
            (d.height() * 0.46).min(d.width() * 0.36)
        }
    };
    ui::poster(look, side).w(move || px(side())).rounded(d.at(32.0))
}

fn cart(d: Display, native: Native, face: Memo<Face>) -> AnyElement {
    let bill = computed(move || {
        face.with(|f| match f {
            Face::Cart(bill) => Some(bill.clone()),
            _ => None,
        })
    });
    let lines = computed(move || bill.with(|b| b.as_ref().map(|b| b.lines.clone()).unwrap_or_default()));
    let newest = computed(move || {
        bill.with(|b| {
            let b = b.as_ref()?;
            b.lines.iter().find(|l| Some(l.id) == b.newest).cloned()
        })
    });
    let paying = computed(move || bill.with(|b| b.as_ref().is_some_and(|b| b.paying)));
    let read = move |f: fn(&Bill) -> String| move || bill.with(|b| b.as_ref().map(f).unwrap_or_default());
    let total = read(|b| b.total.clone());
    let rounded = computed(move || bill.with(|b| b.as_ref().and_then(|b| b.in_cash.clone())));
    let code = computed(move || bill.with(|b| b.as_ref().and_then(|b| b.code.clone())));
    let left = view().flex_1().child(top(d, native)).child(
        when(
            move || code.with(Option::is_some),
            move || scan_to_pay(d, native.till, code),
        )
        .otherwise(move || {
            when(paying, move || {
                view()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(d.at(12.0))
                    .bind_motion(&motion().entering(ui::arrives()))
                    .child(ui::icon(icons::WALLET, ui::selected_ink).size(d.at(88.0)))
                    .child(d.words(ui::heading(|| t!("native.to_pay")), 34.0))
                    .child(d.fitting(total, 104.0, move || d.beside_bill()))
                    .child(when(
                        move || rounded.with(Option::is_some),
                        move || {
                            d.words(
                                ui::strong(move || {
                                    t!(
                                        "native.amount_in_cash",
                                        amount = rounded.get().unwrap_or_default()
                                    )
                                }),
                                30.0,
                            )
                            .tabular_nums()
                        },
                    ))
            })
            .otherwise(move || dynamic(move || newest.get().map(|line| shown_large(d, line).into_element())))
        }),
    );
    halves(
        d,
        move || {
            if paying.get() {
                ui::selected()
            } else {
                newest.with(|l| ui::tint_soft(l.as_ref().map_or(Tint::Slate, |l| l.look.colour)))
            }
        },
        left,
        order(d, bill, lines),
    )
    .into_element()
}

/// The shop's payment code, as large as it goes: a phone reads it from across the counter.
fn scan_to_pay(d: Display, till: Till, code: Memo<Option<(String, String)>>) -> impl IntoElement {
    let amount = move || code.with(|c| c.as_ref().map(|c| c.1.clone()).unwrap_or_default());
    let side = move || {
        if d.upright() {
            (d.height() * 0.32).min(d.width() * 0.7)
        } else {
            (d.height() * 0.52).min(d.beside_bill() * 0.8)
        }
    };
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(d.at(16.0))
        .bind_motion(&motion().entering(ui::arrives()))
        .child(
            ui::row()
                .gap(d.at(16.0))
                .children(
                    untracked(|| till.payment_code())
                        .is_some_and(|(code, _)| code.is_lanka_qr())
                        .then(|| ui::logo(ui::Brand::LankaQr, 76.0 * untracked(|| d.scale()))),
                )
                .child(d.words(ui::heading(|| t!("native.scan_to_pay")), 34.0)),
        )
        .child(qr(
            move || t!("checkout.payment_code_for_amount", amount = amount()),
            move || code.with(|c| c.as_ref().map(|c| c.0.clone())),
            side,
        ))
        .child(d.amount(amount, 44.0))
}

/// What was added last, as large as it goes: the customer sees that it is theirs, and its price.
fn shown_large(d: Display, line: Line) -> impl IntoElement {
    let look = line.look;
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(d.at(10.0))
        .bind_motion(&motion().entering(ui::arrives()))
        .child(large_picture(d, move || look))
        .child(
            d.words(ui::heading(line.name), 40.0)
                .text_center()
                .number_of_lines(2),
        )
        .child(
            d.words(ui::figure(line.detail), 26.0)
                .font_weight(FontWeight::SEMIBOLD),
        )
}

/// The bill: every line with its picture, and the total under them.
fn order(d: Display, bill: Memo<Option<Bill>>, lines: Memo<Vec<Line>>) -> impl IntoElement {
    let list = element_ref();
    // The newest line is what the customer looks for.
    let count = computed(move || lines.with(Vec::len));
    effect(move || {
        count.get();
        list.scroll_to_end(true);
    });
    let read = move |f: fn(&Bill) -> String| move || bill.with(|b| b.as_ref().map(f).unwrap_or_default());
    let saved = computed(move || bill.with(|b| b.as_ref().and_then(|b| b.saved.clone())));
    let charges = computed(move || bill.with(|b| b.as_ref().map(|b| b.charges.clone()).unwrap_or_default()));
    view()
        .w(move || {
            if d.upright() {
                Length::from(relative(1.0))
            } else {
                Length::from(px(d.bill()))
            }
        })
        .style_when(move || d.upright(), |s| s.flex_1())
        .min_h(px(0.0))
        .p(d.at(28.0))
        .gap(d.at(16.0))
        .child(d.words(ui::heading(|| t!("native.your_order")), 28.0))
        .child(
            ui::scroller()
                .element_ref(&list)
                .flex_1()
                .child(view().gap(d.at(14.0)).child(each(
                    lines,
                    |l| l.id,
                    move |line: ReadSignal<Line>, _| row(d, line),
                ))),
        )
        .child(
            ui::inset()
                .rounded(d.at(24.0))
                .p(d.at(22.0))
                .gap(d.at(12.0))
                .child(when(
                    move || saved.with(Option::is_some) || !charges.with(Vec::is_empty),
                    move || {
                        view()
                            .gap(d.at(8.0))
                            .child(pair(
                                d.words(ui::muted(|| t!("common.subtotal")), 18.0),
                                d.words(ui::figure(read(|b| b.subtotal.clone())), 18.0),
                            ))
                            .child(when(
                                move || saved.with(Option::is_some),
                                move || {
                                    pair(
                                        d.words(ui::toned(Tone::Good, || t!("native.you_save")), 18.0)
                                            .font_weight(FontWeight::SEMIBOLD),
                                        d.words(
                                            ui::toned(Tone::Good, move || saved.get().unwrap_or_default()),
                                            18.0,
                                        )
                                        .tabular_nums()
                                        .font_weight(FontWeight::SEMIBOLD),
                                    )
                                },
                            ))
                            .child(each(
                                charges,
                                |(name, _)| name.clone(),
                                move |row, _| {
                                    pair(
                                        d.words(ui::muted(move || row.get().0), 18.0),
                                        d.words(ui::figure(move || row.get().1), 18.0),
                                    )
                                },
                            ))
                            .child(ui::dashes())
                    },
                ))
                .child(pair(
                    d.words(ui::strong(|| t!("common.total")), 24.0),
                    d.amount(read(|b| b.total.clone()), 54.0),
                )),
        )
}

fn pair(name: Text, amount: Text) -> View {
    ui::row().justify_between().gap_3().child(name).child(amount)
}

fn row(d: Display, line: ReadSignal<Line>) -> impl IntoElement {
    let look = move || line.with(|l| l.look);
    ui::row()
        .bind_motion(&motion().entering(ui::arrives()))
        .gap(d.at(18.0))
        .child(
            ui::poster(look, move || 72.0 * d.scale())
                .w(d.at(72.0))
                .rounded(d.at(18.0)),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    d.words(ui::strong(move || line.with(|l| l.name.clone())), 21.0)
                        .number_of_lines(2),
                )
                .child(
                    d.words(ui::muted(move || line.with(|l| l.detail.clone())), 17.0)
                        .tabular_nums(),
                ),
        )
        .child(d.amount(move || line.with(|l| l.total.clone()), 22.0))
}

fn paid(d: Display, native: Native, face: Face) -> AnyElement {
    let Face::Paid { total, change, order } = face else {
        return view().into_element();
    };
    let says = total.clone();
    let thanks = view()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(d.at(18.0))
        .child(
            view()
                .bind_motion(&motion().entering(ui::arrives()))
                .items_center()
                .gap(d.at(18.0))
                .child(ui::icon(icons::CIRCLE_CHECK, move || Tone::Good.ink()).size(d.at(110.0)))
                .child(d.words(ui::title(|| t!("native.thank_you")), 58.0))
                .child(match change {
                    Some(change) => ui::card()
                        .items_center()
                        .rounded(d.at(28.0))
                        .px(d.at(56.0))
                        .py(d.at(22.0))
                        .mt(d.at(8.0))
                        .child(d.words(ui::toned(Tone::Good, || t!("native.change")), 26.0))
                        .child(
                            d.fitting(
                                move || change.clone(),
                                112.0,
                                move || d.width() - 200.0 * d.scale(),
                            )
                            .text_color(move || Tone::Good.ink()),
                        ),
                    None => view(),
                })
                .children(order.map(|n| {
                    ui::row()
                        .gap(d.at(16.0))
                        .child(d.words(ui::strong(|| t!("orders.your_order_number")), 34.0))
                        .child(d.amount(move || n.to_string(), 64.0))
                }))
                .child(
                    d.words(
                        ui::strong(move || t!("native.paid_total", total = says.clone())),
                        28.0,
                    )
                    .tabular_nums(),
                ),
        );
    view()
        .flex_1()
        .p(d.at(36.0))
        .bg(|| Tone::Good.soft())
        .child(top(d, native))
        .child(thanks)
        .into_element()
}
