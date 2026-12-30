//! What the cloud answers, as far as the owner's screens read it. Fields they do not use are
//! left out, so the cloud can add to an answer without breaking them.

use pos_domain::Secret;
use pos_domain::catalog::{Chosen, Glyph, Look, ProductType, Tint};
use serde::{Deserialize, Deserializer};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub account_id: Uuid,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedIn {
    pub user_access_token: Secret<String>,
    /// Seconds.
    pub expires_in: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Active,
    Suspended,
    /// Waiting for its data to be removed; the owner can still keep it.
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Business {
    pub business_id: Uuid,
    pub name: String,
    pub timezone: String,
    pub currency_code: String,
    pub currency_exponent: u8,
    pub status: Status,
    /// RFC 3339.
    pub deletion_due_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub device_id: Uuid,
    pub business_id: Uuid,
    pub register_code: String,
    pub register_name: String,
    pub app_version: String,
    /// `windows`, `linux`, …
    pub os_info: Option<String>,
    /// `active` or `revoked`.
    pub status: String,
    /// RFC 3339, as the next two.
    pub registered_at: String,
    pub last_seen_at: Option<String>,
    pub revoked_at: Option<String>,
}

impl Device {
    pub fn linked(&self) -> bool {
        self.status == "active"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProductPage {
    #[serde(deserialize_with = "products")]
    pub items: Vec<Product>,
    /// Across all pages.
    pub total: u32,
}

/// Each item is a product's snapshot with its id and version around it.
fn products<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Product>, D::Error> {
    #[derive(Deserialize)]
    struct Saved {
        product: Product,
    }
    Ok(Vec::<Saved>::deserialize(d)?
        .into_iter()
        .map(|s| s.product)
        .collect())
}

/// The parts of `product.upserted` that are shown.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    pub id: Uuid,
    pub name: String,
    pub archived: bool,
    #[serde(default)]
    pub product_type: String,
    /// The icon and the colour chosen for it, as `pos_domain::catalog` codes them. A register
    /// may be newer than this and know more of them.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub colour: Option<String>,
    pub variants: Vec<Variant>,
}

impl Product {
    /// How it is shown. Photos stay on the registers.
    pub fn look(&self) -> Look {
        let chosen = Chosen {
            icon: self.icon.as_deref().and_then(Glyph::from_code),
            colour: self.colour.as_deref().and_then(Tint::from_code),
        };
        let kind = ProductType::from_code(&self.product_type).unwrap_or(ProductType::Stock);
        Look::of(&self.name, kind, chosen, &[])
    }
}

/// Items with less than nothing in stock.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BelowZero {
    pub items: Vec<BelowZeroItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BelowZeroItem {
    pub variant_id: Uuid,
    /// Thousandths, below zero.
    pub on_hand_milli: i64,
    /// Absent while the product has not arrived.
    pub product: Option<Product>,
    /// When it last went below zero, RFC 3339, and at which register.
    pub since: Option<String>,
    pub register_code: Option<String>,
}

impl BelowZeroItem {
    /// The product with its variant's options: "T-shirt Red / M".
    pub fn name(&self) -> String {
        let Some(p) = &self.product else {
            return String::new();
        };
        let options = p
            .variants
            .iter()
            .find(|v| v.id == Some(self.variant_id))
            .map(|v| v.options.values().cloned().collect::<Vec<_>>().join(" / "))
            .unwrap_or_default();
        format!("{} {options}", p.name).trim_end().to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Variant {
    #[serde(default)]
    pub id: Option<Uuid>,
    #[serde(default)]
    pub options: std::collections::BTreeMap<String, String>,
    pub sku: Option<String>,
    /// Minor units.
    pub price: i64,
    #[serde(default)]
    pub archived: bool,
}
