//! Selling: scan or find, change, park, take the money. The cart and the total never leave the
//! screen; taking payment changes the panel beside them.

mod arrange;
mod asks;
mod beep;
mod belongs;
pub mod cart;
mod find;
pub mod layout;
mod lines;
pub mod order;
mod parked;
mod pay;
mod practice;
mod shelf;
mod status;
mod summary;
mod tables;
mod terminal;
mod trouble;
mod weigh;

use crate::till::camera;
use crate::till::shell::phone;
use crate::till::state::{Screen, Till};
use crate::ui::{self, Kind, Tone, icons};
use cart::{Ask, Cart, Message, PayWay, cart};
use nsh_core::{LiveRegion, prelude::*};
use pos_domain::CartLineId;

pub use asks::ask;
pub use cart::Exchange;
pub use find::full_name;
pub use layout::shop_look;
pub use lines::amount;
pub use pay::short_way;
pub use summary::charge_rows;

/// Checkout, which stays under the other screens.
pub fn checkout() -> impl IntoElement {
    let c = cart();
    // Items on one side and the bill on the other; without the items, the lines get their room.
    let beside = computed(move || c.items_beside() && !phone());
    // Once it is taken the items are back, for the next customer.
    let taking = computed(move || c.paying() && !c.done());
    let left = computed(move || c.layout().left);
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_row()
        .style_when(left, |s| s.flex_row_reverse())
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                // On a phone, payment takes the whole screen.
                .style_when(move || phone() && busy(c), |s| s.hidden())
                .child(entry(beside))
                .child(messages())
                .child(when(beside, move || {
                    view()
                        .flex_1()
                        .min_h(px(0.0))
                        .px_4()
                        // While money is taken, what is paid for stands there instead.
                        .style_when(taking, |s| s.hidden())
                        .child(shelf::shelf(|_| ()))
                }))
                .child(when(
                    move || !beside.get() || taking.get(),
                    || lines::lines(false),
                ))
                .child(when(phone, move || {
                    when(
                        move || order::takes(c),
                        move || view().px_4().pb_2().child(order::strip(c)),
                    )
                }))
                .child(when(phone, summary::bar)),
        )
        .child(
            when(move || !phone(), panel)
                .otherwise(move || when(move || busy(c), move || view().flex_1().child(pay::pay()))),
        )
}

/// The panel is the payment's.
fn busy(c: Cart) -> bool {
    c.paying() || c.done()
}

/// How the till is, and under it the bill, or the payment in its place: a card at the window's
/// side, with what is pressed most in its lower corner.
fn panel() -> impl IntoElement {
    let c = cart();
    let beside = computed(move || c.items_beside());
    view()
        .w(move || px(if window().width.0 < 1100.0 { 372.0 } else { 408.0 }))
        .flex_shrink(0.0)
        .px_3()
        .pb_3()
        .child(ui::bar(
            ui::row()
                .min_h(px(68.0))
                .gap_2()
                .child(status::pill())
                .child(when(move || c.till.sandbox(), practice::pill)),
        ))
        .child(
            ui::card()
                .flex_1()
                .min_h(px(0.0))
                .rounded(px(24.0))
                .overflow_hidden()
                .child(when(move || busy(c), pay::pay).otherwise(move || {
                    when(beside, || summary::summary(true)).otherwise(|| summary::summary(false))
                })),
        )
}

/// Where things come in: the search field, the items and the parked sales.
fn entry(beside: Memo<bool>) -> impl IntoElement {
    let c = cart();
    ui::bar(
        ui::row()
            .gap_2()
            .px_4()
            .min_h(px(68.0))
            .py_2()
            .role(AccessibilityRole::Group)
            .label(|| SharedString::from(t!("checkout.add_items")))
            .child(view().flex_1().min_w(px(0.0)).child(find::find()))
            .child(camera::selling_button())
            .child(way(
                icons::LAYOUT_GRID,
                move || {
                    if beside.get() {
                        t!("checkout.hide_items")
                    } else {
                        t!("checkout.quick_items")
                    }
                },
                "shift+f2",
                move || beside.get(),
                move || c.toggle_items(),
            ))
            .child(when(
                move || !phone(),
                move || {
                    way(
                        icons::SLIDERS,
                        || t!("layout.checkout_layout"),
                        "",
                        || true,
                        move || c.ask(Ask::Layout),
                    )
                },
            ))
            .child(
                when(
                    move || order::has_tables(c),
                    move || {
                        way(
                            icons::UTENSILS,
                            move || tables::how_many(c),
                            "shift+f5",
                            || false,
                            move || c.ask(Ask::Tables),
                        )
                    },
                )
                .otherwise(move || {
                    when(
                        move || c.parked() > 0,
                        move || {
                            way(
                                icons::CIRCLE_PAUSE,
                                move || t!("checkout.parked_n", n = c.parked()),
                                "shift+f5",
                                || false,
                                move || c.ask(Ask::Parked),
                            )
                        },
                    )
                }),
            )
            .child(when(move || phone() && c.till.sandbox(), practice::pill)),
    )
}

/// A button beside the search field; only its icon where the field needs the room, or where
/// `brief` says so.
fn way(
    src: ImageAsset,
    says: impl Fn() -> String + Copy + 'static,
    key: &'static str,
    brief: impl Fn() -> bool + Copy + 'static,
    act: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let c = cart();
    let off = move || busy(c);
    when(
        move || phone() || brief() || window().width.0 < 1200.0,
        move || {
            ui::tool_button(src, says, act)
                .disabled(off)
                .w(ui::tall_height)
                .min_h(ui::tall_height)
                .rounded(px(14.0))
                .bg(ui::card_colour)
        },
    )
    .otherwise(move || {
        ui::icon_button(Kind::Secondary, src, says, act)
            .disabled(off)
            .min_h(ui::tall_height)
            .rounded(px(14.0))
            .border_color(ui::card_colour)
            .children(ui::hint(key))
    })
}

/// What the checkout has to say, between the search field and the cart.
fn messages() -> impl IntoElement {
    let c = cart();
    view()
        .px_4()
        .child(when(
            move || c.needs_drawer(),
            move || {
                notice(Tone::Warning, icons::INBOX, move || {
                    t!("checkout.open_the_cash_drawer_before_selling")
                })
                .child(ui::button(
                    Kind::Secondary,
                    || t!("checkout.open_drawer_f10"),
                    move || c.till.go(Screen::Drawer),
                ))
            },
        ))
        .child(dynamic(move || {
            c.exchange().map(|e| untracked(|| exchange(c, &e)))
        }))
        .child(dynamic(move || c.message().map(|m| untracked(|| message(c, m)))))
}

fn notice(tone: Tone, mark: ImageAsset, says: impl IntoReactive<SharedString>) -> View {
    ui::row()
        .flex_wrap()
        .gap_2()
        .pl_4()
        .pr_2()
        .py_2()
        .mb_3()
        .min_h(px(56.0))
        .rounded(px(16.0))
        .bg(move || tone.soft())
        .role(if tone == Tone::Danger {
            AccessibilityRole::Alert
        } else {
            AccessibilityRole::Status
        })
        .accessibility_live_region(|| LiveRegion::Assertive)
        .child(ui::icon(mark, move || tone.ink()))
        .child(ui::body(says).flex_1().min_w(px(180.0)))
}

fn exchange(c: Cart, e: &Exchange) -> AnyElement {
    let credit = e.credit;
    notice(
        Tone::Neutral,
        icons::ARROW_RIGHT_LEFT,
        format!(
            "{} {} · {}",
            t!("checkout.items_from", items = e.items.clone()),
            e.receipt_number,
            t!(
                "checkout.credit_amount_towards_the_new_items",
                amount = c.till.money(credit)
            )
        ),
    )
    .child(ui::button(
        Kind::Ghost,
        || t!("checkout.cancel_exchange"),
        move || c.cancel_exchange(),
    ))
    .into_element()
}

fn message(c: Cart, m: Message) -> AnyElement {
    let (tone, says) = m.says();
    let close = move || ui::tool_button(icons::X, || t!("common.close"), move || c.hush());
    match m {
        Message::Info(_) => notice(tone, icons::INFO, says).child(close()),
        Message::Problem(e) => {
            let reference: String = {
                let id = e.correlation_id.as_str();
                id.get(id.len().saturating_sub(8)..).unwrap_or(id).to_owned()
            };
            notice(tone, icons::CIRCLE_ALERT, says)
                .child(ui::caption(move || format!("{} {reference}", t!("common.ref"))))
                .child(close())
        }
        Message::NotFound { code, .. } => {
            let (other, create) = (code.clone(), code.clone());
            // Digits are a barcode; anything else is a name somebody typed.
            let barcode = code.len() >= 6 && code.bytes().all(|b| b.is_ascii_digit());
            notice(tone, icons::PACKAGE_SEARCH, says)
                .child(if barcode {
                    ui::button(
                        Kind::Secondary,
                        || t!("checkout.it_belongs_to_a_product"),
                        move || {
                            batch(|| {
                                c.ask(Ask::Belongs(other.clone()));
                                c.hush();
                            });
                        },
                    )
                } else {
                    ui::button(
                        Kind::Secondary,
                        || t!("checkout.search_for_it"),
                        move || {
                            c.hush();
                            c.find(other.clone());
                        },
                    )
                })
                .child(ui::button(
                    Kind::Secondary,
                    move || {
                        if c.till.manages() {
                            t!("checkout.create_product")
                        } else {
                            t!("checkout.ask_a_manager")
                        }
                    },
                    move || create_product(c.till, create.clone()),
                ))
                .child(close())
        }
    }
    .into_element()
}

/// The product editor for a barcode nobody knows. A cashier needs a manager for it (E07-T04).
fn create_product(till: Till, barcode: String) {
    use crate::till::state::Return;
    use pos_domain::ApprovalScope;
    use pos_domain::access::Permission;
    let open = move |approval, barcode: String| {
        till.go(Screen::Editor {
            product: None,
            barcode: Some(barcode),
            approval,
            back: Return::Till,
        });
    };
    if untracked(|| till.manages()) {
        open(None, barcode);
        return;
    }
    let scope = ApprovalScope {
        permission: Permission::BarcodeCreateFromScan,
        entity_id: barcode.clone(),
        max_ppm: None,
    };
    till.request(scope, move |token| {
        if token.is_some() {
            open(token, barcode.clone());
        }
    });
}

/// The keys of the till itself. They are bound only while the till is what is open: under a
/// dialog Escape and the arrows are the dialog's, and elsewhere the other screen's.
pub fn bind_keys(c: Cart, waiting: impl Fn() -> bool + 'static) {
    let live = computed(move || c.till.at_till() && !waiting());
    effect(move || {
        if live.get() {
            untracked(|| bind_till_keys(c));
        }
    });
    // Whatever covered the cart, once it is gone the next scan is heard.
    let selling = computed(move || live.get() && !c.paying() && !c.done());
    effect(move || {
        if selling.get() {
            c.rest();
        }
    });
}

fn bind_till_keys(c: Cart) {
    let bind = |key: &str, options: KeyOptions, run: Box<dyn Fn()>| {
        on_key_with(key, options, move |_| run());
    };
    // While money is taken the cart stays as it is.
    let selling = move || untracked(|| !c.paying() && !c.done());
    let chosen = move || if selling() { untracked(|| c.chosen()) } else { None };
    let once = KeyOptions::default();
    let held = KeyOptions {
        repeat: true,
        ..KeyOptions::default()
    };
    let when_selling = move |run: fn(Cart)| -> Box<dyn Fn()> {
        Box::new(move || {
            if selling() {
                run(c);
            }
        })
    };
    // The same key does one thing to the sale and another to its payment, where the keyboard is
    // in the field for the cash.
    let or_pay = move |run: fn(Cart), way: PayWay| -> Box<dyn Fn()> {
        Box::new(move || {
            if selling() {
                run(c);
            } else if untracked(|| !c.done()) {
                c.pay_with(way);
            }
        })
    };
    let on_line = move |run: fn(Cart, CartLineId), way: PayWay| -> Box<dyn Fn()> {
        Box::new(move || {
            if let Some(id) = chosen() {
                run(c, id);
            } else if untracked(|| c.paying() && !c.done()) {
                c.pay_with(way);
            }
        })
    };
    let anywhere = KeyOptions {
        when: nsh_core::keymap::When::Always,
        ..KeyOptions::default()
    };
    bind("f2", anywhere, or_pay(|c| c.find(String::new()), PayWay::Cash));
    bind("shift+f2", once, when_selling(Cart::toggle_items));
    bind("f3", anywhere, on_line(Cart::edit_quantity, PayWay::Card));
    bind(
        "shift+f3",
        anywhere,
        on_line(Cart::weigh_again, PayWay::CardByHand),
    );
    bind("f4", anywhere, on_line(Cart::edit_discount, PayWay::Transfer));
    bind(
        "shift+f4",
        once,
        when_selling(|c| {
            if untracked(|| !c.empty()) {
                c.ask(Ask::Discount {
                    line: None,
                    ppm: None,
                });
            }
        }),
    );
    bind("f5", anywhere, or_pay(Cart::park, PayWay::Qr));
    bind("shift+f5", anywhere, or_pay(tables::or_parked, PayWay::Other));
    bind(
        "shift+f8",
        once,
        Box::new(move || {
            if let Some(id) = chosen() {
                c.ask(Ask::Price(id));
            }
        }),
    );
    bind("shift+f7", once, when_selling(Cart::toggle_wholesale));
    bind("mod+p", anywhere, Box::new(move || c.print()));
    bind("f9", once, when_selling(Cart::pay));
    bind("shift+f9", once, when_selling(Cart::send));
    bind(
        "mod+e",
        anywhere,
        Box::new(move || {
            if let Some(id) = chosen().filter(|_| untracked(|| order::takes(c))) {
                c.dish(id);
            }
        }),
    );
    bind(
        "delete",
        once,
        Box::new(move || {
            if let Some(id) = chosen() {
                c.remove(id);
            }
        }),
    );
    bind("up", held, when_selling(|c| c.move_choice(false)));
    bind("down", held, when_selling(|c| c.move_choice(true)));
    bind(
        "escape",
        KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..KeyOptions::default()
        },
        Box::new(move || c.escape()),
    );
}
