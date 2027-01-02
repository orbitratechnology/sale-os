//! Settings: how the shop sells, who works in it, and this till's own set-up. Owners see all of
//! it, managers what the day needs.

mod about;
mod backups;
mod branding;
mod business;
mod categories;
mod cloud;
mod device;
mod devices;
mod export;
mod general;
mod owners_key;
mod payments;
mod selling;
mod setup_file;
mod staff;
mod taxes;
mod tills;
mod your_data;

use super::errors::describe;
use super::shell::phone;
use super::state::{Till, till};
use crate::till::shell::Command;
use crate::ui::{self, Tone, icons};
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;
use pos_runtime::{ApiError, AppServices};
use std::sync::Arc;

/// A page of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Business,
    Branding,
    Staff,
    Taxes,
    Checkout,
    Products,
    Drawer,
    Receipts,
    Security,
    Devices,
    Scanner,
    Device,
    Backups,
    Data,
    Tills,
    Cloud,
    About,
}

/// The pages as they are listed: the shop, how it sells, this till.
const SHOP: [Place; 4] = [Place::Business, Place::Branding, Place::Staff, Place::Taxes];
const SELLING: [Place; 5] = [
    Place::Checkout,
    Place::Products,
    Place::Drawer,
    Place::Receipts,
    Place::Security,
];
const TILL: [Place; 8] = [
    Place::Devices,
    Place::Scanner,
    Place::Device,
    Place::Backups,
    Place::Data,
    Place::Tills,
    Place::Cloud,
    Place::About,
];

impl Place {
    /// How [`Screen::Settings`] names it.
    pub fn tag(self) -> &'static str {
        match self {
            Place::Business => "business",
            Place::Branding => "branding",
            Place::Staff => "staff",
            Place::Taxes => "taxes",
            Place::Checkout => "checkout",
            Place::Products => "products",
            Place::Drawer => "drawer",
            Place::Receipts => "receipts",
            Place::Security => "security",
            Place::Devices => "devices",
            Place::Scanner => "scanner",
            Place::Device => "device",
            Place::Backups => "backups",
            Place::Data => "data",
            Place::Tills => "tills",
            Place::Cloud => "cloud",
            Place::About => "about",
        }
    }

    pub fn all() -> impl Iterator<Item = Place> {
        SHOP.into_iter().chain(SELLING).chain(TILL)
    }

    fn named(tag: &str) -> Option<Place> {
        Self::all().find(|p| p.tag() == tag)
    }

    pub fn name(self) -> String {
        match self {
            Place::Business => t!("common.business"),
            Place::Branding => t!("branding.branding"),
            Place::Staff => t!("common.staff"),
            Place::Taxes => t!("settings.taxes"),
            Place::Checkout => t!("settings.checkout"),
            Place::Products => t!("settings.products_and_stock"),
            Place::Drawer => t!("common.cash_drawer"),
            Place::Receipts => t!("settings.receipts"),
            Place::Security => t!("settings.security"),
            Place::Devices => t!("settings.devices"),
            Place::Scanner => t!("settings.scanner"),
            Place::Device => t!("settings.this_device"),
            Place::Backups => t!("settings.backups"),
            Place::Data => t!("data.your_data"),
            Place::Tills => t!("tills.several_tills"),
            Place::Cloud => t!("common.cloud"),
            Place::About => t!("settings.about"),
        }
    }

    fn help(self) -> String {
        match self {
            Place::Business => t!("settings.your_shops_details_printed_on_receipts"),
            Place::Branding => t!("branding.help"),
            Place::Staff => t!("settings.who_can_sign_in_to_this"),
            Place::Taxes => t!("settings.tax_rates_and_the_tax_categories"),
            Place::Checkout => t!("settings.how_the_checkout_is_laid_out"),
            Place::Products => t!("settings.starting_values_and_what_happens_when"),
            Place::Drawer => t!("settings.when_the_cash_drawer_must_be"),
            Place::Receipts => t!("settings.paper_size_and_the_extra_lines"),
            Place::Security => t!("settings.what_cashiers_may_do_on_their"),
            Place::Devices => t!("settings.the_receipt_printer_cash_drawer_scanners"),
            Place::Scanner => t!("settings.how_the_till_recognises_your_barcode"),
            Place::Device => t!("settings.how_sale_os_looks_and_tells"),
            Place::Backups => t!("settings.automatic_copies_of_this_tills_data"),
            Place::Data => t!("data.where_it_is_and_who_can_read_it"),
            Place::Tills => t!("tills.help"),
            Place::Cloud => t!("settings.link_this_till_to_your_online"),
            Place::About => t!("settings.the_version_and_a_report_for"),
        }
    }

    /// A quiet colour per group.
    fn tint(self) -> Tint {
        if SHOP.contains(&self) {
            Tint::Amber
        } else if SELLING.contains(&self) {
            Tint::Blue
        } else {
            Tint::Slate
        }
    }

    pub fn icon(self) -> ImageAsset {
        match self {
            Place::Business => icons::STORE,
            Place::Branding => icons::PALETTE,
            Place::Staff => icons::USERS,
            Place::Taxes => icons::PERCENT,
            Place::Checkout => icons::SHOPPING_CART,
            Place::Products => icons::PACKAGE,
            Place::Drawer => icons::INBOX,
            Place::Receipts => icons::RECEIPT,
            Place::Security => icons::SHIELD_CHECK,
            Place::Devices => icons::PRINTER,
            Place::Scanner => icons::SCAN_BARCODE,
            Place::Device => icons::MONITOR,
            Place::Backups => icons::DATABASE,
            Place::Data => icons::LOCK,
            Place::Tills => icons::MONITOR_SMARTPHONE,
            Place::Cloud => icons::CLOUD,
            Place::About => icons::INFO,
        }
    }

    /// Whether this person may change what is on it. The runtime decides again.
    pub fn offered(self, store: Till) -> bool {
        store.owns()
            || matches!(
                self,
                Place::Checkout | Place::Devices | Place::Device | Place::About
            )
    }
}

/// One page at work: what it asks of the runtime goes on when the dialog that asked closes.
#[derive(Clone, Copy)]
pub(super) struct Desk {
    pub till: Till,
    owner: Owner,
    pub busy: Signal<bool>,
    /// What went wrong, said at the top of the page or the dialog.
    pub problem: Signal<Option<String>>,
}

impl Desk {
    pub fn new() -> Self {
        Self {
            till: till(),
            owner: Owner::current(),
            busy: signal(false),
            problem: signal(None),
        }
    }

    /// Asks the runtime, one thing at a time; `then` hears the answer.
    pub fn run<T, F>(
        self,
        ask: impl FnOnce(Arc<AppServices>) -> F + 'static,
        then: impl FnOnce(Result<T, ApiError>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        if self.busy.get_untracked() {
            return;
        }
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
        });
        self.start(async move {
            let answer = self.till.ask(ask).await;
            self.busy.set(false);
            then(answer);
        });
    }

    /// Goes on when the dialog that started it closes.
    pub fn start(self, work: impl Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(work);
        });
    }

    pub fn failed(self, e: &ApiError) {
        self.problem.set(Some(describe(e)));
    }

    /// The page's problem, where there is one.
    pub fn trouble(self) -> impl IntoElement {
        dynamic(move || {
            self.problem
                .get()
                .map(|p| ui::banner(Tone::Danger, p).into_element())
        })
    }
}

/// The field of an error that the person can put right.
fn fault(e: &ApiError) -> (Option<&str>, Option<&str>) {
    let d = e.details.as_ref();
    (
        d.and_then(|d| d.field.as_deref()),
        d.and_then(|d| d.value.as_deref()),
    )
}

pub fn settings(at: Option<&str>) -> impl IntoElement {
    let store = till();
    let chosen = signal(at.and_then(Place::named).filter(|p| p.offered(store)));
    // Beside the list one page is always open; on a phone the list comes first.
    let open = computed(move || {
        chosen.get().or_else(|| {
            (!phone())
                .then(|| Place::all().find(|p| p.offered(store)))
                .flatten()
        })
    });
    store.on_page(move |page| {
        if let Some(page) = Place::named(page).filter(|p| p.offered(store)) {
            chosen.set(Some(page));
        }
    });
    store.on_back(move || {
        let inside = phone() && chosen.get_untracked().is_some();
        if inside {
            chosen.set(None);
        }
        inside
    });
    // Kept above the pages, so that what was typed is there after a look at another one.
    let business = store.owns().then(business::Business::new);
    if let Some(b) = business {
        store.guard(move || b.changed());
    }
    let body = move || {
        dynamic(move || {
            let place = open.get()?;
            Some(
                untracked(|| {
                    ui::scroller()
                        .flex_1()
                        .keyboard_taps(KeyboardTaps::Handled)
                        .child(sheet(place, business))
                })
                .into_element(),
            )
        })
    };
    view()
        .flex_1()
        .min_h(px(0.0))
        .child(when(
            move || phone() && open.get().is_some(),
            move || {
                ui::page_under(
                    move || open.get().map(Place::name).unwrap_or_default(),
                    || t!("common.settings"),
                    move || chosen.set(None),
                    view(),
                    body(),
                )
            },
        ))
        .child(when(
            move || phone() && open.get().is_none(),
            move || {
                ui::page(
                    Command::Settings.mark(),
                    || t!("common.settings"),
                    view(),
                    ui::scroller().flex_1().child(list(chosen, open)),
                )
            },
        ))
        .child(when(
            || !phone(),
            move || {
                ui::page(
                    Command::Settings.mark(),
                    || t!("common.settings"),
                    view(),
                    view()
                        .flex_1()
                        .min_h(px(0.0))
                        .flex_row()
                        .child(
                            ui::scroller()
                                .w(px(272.0))
                                .flex_shrink(0.0)
                                .child(list(chosen, open)),
                        )
                        .child(view().flex_1().min_w(px(0.0)).child(body())),
                )
            },
        ))
}

fn list(chosen: Signal<Option<Place>>, open: Memo<Option<Place>>) -> impl IntoElement {
    let store = till();
    let roam = ui::Roam::new();
    let group = move |name: fn() -> String, places: &'static [Place]| {
        when(
            move || places.iter().any(|p| p.offered(store)),
            move || {
                view()
                    .gap(px(2.0))
                    .child(ui::caption(name).px_3().pb_1())
                    .children(places.iter().map(|p| {
                        let p = *p;
                        when(
                            move || p.offered(store),
                            move || {
                                let on = computed(move || open.get() == Some(p));
                                roam.item(
                                    ui::nav_item(
                                        p.icon(),
                                        move || p.name(),
                                        on,
                                        None,
                                        move || chosen.set(Some(p)),
                                    ),
                                    move || on.get(),
                                )
                            },
                        )
                    }))
            },
        )
    };
    roam.area(view())
        .role(AccessibilityRole::Navigation)
        .label(|| SharedString::from(t!("settings.settings_pages")))
        .pl(ui::edge)
        .pb(ui::edge)
        .style_when(phone, |s| s.pr(ui::edge))
        .child(
            ui::card()
                .px_2()
                .py_4()
                .gap_5()
                .child(group(|| t!("settings.the_shop"), &SHOP))
                .child(group(|| t!("settings.selling"), &SELLING))
                .child(group(|| t!("settings.this_till"), &TILL)),
        )
}

/// One page: what it is for, then its parts.
fn sheet(place: Place, business: Option<business::Business>) -> View {
    let what = match (place, business) {
        (Place::Business, Some(b)) => business::form(b).into_element(),
        (Place::Branding, Some(b)) => branding::branding(b).into_element(),
        (Place::Business | Place::Branding, None) => view().into_element(),
        (Place::Staff, _) => staff::staff().into_element(),
        (Place::Taxes, _) => taxes::taxes().into_element(),
        (Place::Checkout, _) => selling::selling().into_element(),
        (Place::Products, _) => general::group(&["Products", "Inventory"]).into_element(),
        (Place::Drawer, _) => general::group(&["Cash drawer"]).into_element(),
        (Place::Receipts, _) => general::group(&["Receipts"]).into_element(),
        (Place::Security, _) => general::group(&["Security"]).into_element(),
        (Place::Scanner, _) => general::group(&["Scanner"]).into_element(),
        (Place::Devices, _) => devices::devices().into_element(),
        (Place::Device, _) => device::device().into_element(),
        (Place::Backups, _) => backups::backups().into_element(),
        (Place::Data, _) => your_data::your_data().into_element(),
        (Place::Tills, _) => tills::tills().into_element(),
        (Place::Cloud, _) => cloud::cloud().into_element(),
        (Place::About, _) => about::about().into_element(),
    };
    view()
        .w_full()
        .max_w(px(820.0))
        .px(ui::edge)
        .pb(ui::edge)
        .gap_5()
        .child(
            view()
                .gap_2()
                .child(when(
                    || !phone(),
                    move || ui::marked(place.icon(), place.tint(), ui::heading(move || place.name())),
                ))
                .child(ui::muted(move || place.help())),
        )
        .child(what)
}
