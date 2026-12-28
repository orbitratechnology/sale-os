//! Selling: scan or find, change, park, take the money. The cart and the total never leave the
//! screen; taking payment changes the panel beside them.

mod asks;
mod beep;
pub mod cart;
mod find;
mod lines;
mod parked;
mod pay;
mod practice;
mod shelf;
mod status;
mod summary;
mod terminal;
mod weigh;

use crate::till::camera;
use crate::till::shell::phone;
use crate::till::state::{Screen, Till};
use crate::ui::{self, Kind, Tone, icons};
use cart::{Ask, Cart, Message, cart};
use nsh_base::theme;
use nsh_core::{LiveRegion, prelude::*};

pub use asks::ask;
pub use cart::Exchange;

/// Checkout, which stays under the other screens.
pub fn checkout() -> impl IntoElement {
    let c = cart();
    // Items on the left and the bill on the right; without the items, the lines get their room.
    let beside = computed(move || c.items_beside() && !phone());
    // Once it is taken the items are back, for the next customer.
    let taking = computed(move || c.paying() && !c.done());
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(when(move || c.till.sandbox(), practice::banner))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_row()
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
                        .child(when(phone, summary::bar)),
                )
                .child(
                    when(move || !phone(), move || panel(beside))
                        .otherwise(move || when(move || busy(c), move || view().flex_1().child(pay::pay()))),
                ),
        )
        .child(when(|| !phone(), status::status))
}

/// The panel is the payment's.
fn busy(c: Cart) -> bool {
    c.paying() || c.done()
}

/// The bill, or the payment in its place.
fn panel(beside: Memo<bool>) -> impl IntoElement {
    let c = cart();
    view()
        .w(move || px(if beside.get() { 400.0 } else { 360.0 }))
        .flex_shrink(0.0)
        .border_l_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .child(
            when(move || busy(c), pay::pay).otherwise(move || {
                when(beside, || summary::summary(true)).otherwise(|| summary::summary(false))
            }),
        )
}

/// Where things come in: the search field, the items and the parked sales.
fn entry(beside: Memo<bool>) -> impl IntoElement {
    let c = cart();
    ui::bar(
        ui::row()
            .gap_2()
            .px_4()
            .py_3()
            .role(AccessibilityRole::Group)
            .label(|| SharedString::from(t!("checkout.add_items")))
            .child(view().flex_1().min_w(px(0.0)).child(find::find()))
            .child(camera::button())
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
                move || c.toggle_items(),
            ))
            .child(when(
                move || c.parked() > 0,
                move || {
                    way(
                        icons::CIRCLE_PAUSE,
                        move || t!("checkout.parked_n", n = c.parked()),
                        "shift+f5",
                        move || c.ask(Ask::Parked),
                    )
                },
            )),
    )
}

/// A button beside the search field; only its icon where the field needs the room.
fn way(
    src: ImageAsset,
    says: impl Fn() -> String + Copy + 'static,
    key: &'static str,
    act: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let c = cart();
    let off = move || busy(c);
    // Beside the items the field needs the room more than the words.
    when(
        move || phone() || (c.items_beside() && window().width.0 < 1500.0),
        move || {
            ui::tool_button(src, says, act)
                .disabled(off)
                .w(ui::tall_height())
                .min_h(ui::tall_height())
                .border_1()
                .border_color(move || theme().border)
        },
    )
    .otherwise(move || {
        ui::icon_button(Kind::Secondary, src, says, act)
            .disabled(off)
            .min_h(ui::tall_height())
            .children(ui::hint(key))
    })
}

/// What the checkout has to say, between the search field and the cart.
fn messages() -> impl IntoElement {
    let c = cart();
    view()
        .px_4()
        .gap_2()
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
        .pl_3()
        .pr_2()
        .py_2()
        .mb_2()
        .min_h(px(48.0))
        .rounded(px(8.0))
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
    let close = move || ui::tool_button(icons::X, || t!("common.close"), move || c.hush());
    match m {
        Message::Info(text) => notice(Tone::Neutral, icons::INFO, text).child(close()),
        Message::Problem(e) => {
            let reference: String = {
                let id = e.correlation_id.as_str();
                id.get(id.len().saturating_sub(8)..).unwrap_or(id).to_owned()
            };
            notice(Tone::Danger, icons::CIRCLE_ALERT, move || {
                crate::till::errors::describe(&e)
            })
            .child(ui::caption(move || format!("{} {reference}", t!("common.ref"))))
            .child(close())
        }
        Message::NotFound { code, hint } => {
            let (search, create) = (code.clone(), code.clone());
            let says = {
                let first = format!("{} {code}.", t!("checkout.no_product_with_code"));
                match hint {
                    Some(h) => format!("{first} {}", cart::scan_hint(&h)),
                    None => first,
                }
            };
            notice(Tone::Danger, icons::PACKAGE_SEARCH, says)
                .child(ui::button(
                    Kind::Secondary,
                    || t!("checkout.search_for_it"),
                    move || {
                        c.hush();
                        c.find(search.clone());
                    },
                ))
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
    bind("f2", once, when_selling(|c| c.find(String::new())));
    bind("shift+f2", once, when_selling(Cart::toggle_items));
    bind(
        "f3",
        once,
        Box::new(move || {
            if let Some(id) = chosen() {
                c.edit_quantity(id);
            }
        }),
    );
    bind(
        "shift+f3",
        once,
        Box::new(move || {
            if let Some(id) = chosen() {
                c.weigh_again(id);
            }
        }),
    );
    bind(
        "f4",
        once,
        Box::new(move || {
            if let Some(id) = chosen() {
                c.edit_discount(id);
            }
        }),
    );
    bind(
        "f5",
        once,
        when_selling(|c| {
            if untracked(|| !c.empty()) {
                c.ask(Ask::Park);
            }
        }),
    );
    bind("shift+f5", once, when_selling(|c| c.ask(Ask::Parked)));
    bind("f9", once, when_selling(Cart::pay));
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
