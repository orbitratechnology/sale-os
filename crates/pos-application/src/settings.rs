//! The typed settings registry (E04-T03, SET-004/005). Every business setting is declared
//! here once: its key, type, default, where it shows in the settings screen and what it
//! does. Setup writes the defaults, `SettingsService` validates every change against its
//! declaration, and `docs/settings.md` is generated from it (a test keeps it in step).

use crate::audit::{self, AuditEntry};
use crate::context::{AppError, CommandContext};
use crate::queries::QueryError;
use crate::records::SettingRecord;
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_domain::pricing::RateChange;
use pos_domain::{ErrorCode, Permission};
use serde_json::{Value, json};
use std::sync::Arc;

/// What values a setting takes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SettingKind {
    Bool,
    /// A whole number within bounds.
    Int {
        min: i64,
        max: i64,
    },
    /// A rate in parts per million (100000 = 10%).
    Ppm,
    /// One of these JSON values (strings or numbers).
    Choice(&'static [&'static str]),
    /// Up to `max_lines` lines of at most `max_chars` characters each.
    Lines {
        max_lines: usize,
        max_chars: usize,
    },
    /// The shop's payment QR code (`pos_domain::payment_qr`), or `null`.
    PaymentCode,
    /// Product ids, each once, in an order a manager chose.
    Products {
        max: usize,
    },
    /// A category's id, or `null`.
    Category,
    /// A colour: one of those the app offers by name, or `#rrggbb`.
    Colour,
    /// The rate of another setting from a day on (`pos_domain::pricing::RateChange`), or `null`.
    RateChange,
}

/// The rates that can be changed from a day on: the setting, and the one that holds the change.
const CHANGING: [(&str, &str); 2] = [
    ("charges.service_ppm", "charges.service_change"),
    ("charges.levy_ppm", "charges.levy_change"),
];

#[derive(Copy, Clone, Debug)]
pub struct SettingDef {
    pub key: &'static str,
    pub kind: SettingKind,
    /// The default, as JSON text.
    pub default: &'static str,
    /// The settings screen page.
    pub group: &'static str,
    pub label: &'static str,
    /// What it does, in plain words.
    pub help: &'static str,
}

/// The shop's payment QR code. Banks print these for everybody to see: nothing in it is secret, but
/// it can hold the shop's own number at a card scheme, which is as long as a customer's card number.
pub const PAYMENT_QR: &str = "payments.qr_code";

/// The quick items in the order they stand beside the bill (CAT-015). Nothing stored: by name.
pub const QUICK_ORDER: &str = "catalog.quick_order";

/// The category whose products go on other items: "extra cheese" (POS-023).
pub const EXTRAS_CATEGORY: &str = "orders.extras_category";

/// Whether the shop takes orders for tables and a kitchen: as `orders.mode` says, and by itself in
/// a restaurant and a cafe.
pub fn takes_orders(mode: &str, shop_kind: &str) -> bool {
    match mode {
        "on" => true,
        "off" => false,
        _ => matches!(shop_kind, "restaurant" | "cafe"),
    }
}

/// How a setting starts in a kind of shop, where that is not as everywhere. A meal and a haircut are
/// not counted in stock, and nobody orders a hundred of them.
pub fn starts_as(key: &str, shop_kind: &str) -> Option<Value> {
    let served = matches!(shop_kind, "restaurant" | "cafe" | "services");
    match key {
        "catalog.default_track_stock" if served => Some(Value::Bool(false)),
        "cart.ask_above_quantity" if served => Some(Value::from(30)),
        "cart.ask_above_quantity" if matches!(shop_kind, "fashion" | "beauty" | "electronics") => {
            Some(Value::from(20))
        }
        _ => None,
    }
}

/// The setting that says what kind of shop this is.
pub const SHOP_KIND: &str = "business.kind";
/// The shop's own colour.
pub const BRAND_COLOUR: &str = "brand.colour";
/// What the customer's screen says while nobody is served, and what it shows beside it.
pub const DISPLAY_GREETING: &str = "display.greeting";
pub const DISPLAY_IDLE: &str = "display.idle";

/// Every business setting. Order is the settings screen's order.
pub const REGISTRY: &[SettingDef] = &[
    SettingDef {
        key: SHOP_KIND,
        kind: SettingKind::Choice(&[
            "\"other\"",
            "\"cafe\"",
            "\"restaurant\"",
            "\"bakery\"",
            "\"grocery\"",
            "\"supermarket\"",
            "\"fashion\"",
            "\"beauty\"",
            "\"pharmacy\"",
            "\"electronics\"",
            "\"hardware\"",
            "\"books\"",
            "\"services\"",
        ]),
        default: "\"other\"",
        group: "Checkout",
        label: "What the shop sells",
        help: "How the checkout is laid out on every till that did not choose a layout of its own.",
    },
    SettingDef {
        key: BRAND_COLOUR,
        kind: SettingKind::Colour,
        default: "\"blue\"",
        group: "Branding",
        label: "The shop's colour",
        help: "What is pressed and what is chosen has it, on every till and on the customer's screen.",
    },
    SettingDef {
        key: DISPLAY_GREETING,
        kind: SettingKind::Lines {
            max_lines: 2,
            max_chars: 60,
        },
        default: "[]",
        group: "Branding",
        label: "Greeting on the customer's screen",
        help: "Shown while nobody is served, over the shop's name. Empty: a welcome in the till's language.",
    },
    SettingDef {
        key: DISPLAY_IDLE,
        kind: SettingKind::Choice(&["\"products\"", "\"pictures\"", "\"nothing\""]),
        default: "\"products\"",
        group: "Branding",
        label: "Beside the greeting",
        help: "Products with their prices pass by, or the shop's own pictures, or only the logo and the greeting.",
    },
    SettingDef {
        key: "cart.ask_above_quantity",
        kind: SettingKind::Int {
            min: 0,
            max: 1_000_000,
        },
        default: "100",
        group: "Checkout",
        label: "Ask when more than this many are typed",
        help: "The till asks whether a typed quantity above this is right, so that one zero too many is noticed. 0 never asks.",
    },
    SettingDef {
        key: "inventory.allow_negative",
        kind: SettingKind::Bool,
        default: "true",
        group: "Inventory",
        label: "Allow selling below zero stock",
        help: "On: sell anyway and flag the item for a stock check. Off: refuse the sale and list the items.",
    },
    SettingDef {
        key: "catalog.default_unit",
        kind: SettingKind::Choice(&[
            "\"ea\"", "\"kg\"", "\"g\"", "\"l\"", "\"ml\"", "\"m\"", "\"cm\"", "\"box\"", "\"pack\"",
        ]),
        default: "\"ea\"",
        group: "Products",
        label: "Unit for new products",
        help: "What a new product is sold by, in the product editor and for CSV rows without a unit.",
    },
    SettingDef {
        key: "catalog.default_track_stock",
        kind: SettingKind::Bool,
        default: "true",
        group: "Products",
        label: "Track stock for new products",
        help: "Off: new products are not stock-tracked unless you turn it on (editor) or the CSV says so.",
    },
    SettingDef {
        key: QUICK_ORDER,
        kind: SettingKind::Products { max: 2_000 },
        default: "[]",
        group: "Products",
        label: "Order of the quick items",
        help: "Kept by \"Arrange quick items\". A new quick item goes last, so the others stay where hands know them.",
    },
    SettingDef {
        key: PAYMENT_QR,
        kind: SettingKind::PaymentCode,
        default: "null",
        group: "Payments",
        label: "The shop's QR code for payments",
        help: "The code your bank gave you, such as LankaQR. At payment it is shown with the exact amount in it.",
    },
    SettingDef {
        key: "cash.require_session_for_sale",
        kind: SettingKind::Bool,
        default: "true",
        group: "Cash drawer",
        label: "Sales need an open drawer",
        help: "In live mode, a sale or a cash refund needs an open cash drawer session. Practice sales never do.",
    },
    SettingDef {
        key: "cash.blind_count",
        kind: SettingKind::Bool,
        default: "true",
        group: "Cash drawer",
        label: "Count without seeing what should be there",
        help: "On: nobody sees the expected cash until the drawer is closed. Off: managers and owners see it meanwhile.",
    },
    SettingDef {
        key: "cash.rounding_increment",
        kind: SettingKind::Choice(&["0", "5", "10", "25", "50", "100", "500", "1000"]),
        default: "0",
        group: "Cash drawer",
        label: "Round cash to the nearest",
        help: "In the smallest unit of the currency: 100 is a whole rupee. For sales and refunds paid all in cash. 0: no rounding.",
    },
    SettingDef {
        key: "drawer.open_on_cash_sale",
        kind: SettingKind::Bool,
        default: "true",
        group: "Cash drawer",
        label: "Open the drawer after a cash sale",
        help: "Sends the opening pulse through the receipt printer when cash is taken. Never for card-only sales.",
    },
    SettingDef {
        key: "discount.cashier_max_ppm",
        kind: SettingKind::Ppm,
        default: "100000",
        group: "Security",
        label: "Largest discount a cashier may give",
        help: "Above this, a cashier needs a manager's approval and a reason.",
    },
    SettingDef {
        key: "discount.below_cost_needs_manager",
        kind: SettingKind::Bool,
        default: "true",
        group: "Security",
        label: "Selling below cost needs a manager",
        help: "On: a cashier needs a manager for a discount that takes an item below what it cost. Off: only the limit above counts.",
    },
    SettingDef {
        key: "prices.wholesale_needs_manager",
        kind: SettingKind::Bool,
        default: "true",
        group: "Security",
        label: "Wholesale prices need a manager",
        help: "On: a cashier needs a manager's approval to sell at wholesale prices. Off: cashiers choose it on their own.",
    },
    SettingDef {
        key: "returns.cashier_requires_approval",
        kind: SettingKind::Bool,
        default: "true",
        group: "Security",
        label: "Cashier returns need a manager",
        help: "On: a cashier's return asks for a manager's PIN. Off: cashiers make returns on their own.",
    },
    SettingDef {
        key: "payments.cashier_external_tender",
        kind: SettingKind::Bool,
        default: "true",
        group: "Security",
        label: "Cashiers may record card and other external payments",
        help: "Off: only managers and owners can record a card, transfer or QR payment; cashiers take cash.",
    },
    SettingDef {
        key: "security.lock_timeout_secs",
        kind: SettingKind::Int { min: 0, max: 3600 },
        default: "300",
        group: "Security",
        label: "Lock the till after this many idle seconds",
        help: "0 never locks. The cart is kept for the next sign-in.",
    },
    SettingDef {
        key: "receipt.paper_width_mm",
        kind: SettingKind::Choice(&["58", "80"]),
        default: "80",
        group: "Receipts",
        label: "Paper width (mm)",
        help: "58 mm prints 32 characters a line, 80 mm prints 48.",
    },
    SettingDef {
        key: "receipt.auto_print",
        kind: SettingKind::Bool,
        default: "false",
        group: "Receipts",
        label: "Print the receipt after every sale",
        help: "Off: the cashier prints when asked.",
    },
    SettingDef {
        key: "receipt.names",
        kind: SettingKind::Choice(&["\"first\"", "\"both\"", "\"second\""]),
        default: "\"both\"",
        group: "Receipts",
        label: "Item names on receipts",
        help: "For products with a name in a second language: the first name, both, or the second name only.",
    },
    SettingDef {
        key: "receipt.header_lines",
        kind: SettingKind::Lines {
            max_lines: 5,
            max_chars: 48,
        },
        default: "[]",
        group: "Receipts",
        label: "Extra lines at the top of receipts",
        help: "Up to 5 lines, e.g. opening hours.",
    },
    SettingDef {
        key: "receipt.footer_lines",
        kind: SettingKind::Lines {
            max_lines: 5,
            max_chars: 48,
        },
        default: "[]",
        group: "Receipts",
        label: "Lines at the bottom of receipts",
        help: "Up to 5 lines, e.g. the returns policy.",
    },
    SettingDef {
        key: "scanner.variable_measure_rules",
        kind: SettingKind::Lines {
            max_lines: 10,
            max_chars: 64,
        },
        default: "[]",
        group: "Scanner",
        label: "Scale and price labels",
        help: "One rule per line: prefixes, layout, price|weight|count, decimals. E.g. `21 PPIIIIIVVVVVC price 2` or `2 PIIIIIXVVVVC price 2` (US). P prefix, I item, V value, X price check, C check digit.",
    },
    SettingDef {
        key: "scanner.suffix",
        kind: SettingKind::Choice(&["\"Enter\"", "\"Tab\"", "\"none\""]),
        default: "\"Enter\"",
        group: "Scanner",
        label: "Key the scanner sends after a code",
        help: "Match the scanner's setting. \"none\" ends a code by the pause after it.",
    },
    SettingDef {
        key: "scanner.max_key_gap_ms",
        kind: SettingKind::Int { min: 10, max: 100 },
        default: "35",
        group: "Scanner",
        label: "Fastest typing that counts as a scan (ms between keys)",
        help: "Raise it for slow wireless scanners; people type far slower than any scanner.",
    },
    SettingDef {
        key: "scanner.error_sound",
        kind: SettingKind::Bool,
        default: "true",
        group: "Scanner",
        label: "Beep when a code is not found or an action is refused",
        help: "A short low tone. The message is always shown on screen too.",
    },
    SettingDef {
        key: "tax.registered",
        kind: SettingKind::Bool,
        default: "true",
        group: "Taxes",
        label: "Registered for VAT",
        help: "Off: sales carry no tax and receipts show no tax and no tax number, whatever the rates below; no tax invoices. The rates are kept for when you register. Setup turns it off when no rates are entered.",
    },
    SettingDef {
        key: "charges.service_ppm",
        kind: SettingKind::Ppm,
        default: "0",
        group: "Taxes",
        label: "Service charge",
        help: "Added to every bill after its discounts and before tax. 0: none. It can be taken off a sale, such as for takeaway.",
    },
    SettingDef {
        key: "charges.service_change",
        kind: SettingKind::RateChange,
        default: "null",
        group: "Taxes",
        label: "Another service charge from a day on",
        help: "The rate above holds until the day before. Sales keep the rate they were made with.",
    },
    SettingDef {
        key: "charges.levy_ppm",
        kind: SettingKind::Ppm,
        default: "0",
        group: "Taxes",
        label: "SSCL or another levy on sales",
        help: "Added to every bill after the service charge and before VAT, on a line of its own. 0: none. Ask your accountant first.",
    },
    SettingDef {
        key: "charges.levy_change",
        kind: SettingKind::RateChange,
        default: "null",
        group: "Taxes",
        label: "Another rate of SSCL from a day on",
        help: "For a new rate that was announced: the one above holds until the day before. Sales keep the rate they were made with.",
    },
    SettingDef {
        key: "orders.mode",
        kind: SettingKind::Choice(&["\"auto\"", "\"on\"", "\"off\""]),
        default: "\"auto\"",
        group: "Orders",
        label: "Tables and orders",
        help: "Tables, takeaway, notes and extras on items, and tickets for the kitchen. auto: in a restaurant or a cafe.",
    },
    SettingDef {
        key: "orders.tables",
        kind: SettingKind::Lines {
            max_lines: 200,
            max_chars: pos_domain::order::MAX_TABLE_NAME,
        },
        default: "[\"1\",\"2\",\"3\",\"4\",\"5\",\"6\",\"7\",\"8\",\"9\",\"10\"]",
        group: "Orders",
        label: "Tables",
        help: "The tables, in the order they stand on the page: a number or a short name. Empty: orders are only numbered.",
    },
    SettingDef {
        key: "orders.notes",
        kind: SettingKind::Lines {
            max_lines: 30,
            max_chars: pos_domain::order::MAX_NOTE,
        },
        default: "[\"Less spicy\",\"Extra spicy\",\"No onion\",\"Less sugar\",\"No sugar\",\"No ice\"]",
        group: "Orders",
        label: "Notes to choose from",
        help: "Offered when a note is put on an item. Any other note can be typed.",
    },
    SettingDef {
        key: EXTRAS_CATEGORY,
        kind: SettingKind::Category,
        default: "null",
        group: "Orders",
        label: "Extras",
        help: "The category whose products can be put on another item, such as extra cheese. They have their own price, tax and stock.",
    },
    SettingDef {
        key: "orders.send_when_paid",
        kind: SettingKind::Bool,
        default: "true",
        group: "Orders",
        label: "Tell the kitchen when the bill is paid",
        help: "What was not sent before goes to the kitchen's printers when the bill is paid. Off: only what is sent by hand.",
    },
];

pub fn def(key: &str) -> Option<&'static SettingDef> {
    REGISTRY.iter().find(|d| d.key == key)
}

/// The defaults written at setup.
pub fn defaults() -> Vec<(&'static str, Value)> {
    REGISTRY
        .iter()
        .map(|d| {
            (
                d.key,
                serde_json::from_str(d.default).expect("registry defaults are valid JSON"),
            )
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SettingError {
    #[error("there is no setting {0:?}")]
    UnknownKey(String),
    #[error("{key} must be {expected}")]
    WrongType { key: &'static str, expected: String },
}

/// Checks `value` against the declaration of `key`.
pub fn validate(key: &str, value: &Value) -> Result<&'static SettingDef, SettingError> {
    let d = def(key).ok_or_else(|| SettingError::UnknownKey(key.to_owned()))?;
    let wrong = |expected: String| Err(SettingError::WrongType { key: d.key, expected });
    match d.kind {
        SettingKind::Bool => {
            if !value.is_boolean() {
                return wrong("true or false".into());
            }
        }
        SettingKind::Int { min, max } => match value.as_i64() {
            Some(n) if (min..=max).contains(&n) => {}
            _ => return wrong(format!("a whole number from {min} to {max}")),
        },
        SettingKind::Ppm => match value.as_u64() {
            Some(n) if n <= 1_000_000 => {}
            _ => return wrong("a rate from 0 to 1000000 ppm (0% to 100%)".into()),
        },
        SettingKind::Choice(options) => {
            if !options
                .iter()
                .any(|o| serde_json::from_str::<Value>(o).is_ok_and(|v| &v == value))
            {
                return wrong(format!("one of {}", options.join(", ")));
            }
        }
        SettingKind::Lines { max_lines, max_chars } => {
            let ok = value.as_array().is_some_and(|a| {
                a.len() <= max_lines
                    && a.iter().all(|l| {
                        l.as_str()
                            .is_some_and(|s| s.chars().count() <= max_chars && !s.contains(['\n', '\r']))
                    })
            });
            if !ok {
                return wrong(format!(
                    "up to {max_lines} lines of at most {max_chars} characters"
                ));
            }
        }
        SettingKind::Products { max } => {
            let ok = value.as_array().is_some_and(|a| {
                let ids: std::collections::BTreeSet<pos_domain::ProductId> = a
                    .iter()
                    .filter_map(|v| v.as_str().and_then(|s| s.parse().ok()))
                    .collect();
                a.len() <= max && ids.len() == a.len()
            });
            if !ok {
                return wrong(format!("up to {max} products, each once"));
            }
        }
        SettingKind::Colour => {
            let ok = value.as_str().is_some_and(|s| match s.strip_prefix('#') {
                Some(hex) => hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
                None => (1..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase()),
            });
            if !ok {
                return wrong("a colour's name or #rrggbb".into());
            }
        }
        SettingKind::RateChange => {
            if serde_json::from_value::<Option<RateChange>>(value.clone()).is_err() {
                return wrong("a rate and the day it begins, or nothing".into());
            }
        }
        SettingKind::Category => {
            let ok = value.is_null()
                || value
                    .as_str()
                    .is_some_and(|s| s.parse::<pos_domain::CategoryId>().is_ok());
            if !ok {
                return wrong("a category's id, or nothing".into());
            }
        }
        SettingKind::PaymentCode => {
            let ok = value.is_null()
                || value.as_str().is_some_and(|s| {
                    s.starts_with("000201") && s.len() <= 4 * pos_domain::payment_qr::MAX_CODE_LEN
                });
            if !ok {
                return wrong("a shop's payment QR code, or nothing".into());
            }
        }
    }
    if d.key == "scanner.variable_measure_rules" {
        let lines: Vec<String> = value
            .as_array()
            .map(|a| a.iter().filter_map(|l| l.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        if let Err(e) = pos_domain::catalog::variable_measure_rules(&lines) {
            return wrong(format!("valid label rules ({e})"));
        }
    }
    Ok(d)
}

impl pos_domain::HasErrorCode for SettingError {
    fn error_code(&self) -> ErrorCode {
        ErrorCode::ValidationFailed
    }
}

/// A setting as the settings screen shows it.
#[derive(Clone, Debug)]
pub struct SettingValue {
    pub def: &'static SettingDef,
    pub value: Value,
    /// For `baseVersion` on update; 0 if never stored.
    pub version: u64,
}

#[async_trait::async_trait]
pub trait SettingsQueries: Send + Sync {
    /// Every stored setting: `(key, value, version)`.
    async fn stored_settings(&self) -> Result<Vec<(String, Value, u64)>, QueryError>;
    /// The time zone whose days a rate begins on.
    async fn shop_zone(&self) -> Result<String, QueryError>;
}

pub struct SettingsService {
    pub store: Arc<dyn LocalStore>,
    pub settings: Arc<dyn SettingsQueries>,
}

/// What the till itself needs from the settings, for anyone signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preferences {
    /// [`SHOP_KIND`].
    pub shop_kind: String,
    pub scanner_suffix: String,
    pub scanner_max_key_gap_ms: u32,
    pub lock_timeout_secs: u32,
    /// E07-T04: a tone with a not-found or refusal message.
    pub error_sound: bool,
    /// [`PAYMENT_QR`].
    pub payment_qr: Option<String>,
    /// `cart.ask_above_quantity`; 0: never.
    pub ask_above_quantity: u32,
    /// Tables, takeaway, notes, extras and the kitchen (POS-021 to POS-025).
    pub orders: bool,
    pub tables: Vec<String>,
    pub notes: Vec<String>,
    pub extras_category: Option<pos_domain::CategoryId>,
}

impl SettingsService {
    /// Every registered setting with its current value (the default if never stored).
    pub async fn list(&self, ctx: &CommandContext) -> Result<Vec<SettingValue>, AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        let mut all = self.current().await?;
        for (rate, change) in self.begun(ctx, &all).await? {
            for s in &mut all {
                if s.def.key == change {
                    s.value = Value::Null;
                } else if s.def.key == rate.0 {
                    s.value = Value::from(rate.1);
                }
            }
        }
        Ok(all)
    }

    /// The changes whose day has come: the setting of the rate with what it is now, and the setting
    /// that said so. From then on the change is the rate.
    async fn begun(
        &self,
        ctx: &CommandContext,
        all: &[SettingValue],
    ) -> Result<Vec<((&'static str, u32), &'static str)>, AppError> {
        let zone = pos_domain::time::parse_time_zone(&self.settings.shop_zone().await?)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let today = pos_domain::time::business_date(ctx.now(), zone)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(CHANGING
            .into_iter()
            .filter_map(|(rate, change)| {
                let value = all.iter().find(|s| s.def.key == change)?.value.clone();
                let begun: RateChange = serde_json::from_value(value).ok()?;
                (begun.from <= today).then_some(((rate, begun.rate.ppm()), change))
            })
            .collect())
    }

    async fn current(&self) -> Result<Vec<SettingValue>, AppError> {
        let stored = self.settings.stored_settings().await?;
        Ok(REGISTRY
            .iter()
            .map(|d| {
                let found = stored.iter().find(|(k, _, _)| k == d.key);
                SettingValue {
                    def: d,
                    // A stored value that no longer validates (an old version) shows the default.
                    value: found
                        .filter(|(_, v, _)| validate(d.key, v).is_ok())
                        .map(|(_, v, _)| v.clone())
                        .unwrap_or_else(|| serde_json::from_str(d.default).expect("valid default")),
                    version: found.map_or(0, |(_, _, n)| *n),
                }
            })
            .collect())
    }

    /// Changes one setting. `base_version` is the version the owner saw (0 if never stored);
    /// a newer change in between gives `CONFLICT_VERSION`.
    pub async fn update(
        &self,
        ctx: &CommandContext,
        key: &str,
        value: Value,
        base_version: u64,
    ) -> Result<SettingValue, AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        let d = validate(key, &value)?;
        let all = self.current().await?;
        let before = all
            .iter()
            .find(|s| s.def.key == d.key)
            .map(|s| s.value.clone())
            .unwrap_or(Value::Null);
        // A change that has begun is the rate now: with a new rate it is over, and before another
        // change is planned it becomes the rate.
        let mut settled: Vec<(&'static str, Value)> = Vec::new();
        for ((rate, ppm), change) in self.begun(ctx, &all).await? {
            if d.key == rate {
                settled.push((change, Value::Null));
            } else if d.key == change {
                settled.push((rate, Value::from(ppm)));
            }
        }
        let ids = ctx.ids.as_ref();
        let record = SettingRecord {
            business_id: ctx.register.business_id,
            key: d.key.into(),
            value: value.clone(),
            version: base_version + 1,
            updated_at: ctx.now(),
        };
        let entry =
            AuditEntry::new(ids, audit::SETTINGS_UPDATED, "setting", d.key).with_metadata(match d.kind {
                // Who is paid changed; the codes themselves tell nobody anything.
                SettingKind::PaymentCode => json!({ "key": d.key, "set": !value.is_null() }),
                _ => json!({ "key": d.key, "from": before, "to": value }),
            });
        let mut set = WriteSet::builder(ctx.write_context())
            .outbox(OutboxDraft::setting_updated(ids, &record)?)
            .put_setting(record.clone(), (base_version > 0).then_some(base_version))
            .audit(entry);
        for (key, value) in settled {
            let version = all.iter().find(|s| s.def.key == key).map_or(0, |s| s.version);
            let other = SettingRecord {
                key: key.into(),
                value,
                version: version + 1,
                ..record.clone()
            };
            set = set
                .outbox(OutboxDraft::setting_updated(ids, &other)?)
                .put_setting(other, (version > 0).then_some(version));
        }
        let set = set.build()?;
        self.store.apply(set).await?;
        Ok(SettingValue {
            def: d,
            value,
            version: record.version,
        })
    }

    /// The till's own preferences (scanner, idle lock), for anyone signed in.
    pub async fn preferences(&self, ctx: &CommandContext) -> Result<Preferences, AppError> {
        ctx.actor()?;
        let all = self.current().await?;
        let get = |k: &str| {
            all.iter()
                .find(|s| s.def.key == k)
                .map(|s| s.value.clone())
                .unwrap_or(Value::Null)
        };
        Ok(Preferences {
            shop_kind: get(SHOP_KIND).as_str().unwrap_or("other").to_owned(),
            scanner_suffix: get("scanner.suffix").as_str().unwrap_or("Enter").to_owned(),
            scanner_max_key_gap_ms: get("scanner.max_key_gap_ms")
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(35),
            lock_timeout_secs: get("security.lock_timeout_secs")
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(300),
            error_sound: get("scanner.error_sound").as_bool().unwrap_or(true),
            payment_qr: get(PAYMENT_QR).as_str().map(str::to_owned),
            ask_above_quantity: get("cart.ask_above_quantity")
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(100),
            orders: takes_orders(
                get("orders.mode").as_str().unwrap_or_default(),
                get(SHOP_KIND).as_str().unwrap_or_default(),
            ),
            tables: lines(&get("orders.tables")),
            notes: lines(&get("orders.notes")),
            extras_category: get(EXTRAS_CATEGORY).as_str().and_then(|s| s.parse().ok()),
        })
    }
}

fn lines(value: &Value) -> Vec<String> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(|l| l.as_str().map(|s| s.trim().to_owned()))
        .filter(|l| !l.is_empty())
        .collect()
}

/// `docs/settings.md`, generated from the registry.
pub fn settings_doc() -> String {
    let mut out = String::from(
        "# Settings\n\n<!-- GENERATED from crates/pos-application/src/settings.rs (REGISTRY). Do not edit:\n     run `UPDATE_GOLDEN=1 cargo test -p pos-application settings_doc` after changing the registry. -->\n\nEvery business setting, its type and default. Owners change them in Settings (E04-T03);\neach change is one transaction with an audit row (`settings.updated`) and a `setting.updated`\noutbox event, and is refused with `CONFLICT_VERSION` if someone changed it meanwhile.\n",
    );
    let mut group = "";
    for d in REGISTRY {
        if d.group != group {
            group = d.group;
            out.push_str(&format!(
                "\n## {group}\n\n| Key | Type | Default | What it does |\n|---|---|---|---|\n"
            ));
        }
        let kind = match d.kind {
            SettingKind::Bool => "true / false".to_owned(),
            SettingKind::Int { min, max } => format!("whole number {min}–{max}"),
            SettingKind::Ppm => "rate (ppm)".to_owned(),
            SettingKind::Choice(o) => format!("one of {}", o.join(", ")),
            SettingKind::PaymentCode => "payment QR code, or null".to_owned(),
            SettingKind::Products { max } => format!("up to {max} product ids"),
            SettingKind::Category => "category id, or null".to_owned(),
            SettingKind::Colour => "a colour's name, or `#rrggbb`".to_owned(),
            SettingKind::RateChange => "rate (ppm) and the day it begins, or null".to_owned(),
            SettingKind::Lines { max_lines, max_chars } => {
                format!("up to {max_lines} lines × {max_chars} chars")
            }
        };
        out.push_str(&format!(
            "| `{}` | {} | `{}` | **{}.** {} |\n",
            d.key, kind, d.default, d.label, d.help
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_validates_and_keys_are_unique() {
        for d in REGISTRY {
            let v: Value = serde_json::from_str(d.default).unwrap();
            assert!(validate(d.key, &v).is_ok(), "{} default", d.key);
            assert_eq!(
                REGISTRY.iter().filter(|x| x.key == d.key).count(),
                1,
                "{} twice",
                d.key
            );
        }
    }

    #[test]
    fn unknown_keys_and_wrong_types_are_refused() {
        assert!(matches!(
            validate("nope", &json!(true)),
            Err(SettingError::UnknownKey(_))
        ));
        for (key, bad) in [
            ("inventory.allow_negative", json!("true")),
            ("security.lock_timeout_secs", json!(-1)),
            ("security.lock_timeout_secs", json!(3601)),
            ("security.lock_timeout_secs", json!(1.5)),
            ("discount.cashier_max_ppm", json!(1_000_001)),
            ("receipt.paper_width_mm", json!(70)),
            ("receipt.paper_width_mm", json!("58")),
            ("scanner.suffix", json!("Space")),
            ("receipt.footer_lines", json!(["a", "b", "c", "d", "e", "f"])),
            ("receipt.footer_lines", json!(["x".repeat(49)])),
            ("receipt.footer_lines", json!(["two\nlines"])),
        ] {
            assert!(
                matches!(validate(key, &bad), Err(SettingError::WrongType { .. })),
                "{key} = {bad}"
            );
        }
        for (key, good) in [
            ("security.lock_timeout_secs", json!(0)),
            ("receipt.paper_width_mm", json!(58)),
            ("scanner.suffix", json!("none")),
            ("receipt.footer_lines", json!(["No refunds without a receipt"])),
        ] {
            assert!(validate(key, &good).is_ok(), "{key} = {good}");
        }
    }

    #[test]
    fn settings_doc() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/settings.md");
        let doc = super::settings_doc();
        if std::env::var("UPDATE_GOLDEN").is_ok() {
            std::fs::write(&path, &doc).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap_or_default(),
            doc,
            "docs/settings.md is stale: UPDATE_GOLDEN=1"
        );
    }
}
