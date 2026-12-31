//! A product while it is edited: texts as typed, until they are saved.

use crate::till::money;
use nsh_core::prelude::*;
use pos_domain::catalog::{BarcodeQualifier, Chosen, ProductType, Unit};
use pos_domain::{CategoryId, ErrorCode, Money, ProductId, Quantity, TaxCategoryId, VariantId};
use pos_runtime::ApiError;
use pos_runtime::dto::{BarcodeInputDto, ProductDto, ProductInputDto, VariantInputDto};
use std::collections::BTreeMap;

/// A choice that makes variants, such as size, with its values separated by commas.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Axis {
    pub name: String,
    pub values: String,
}

impl Axis {
    fn list(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for v in self.values.split(',').map(str::trim).filter(|v| !v.is_empty()) {
            if !out.iter().any(|o| o == v) {
                out.push(v.to_owned());
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub raw: String,
    pub qualifier: BarcodeQualifier,
    pub pack: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub id: Option<VariantId>,
    pub options: BTreeMap<String, String>,
    pub price: String,
    /// In a wholesale sale; empty: the same.
    pub wholesale: String,
    pub cost: String,
    pub sku: String,
    pub codes: Vec<Code>,
    pub low: String,
    pub per_scan: String,
    /// Where it stands in the shop.
    pub place: String,
}

impl Default for Variant {
    fn default() -> Self {
        Self {
            id: None,
            options: BTreeMap::new(),
            price: String::new(),
            wholesale: String::new(),
            cost: String::new(),
            sku: String::new(),
            codes: Vec::new(),
            low: String::new(),
            per_scan: "1".into(),
            place: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// The stored product and the version the edit started from.
    pub stored: Option<(ProductId, u32)>,
    pub name: String,
    /// The name in the shop's second language.
    pub other_name: String,
    pub description: String,
    pub kind: ProductType,
    pub unit: Unit,
    pub tax: Option<TaxCategoryId>,
    pub category: Option<CategoryId>,
    pub quick: bool,
    /// The icon and colour picked by hand.
    pub chosen: Chosen,
    pub axes: Vec<Axis>,
    pub variants: Vec<Variant>,
    /// Variants whose options were taken away: typing an option's values again brings them back.
    shelf: Vec<Variant>,
}

/// The input a problem is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Name,
    Options,
    Price(usize),
    Wholesale(usize),
    Cost(usize),
    Sku(usize),
    Codes(usize),
    Low(usize),
    PerScan(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub at: Place,
    pub says: String,
}

impl Draft {
    /// A new product. Tracking stock is what makes a "stock" item.
    pub fn blank(tax: Option<TaxCategoryId>, barcode: Option<String>, unit: Unit, track: bool) -> Self {
        let codes = barcode
            .map(|raw| Code {
                raw,
                qualifier: BarcodeQualifier::Primary,
                pack: "1".into(),
            })
            .into_iter()
            .collect();
        Self {
            stored: None,
            name: String::new(),
            other_name: String::new(),
            description: String::new(),
            kind: if track {
                ProductType::Stock
            } else {
                ProductType::NonStock
            },
            unit,
            tax,
            category: None,
            quick: false,
            chosen: Chosen::default(),
            axes: Vec::new(),
            variants: vec![Variant {
                codes,
                ..Variant::default()
            }],
            shelf: Vec::new(),
        }
    }

    pub fn of(p: &ProductDto, exponent: u8) -> Self {
        let variants: Vec<_> = p.variants.iter().filter(|v| !v.archived).collect();
        let mut axes: Vec<(String, Vec<String>)> = Vec::new();
        for v in &variants {
            for (name, value) in &v.options {
                let axis = match axes.iter().position(|a| a.0 == *name) {
                    Some(i) => i,
                    None => {
                        axes.push((name.clone(), Vec::new()));
                        axes.len() - 1
                    }
                };
                if !axes[axis].1.contains(value) {
                    axes[axis].1.push(value.clone());
                }
            }
        }
        let plain = |price: Money| money::amount(price, exponent).replace(',', "");
        let count = |many: Quantity| money::quantity(many).replace(',', "");
        Self {
            stored: Some((p.product_id, p.version)),
            name: p.name.clone(),
            other_name: p.other_name.clone().unwrap_or_default(),
            description: p.description.clone().unwrap_or_default(),
            kind: p.product_type,
            unit: p.unit,
            tax: Some(p.tax_category_id),
            category: p.category_id,
            quick: p.quick_select,
            chosen: Chosen {
                icon: p.icon,
                colour: p.colour,
            },
            axes: axes
                .into_iter()
                .map(|(name, values)| Axis {
                    name,
                    values: values.join(", "),
                })
                .collect(),
            variants: variants
                .iter()
                .map(|v| Variant {
                    id: Some(v.variant_id),
                    options: v.options.clone(),
                    price: plain(v.price),
                    wholesale: v.wholesale_price.map(plain).unwrap_or_default(),
                    cost: v.cost.map(plain).unwrap_or_default(),
                    sku: v.sku.clone().unwrap_or_default(),
                    codes: v
                        .barcodes
                        .iter()
                        .map(|b| Code {
                            raw: b.raw.clone(),
                            qualifier: b.qualifier,
                            pack: count(b.pack_qty),
                        })
                        .collect(),
                    low: v.low_stock_threshold.map(count).unwrap_or_default(),
                    per_scan: count(v.scan_qty),
                    place: v.shelf.clone().unwrap_or_default(),
                })
                .collect(),
            shelf: Vec::new(),
        }
    }

    /// Whether saving would change anything.
    pub fn differs(&self, from: &Self) -> bool {
        let bare = |d: &Self| Self {
            shelf: Vec::new(),
            ..d.clone()
        };
        bare(self) != bare(from)
    }

    pub fn has_options(&self) -> bool {
        self.variants.iter().any(|v| !v.options.is_empty())
    }

    pub fn label(&self, variant: usize) -> String {
        let Some(v) = self.variants.get(variant) else {
            return String::new();
        };
        self.axes
            .iter()
            .filter_map(|a| v.options.get(a.name.trim()))
            .cloned()
            .collect::<Vec<_>>()
            .join(" / ")
    }

    /// What a screen reader calls a variant's inputs.
    pub fn called(&self, variant: usize) -> String {
        let label = self.label(variant);
        if !label.is_empty() {
            label
        } else if !self.name.trim().is_empty() {
            self.name.trim().to_owned()
        } else {
            t!("common.product")
        }
    }

    /// Changes the options, and with them the variants: one per combination, in the options'
    /// order. A combination that was there keeps its prices and codes.
    pub fn set_axes(&mut self, axes: Vec<Axis>) {
        self.axes = axes;
        let usable: Vec<(String, Vec<String>)> = self
            .axes
            .iter()
            .map(|a| (a.name.trim().to_owned(), a.list()))
            .filter(|(name, values)| !name.is_empty() && !values.is_empty())
            .collect();
        let mut combinations = vec![BTreeMap::new()];
        for (name, values) in &usable {
            combinations = combinations
                .iter()
                .flat_map(|c: &BTreeMap<String, String>| {
                    values.iter().map(move |v| {
                        let mut next = c.clone();
                        next.insert(name.clone(), v.clone());
                        next
                    })
                })
                .collect();
        }
        let mut old = std::mem::take(&mut self.variants);
        let price = old.first().map(|v| v.price.clone()).unwrap_or_default();
        // Giving a plain product options, or taking them all away: the first variant stays itself.
        let turns = usable.is_empty() || old.iter().all(|v| v.options.is_empty());
        for (i, options) in combinations.into_iter().enumerate() {
            let known = old
                .iter()
                .position(|v| v.options == options)
                .or_else(|| (turns && i == 0 && !old.is_empty()).then_some(0));
            let kept = known.map(|at| old.remove(at)).or_else(|| {
                let at = self.shelf.iter().position(|v| v.options == options)?;
                Some(self.shelf.remove(at))
            });
            self.variants.push(match kept {
                Some(v) => Variant { options, ..v },
                None => Variant {
                    options,
                    price: price.clone(),
                    ..Variant::default()
                },
            });
        }
        let blank = Variant {
            price,
            ..Variant::default()
        };
        for v in old {
            let bare = Variant {
                options: BTreeMap::new(),
                ..v.clone()
            };
            if bare != blank {
                self.shelf.push(v);
            }
        }
    }

    /// Adds a barcode to a variant; one it already has stays as it is.
    pub fn add_code(&mut self, variant: usize, raw: &str) {
        let raw = raw.trim();
        let Some(v) = self.variants.get_mut(variant) else {
            return;
        };
        if raw.is_empty() || v.codes.iter().any(|c| c.raw == raw) {
            return;
        }
        let qualifier = if v.codes.is_empty() {
            BarcodeQualifier::Primary
        } else {
            BarcodeQualifier::Alias
        };
        v.codes.push(Code {
            raw: raw.to_owned(),
            qualifier,
            pack: "1".into(),
        });
    }

    /// What to say about an input that [`Self::input`] refused.
    pub fn complaint(&self, at: Place) -> Problem {
        let says = match at {
            Place::Name if self.tax.is_none() && !self.name.trim().is_empty() => {
                t!("shell.something_went_wrong")
            }
            Place::Name => t!("catalog.enter_the_product_name"),
            Place::Options => t!("catalog.two_variants_have_the_same_options"),
            Place::Price(_) | Place::Wholesale(_) => t!("common.enter_a_price_like_1_20"),
            Place::Cost(_) => t!("catalog.enter_a_cost_like_0_80"),
            Place::Low(_) | Place::Sku(_) => t!("catalog.enter_a_number_e_g_5"),
            Place::PerScan(_) => t!("catalog.enter_how_many_one_scan_adds"),
            Place::Codes(i) => {
                let code = self.variants.get(i).and_then(|v| {
                    v.codes
                        .iter()
                        .find(|c| c.qualifier == BarcodeQualifier::Pack && above_zero(&c.pack).is_none())
                });
                let code = code.map(|c| c.raw.clone()).unwrap_or_default();
                t!("catalog.enter_how_many_units_barcode_code", code = code)
            }
        };
        Problem { at, says }
    }

    /// What to save, or the first input a person must put right.
    pub fn input(&self, exponent: u8) -> Result<ProductInputDto, Place> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(Place::Name);
        }
        let Some(tax) = self.tax else {
            return Err(Place::Name);
        };
        let mut variants = Vec::with_capacity(self.variants.len());
        for (i, v) in self.variants.iter().enumerate() {
            let Some(price) = money::typed_amount(&v.price, exponent) else {
                return Err(Place::Price(i));
            };
            let Some(wholesale_price) = optional(&v.wholesale, |text| money::typed_amount(text, exponent))
            else {
                return Err(Place::Wholesale(i));
            };
            let Some(cost) = optional(&v.cost, |text| money::typed_amount(text, exponent)) else {
                return Err(Place::Cost(i));
            };
            let per_scan = if v.per_scan.trim().is_empty() {
                "1"
            } else {
                &v.per_scan
            };
            let Some(scan_qty) = above_zero(per_scan) else {
                return Err(Place::PerScan(i));
            };
            let Some(low_stock_threshold) = optional(&v.low, money::typed_quantity) else {
                return Err(Place::Low(i));
            };
            let mut barcodes = Vec::with_capacity(v.codes.len());
            for c in &v.codes {
                let pack = if c.qualifier == BarcodeQualifier::Pack {
                    above_zero(&c.pack)
                } else {
                    Some(Quantity::ONE)
                };
                let Some(pack) = pack else {
                    return Err(Place::Codes(i));
                };
                barcodes.push(BarcodeInputDto {
                    raw: c.raw.clone(),
                    symbology: None,
                    qualifier: c.qualifier,
                    pack_qty: Some(pack),
                });
            }
            variants.push(VariantInputDto {
                variant_id: v.id,
                sku: Some(v.sku.trim().to_owned()).filter(|s| !s.is_empty()),
                options: v.options.clone(),
                price,
                wholesale_price,
                cost,
                track_stock: self.kind == ProductType::Stock,
                low_stock_threshold,
                scan_qty: Some(scan_qty),
                shelf: Some(v.place.trim().to_owned()).filter(|s| !s.is_empty()),
                barcodes,
            });
        }
        Ok(ProductInputDto {
            name: name.to_owned(),
            other_name: Some(self.other_name.trim().to_owned()).filter(|n| !n.is_empty()),
            description: Some(self.description.trim().to_owned()).filter(|d| !d.is_empty()),
            category_id: self.category,
            product_type: self.kind,
            unit: self.unit,
            tax_category_id: tax,
            quick_select: self.quick,
            icon: self.chosen.icon,
            colour: self.chosen.colour,
            variants,
        })
    }

    /// The input a refusal of the runtime is about, when it says so.
    pub fn problem(&self, e: &ApiError) -> Option<Problem> {
        let details = e.details.as_ref()?;
        let value = details.value.as_deref().unwrap_or_default();
        let taken = details.owner_product_id.is_some();
        let holder = |f: &dyn Fn(&Variant) -> bool| self.variants.iter().position(f).unwrap_or(0);
        let by_sku = || holder(&|v| !value.is_empty() && v.sku.trim().eq_ignore_ascii_case(value));
        let by_code = || {
            holder(&|v| !value.is_empty() && v.codes.iter().any(|c| c.raw == value || c.raw.contains(value)))
        };
        let (at, says) = match (e.code, details.field.as_deref()?) {
            (ErrorCode::CatalogDuplicateBarcode, _) => (
                Place::Codes(by_code()),
                if taken {
                    t!("catalog.barcode_code_already_belongs_to_another", code = value)
                } else {
                    t!("catalog.barcode_code_is_used_twice_here", code = value)
                },
            ),
            (ErrorCode::CatalogDuplicateSku, _) => (
                Place::Sku(by_sku()),
                if taken {
                    t!("catalog.sku_code_already_belongs_to_another", code = value)
                } else {
                    t!("catalog.sku_code_is_used_twice_here", code = value)
                },
            ),
            (_, "options") => (Place::Options, t!("catalog.two_variants_have_the_same_options")),
            (_, "barcode") => (
                Place::Codes(by_code()),
                t!("catalog.that_barcode_is_not_valid_check"),
            ),
            (_, "scanQty") => (Place::PerScan(0), t!("catalog.units_per_scan_must_be_a")),
            (_, "sku") => (Place::Sku(by_sku()), crate::till::errors::describe(e)),
            (_, "price") => (Place::Price(0), crate::till::errors::describe(e)),
            (_, "lowStockThreshold") => (Place::Low(0), crate::till::errors::describe(e)),
            (_, "name") => (Place::Name, crate::till::errors::describe(e)),
            _ => return None,
        };
        Some(Problem { at, says })
    }
}

/// A typed quantity, when it is more than nothing.
fn above_zero(text: &str) -> Option<Quantity> {
    money::typed_quantity(text).filter(|q| q.is_positive())
}

/// What `read` makes of the text; nothing typed is no value.
fn optional<T>(text: &str, read: impl Fn(&str) -> Option<T>) -> Option<Option<T>> {
    match text.trim() {
        "" => Some(None),
        text => read(text).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pos_domain::UuidV7Generator;
    use pos_domain::catalog::Symbology;
    use pos_runtime::dto::{BarcodeDto, VariantDto};

    fn axes(spec: &[(&str, &str)]) -> Vec<Axis> {
        spec.iter()
            .map(|(name, values)| Axis {
                name: (*name).into(),
                values: (*values).into(),
            })
            .collect()
    }

    fn blank() -> Draft {
        let tax = TaxCategoryId::generate(&UuidV7Generator);
        Draft::blank(Some(tax), None, Unit::Ea, true)
    }

    fn mug(price: &str) -> Draft {
        let mut d = blank();
        d.name = "Mug".into();
        d.variants[0].price = price.into();
        d
    }

    #[test]
    fn three_sizes_and_two_colours_make_six_variants_in_the_options_order() {
        let mut d = blank();
        d.set_axes(axes(&[("size", "S, M, L"), ("colour", "Red, Blue")]));
        let labels: Vec<String> = (0..d.variants.len()).map(|i| d.label(i)).collect();
        assert_eq!(
            labels,
            [
                "S / Red", "S / Blue", "M / Red", "M / Blue", "L / Red", "L / Blue"
            ]
        );
    }

    #[test]
    fn combinations_keep_what_was_typed_and_a_plain_product_becomes_the_first() {
        let mut d = mug("9.99");
        d.variants[0].sku = "BASE".into();
        d.set_axes(axes(&[("size", "S, M")]));
        let seen = |d: &Draft| -> Vec<(String, String, String)> {
            d.variants
                .iter()
                .enumerate()
                .map(|(i, v)| (d.label(i), v.price.clone(), v.sku.clone()))
                .collect()
        };
        let row = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        assert_eq!(seen(&d), [row("S", "9.99", "BASE"), row("M", "9.99", "")]);
        d.variants[1].sku = "M-SKU".into();
        d.set_axes(axes(&[("size", "M, L")]));
        assert_eq!(d.variants[0].sku, "M-SKU");
        assert_eq!(d.variants[1].sku, "");
        // A value typed again, as when correcting a slip, brings its variant back.
        d.set_axes(axes(&[("size", "S, M, L")]));
        assert_eq!(d.variants[0].sku, "BASE");
        assert_eq!(d.variants[1].sku, "M-SKU");
    }

    #[test]
    fn empty_options_and_repeated_values_do_not_count() {
        let mut d = blank();
        d.set_axes(axes(&[("size", "S, S, ,M"), ("", "x")]));
        assert_eq!(d.variants.len(), 2);
        d.set_axes(Vec::new());
        assert_eq!(d.variants.len(), 1);
        assert!(!d.has_options());
    }

    #[test]
    fn typed_texts_become_exact_minor_and_milli_units() {
        let mut d = mug("1.20");
        d.name = " Cola ".into();
        d.variants[0].low = "2.5".into();
        d.add_code(0, "5449000000996");
        let input = d.input(2).unwrap();
        assert_eq!(input.name, "Cola");
        let v = &input.variants[0];
        assert_eq!(v.price, Money::from_minor(120));
        assert_eq!(v.scan_qty, Some(Quantity::from_milli(1000)));
        assert_eq!(v.low_stock_threshold, Some(Quantity::from_milli(2500)));
        assert!(v.track_stock);
        assert_eq!(v.barcodes[0].qualifier, BarcodeQualifier::Primary);
        d.kind = ProductType::Service;
        assert!(!d.input(2).unwrap().variants[0].track_stock);
        // A currency without decimals takes whole numbers only.
        assert_eq!(d.input(0).unwrap_err(), Place::Price(0));
        d.variants[0].price = "120".into();
        assert_eq!(d.input(0).unwrap().variants[0].price, Money::from_minor(120));
    }

    #[test]
    fn the_first_input_at_fault_is_named() {
        let mut d = blank();
        assert_eq!(d.input(2).unwrap_err(), Place::Name);
        d.name = "X".into();
        d.variants[0].price = "1.234".into();
        assert_eq!(d.input(2).unwrap_err(), Place::Price(0));
        d.variants[0].price = "1".into();
        d.variants[0].cost = "abc".into();
        assert_eq!(d.input(2).unwrap_err(), Place::Cost(0));
        d.variants[0].cost = "  ".into();
        assert_eq!(d.input(2).unwrap().variants[0].cost, None);
        d.variants[0].per_scan = "0".into();
        assert_eq!(d.input(2).unwrap_err(), Place::PerScan(0));
        d.variants[0].per_scan = String::new();
        d.variants[0].codes = vec![Code {
            raw: "CASE".into(),
            qualifier: BarcodeQualifier::Pack,
            pack: "0".into(),
        }];
        assert_eq!(d.input(2).unwrap_err(), Place::Codes(0));
    }

    #[test]
    fn a_stored_product_goes_through_an_edit_unchanged() {
        let ids = UuidV7Generator;
        let variant = |size: &str, price: i64, cost: Option<i64>, low: Option<i64>, pack| VariantDto {
            variant_id: VariantId::generate(&ids),
            is_default: size == "S",
            sku: Some(format!("T-{size}")),
            options: BTreeMap::from([("size".to_owned(), size.to_owned())]),
            price: Money::from_minor(price),
            wholesale_price: Some(Money::from_minor(price / 2)),
            cost: cost.map(Money::from_minor),
            track_stock: true,
            low_stock_threshold: low.map(Quantity::from_milli),
            scan_qty: Quantity::ONE,
            shelf: Some("Rail 2".into()),
            barcodes: pack,
            archived: false,
        };
        let case = BarcodeDto {
            value: "x".into(),
            raw: "CASE6".into(),
            symbology: Symbology::Code128,
            qualifier: BarcodeQualifier::Pack,
            pack_qty: Quantity::from_milli(6_000),
        };
        let p = ProductDto {
            icon: None,
            colour: None,
            product_id: ProductId::generate(&ids),
            other_name: Some("ටී".into()),
            name: "Tee".into(),
            description: None,
            category_id: None,
            product_type: ProductType::Stock,
            unit: Unit::Ea,
            tax_category_id: TaxCategoryId::generate(&ids),
            quick_select: true,
            archived: false,
            version: 3,
            variants: vec![
                variant("S", 150_000, Some(820), None, vec![case]),
                variant("M", 1_600, None, Some(5_000), vec![]),
            ],
        };
        let d = Draft::of(&p, 2);
        assert_eq!(d.axes, axes(&[("size", "S, M")]));
        assert_eq!(d.variants[0].price, "1500.00");
        assert_eq!(d.variants[0].codes[0].pack, "6");
        assert_eq!(d.variants[1].low, "5");
        assert_eq!(
            (d.other_name.as_str(), d.variants[1].wholesale.as_str()),
            ("ටී", "8.00")
        );
        let input = d.input(2).unwrap();
        for (v, was) in input.variants.iter().zip(&p.variants) {
            assert_eq!(v.variant_id, Some(was.variant_id));
            assert_eq!(v.price, was.price);
            assert_eq!(v.cost, was.cost);
        }
        assert_eq!(
            input.variants[0].barcodes[0].pack_qty,
            Some(Quantity::from_milli(6_000))
        );
    }
}
