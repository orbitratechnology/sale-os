//! What the palette offers: the sale, the screens, the pages of the settings and this till.

use super::commands::Command;
use crate::till::checkout::cart::{Ask, Cart};
use crate::till::native::{back_up, native};
use crate::till::settings::Place;
use crate::till::state::{Return, Screen, Till};
use crate::ui::{self, Action, icons};
use nsh_core::prelude::*;
use std::rc::Rc;

pub const KEY: &str = "mod+k";

/// Binds the palette's key and shows it while `open`.
pub fn find(
    cart: Cart,
    open: Signal<bool>,
    keys: Signal<bool>,
    waiting: impl Fn() -> bool + 'static,
) -> impl IntoElement {
    let always = KeyOptions {
        when: nsh_core::keymap::When::Always,
        ..KeyOptions::default()
    };
    on_key_with(KEY, always, move |_| {
        if !untracked(&waiting) {
            open.set(true);
        }
    });
    when(open, move || {
        ui::palette(
            || t!("shell.commands"),
            || t!("shell.what_do_you_want_to_do"),
            || t!("shell.no_command_matches"),
            untracked(|| actions(cart, keys)),
            move || open.set(false),
        )
    })
}

fn actions(cart: Cart, keys: Signal<bool>) -> Vec<Action> {
    let store = cart.till;
    let mut all = sale(cart);
    all.extend(Command::ALL.into_iter().filter(|c| c.offered(store)).map(|c| {
        Action {
            group: if c == Command::Lock {
                t!("settings.this_till")
            } else {
                t!("shell.go_to")
            },
            name: c.name(),
            // The English name, for whoever learnt the till in English.
            also: format!("{c:?}"),
            icon: c.icon(),
            key: c.key(),
            run: Rc::new(move || c.run(store)),
        }
    }));
    all.push(Action {
        group: t!("settings.this_till"),
        name: t!("trouble.something_does_not_work"),
        also: "help printer drawer scanner scale card trouble".to_owned(),
        icon: icons::LIFE_BUOY,
        key: None,
        run: Rc::new(move || cart.ask(Ask::Trouble)),
    });
    if untracked(|| store.manages()) {
        all.push(Action {
            group: t!("common.products"),
            name: t!("checkout.arrange_quick_items"),
            also: "arrange order quick items favourites sort".to_owned(),
            icon: icons::STAR,
            key: None,
            run: Rc::new(move || {
                store.go(Screen::Till);
                cart.ask(Ask::Arrange);
            }),
        });
    }
    all.push(Action {
        group: t!("common.products"),
        name: t!("labels.price_labels"),
        also: "price labels stickers barcode print shelf".to_owned(),
        icon: icons::TAG,
        key: None,
        run: Rc::new(move || {
            store.go(Screen::Labels {
                of: Vec::new(),
                back: Return::Till,
            });
        }),
    });
    all.extend(this_till(store));
    all.push(Action {
        group: t!("settings.this_till"),
        name: t!("shell.keys"),
        also: "keyboard shortcuts help".to_owned(),
        icon: icons::LIFE_BUOY,
        key: Some(super::keys::KEY),
        run: Rc::new(move || keys.set(true)),
    });
    if Command::Settings.offered(store) {
        all.extend(Place::all().filter(|p| p.offered(store)).map(|p| Action {
            group: t!("common.settings"),
            name: p.name(),
            also: p.tag().to_owned(),
            icon: p.icon(),
            key: None,
            run: Rc::new(move || {
                store.go(Screen::Settings {
                    group: Some(p.tag().to_owned()),
                });
            }),
        }));
    }
    all
}

/// What can be done to the sale. Nothing while money is taken: the cart stays as it is.
fn sale(cart: Cart) -> Vec<Action> {
    if cart.paying() || cart.done() {
        return Vec::new();
    }
    let at = |name: String, also: &str, icon: ImageAsset, key: Option<&'static str>, run: fn(Cart)| Action {
        group: t!("checkout.this_sale"),
        name,
        also: also.to_owned(),
        icon,
        key,
        run: Rc::new(move || {
            cart.till.go(Screen::Till);
            // Not when something unsaved keeps the screen that is open.
            if untracked(|| cart.till.at_till()) {
                run(cart);
            }
        }),
    };
    let mut all = Vec::new();
    if !cart.empty() {
        all.push(at(
            t!("checkout.pay"),
            "pay",
            icons::BANKNOTE,
            Some("f9"),
            Cart::pay,
        ));
        all.push(at(
            t!("shell.discount_on_the_sale"),
            "discount",
            icons::BADGE_PERCENT,
            Some("shift+f4"),
            |c| {
                c.ask(Ask::Discount {
                    line: None,
                    ppm: None,
                });
            },
        ));
        all.push(at(
            t!("checkout.park"),
            "park hold",
            icons::CIRCLE_PAUSE,
            Some("f5"),
            Cart::park,
        ));
    }
    all.push(at(
        t!("checkout.print_the_last_receipt"),
        "print receipt",
        icons::PRINTER,
        Some("mod+p"),
        Cart::print,
    ));
    all.push(at(
        t!("shell.search_products"),
        "find search",
        icons::SEARCH,
        Some("f2"),
        |c| c.find(String::new()),
    ));
    all.push(at(
        t!("checkout.quick_items"),
        "quick",
        icons::LAYOUT_GRID,
        Some("shift+f2"),
        |c| c.ask(Ask::Quick),
    ));
    all.push(at(
        t!("checkout.parked_carts"),
        "parked resume",
        icons::HISTORY,
        Some("shift+f5"),
        |c| c.ask(Ask::Parked),
    ));
    all.push(at(
        t!("checkout.open_drawer_no_sale"),
        "no sale open drawer",
        icons::LOCK_OPEN,
        None,
        |c| c.ask(Ask::NoSale),
    ));
    if !cart.empty() {
        all.push(at(
            t!("checkout.clear_cart"),
            "clear",
            icons::TRASH_2,
            None,
            |c| {
                c.ask(Ask::Clear);
            },
        ));
        all.push(at(t!("checkout.void_sale"), "void", icons::BAN, None, |c| {
            c.ask(Ask::Void);
        }));
    }
    all
}

fn this_till(store: Till) -> Vec<Action> {
    let at = |name: String, also: &str, icon: ImageAsset, run: Rc<dyn Fn()>| Action {
        group: t!("settings.this_till"),
        name,
        also: also.to_owned(),
        icon,
        key: None,
        run,
    };
    let mut all = Vec::new();
    if store.owns() {
        all.push(at(
            t!("native.back_up_now"),
            "backup",
            icons::DATABASE,
            Rc::new(move || back_up(store)),
        ));
    }
    if Command::Reports.offered(store) && os().is_desktop() {
        let native = native();
        all.push(at(
            t!("shell.reports_in_a_window"),
            "reports window",
            icons::EXTERNAL_LINK,
            Rc::new(move || native.show_reports()),
        ));
    }
    all.push(at(
        t!("checkout.save_diagnostics"),
        "diagnostics help support",
        icons::LIFE_BUOY,
        Rc::new(move || store.save_diagnostics()),
    ));
    all
}
