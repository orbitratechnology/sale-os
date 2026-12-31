//! Price labels (CAT-014): what they say, numbers of the shop's own for goods without a barcode, and
//! the way to paper: a PDF for sticker sheets and label printers, or the receipt printer.

use crate::audit::{self, AuditEntry};
use crate::context::{AppError, CommandContext};
use crate::printing::{DEFAULT_PRINT_TIMEOUT, columns_for, encode_options};
use crate::queries::{CartQueries, CatalogQueries, QueryError, ReceiptQueries, SetupQueries};
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_device_ports::{CutSupport, PrintResult, ReceiptOutputPort};
use pos_domain::catalog::barcode::{MAX_OWN_NUMBER, own_barcode, own_number, own_range};
use pos_domain::catalog::{BarcodeInput, BarcodeQualifier, Look, Product, Unit, variable_measure_rules};
use pos_domain::{Currency, CurrencyCode, ErrorCode, Money, NumberFormat, Permission, ProductId, VariantId};
use pos_receipts::labels::{Label, LabelPaper, label_lines, render_labels};
use pos_receipts::text::{Style, TextLine};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// Most labels in one go.
pub const MAX_LABELS: usize = 5_000;
/// Most labels in one go on the receipt printer: more is a job for sheets.
pub const MAX_ON_RECEIPT_PAPER: usize = 200;
/// Most goods listed as without a barcode.
pub const MAX_WITHOUT: u32 = 1_000;
/// Products that get a number in one transaction.
const CHUNK: usize = 500;

/// One thing a label can be made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelItem {
    pub product_id: ProductId,
    pub variant_id: VariantId,
    pub look: Look,
    pub name: String,
    /// The name in the shop's second language.
    pub other_name: Option<String>,
    pub label: String,
    pub sku: Option<String>,
    pub price: Money,
    pub unit: Unit,
    /// Its own, never that of a pack.
    pub barcode: Option<String>,
}

#[async_trait::async_trait]
pub trait LabelQueries: Send + Sync {
    /// Active goods in the order asked for; what is no longer sold is left out.
    async fn label_items(&self, variants: &[VariantId]) -> Result<Vec<LabelItem>, QueryError>;
    /// Active goods without any barcode, by name. Services have none and need none.
    async fn without_barcode(&self, limit: u32) -> Result<Vec<LabelItem>, QueryError>;
    /// The highest barcode that begins with `range` and has 13 digits, in use or not: a number given
    /// once is never given to another thing.
    async fn last_own_barcode(&self, range: &str) -> Result<Option<String>, QueryError>;
}

/// What to print.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelOrder {
    /// How many of each.
    pub items: Vec<(VariantId, u32)>,
    pub price: bool,
    /// The name in the shop's second language, where it has one.
    pub other_name: bool,
    /// Give a number to what has no barcode.
    pub give_numbers: bool,
}

pub struct LabelService {
    pub store: Arc<dyn LocalStore>,
    pub labels: Arc<dyn LabelQueries>,
    pub catalog: Arc<dyn CatalogQueries>,
    pub carts: Arc<dyn CartQueries>,
    pub setup: Arc<dyn SetupQueries>,
    pub receipts: Arc<dyn ReceiptQueries>,
    pub printer: Arc<dyn ReceiptOutputPort>,
}

fn invalid(why: &str) -> AppError {
    AppError::Validation(why.into(), ErrorCode::ValidationFailed)
}

/// The two digits of a till in its numbers: those its code ends with ("R01" is 01). A code without
/// digits gives the same two every time.
fn till_digits(code: &str) -> u8 {
    let digits: Vec<u8> = code
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|b| b - b'0')
        .collect();
    match digits[..] {
        [] => u8::try_from(code.bytes().map(u32::from).sum::<u32>() % 100).unwrap_or(0),
        [only] => only,
        [.., a, b] => a * 10 + b,
    }
}

impl LabelService {
    pub async fn items(
        &self,
        ctx: &CommandContext,
        variants: &[VariantId],
    ) -> Result<Vec<LabelItem>, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self.labels.label_items(variants).await?)
    }

    pub async fn without_barcode(&self, ctx: &CommandContext) -> Result<Vec<LabelItem>, AppError> {
        ctx.authorize(Permission::CatalogView)?;
        Ok(self.labels.without_barcode(MAX_WITHOUT).await?)
    }

    /// Gives a number of the shop's own to each of `items` that has no barcode, and says how many.
    /// The number is kept with the product before anything is printed, so that every label scans.
    async fn give_numbers(&self, ctx: &CommandContext, items: &mut [LabelItem]) -> Result<usize, AppError> {
        let without: Vec<usize> = (0..items.len()).filter(|i| items[*i].barcode.is_none()).collect();
        if without.is_empty() {
            return Ok(0);
        }
        ctx.authorize(Permission::CatalogEdit)?;
        let rules = variable_measure_rules(&self.carts.scan_rules().await?).unwrap_or_default();
        let code = self
            .setup
            .workspace_summary()
            .await?
            .ok_or_else(|| invalid("set up the business first"))?
            .register_code;
        let range = own_range(till_digits(&code), &rules)
            .ok_or_else(|| invalid("the shop's scale labels use every range of numbers for own barcodes"))?;
        let mut last = self
            .labels
            .last_own_barcode(&range)
            .await?
            .and_then(|b| own_number(&range, &b))
            .unwrap_or(0);
        let mut given = 0;
        // Sizes and colours of one product are one change of it.
        let mut by_product: BTreeMap<ProductId, Vec<usize>> = BTreeMap::new();
        for i in without {
            by_product.entry(items[i].product_id).or_default().push(i);
        }
        let products: Vec<(ProductId, Vec<usize>)> = by_product.into_iter().collect();
        let ids = ctx.ids.as_ref();
        for chunk in products.chunks(CHUNK) {
            let mut set = WriteSet::builder(ctx.write_context());
            let mut codes: Vec<(usize, String)> = Vec::new();
            for (id, of) in chunk {
                let Some(mut product) = self.catalog.product(*id).await? else {
                    continue;
                };
                let base = product.version;
                let mut added = Vec::new();
                for i in of {
                    let variant = items[*i].variant_id;
                    let taken = |p: &Product| {
                        p.variants
                            .iter()
                            .any(|v| v.id == variant && v.barcodes.iter().any(is_own_of_one))
                    };
                    if taken(&product) {
                        continue;
                    }
                    let number = loop {
                        last += 1;
                        if last > MAX_OWN_NUMBER {
                            return Err(invalid("this till has used all its numbers"));
                        }
                        let code = own_barcode(&range, last)
                            .ok_or_else(|| AppError::Internal("an own barcode was not made".into()))?;
                        if self.catalog.barcode_owner(&code).await?.is_none() {
                            break code;
                        }
                    };
                    let mut code = BarcodeInput::alias(&number);
                    code.qualifier = BarcodeQualifier::Primary;
                    product.add_barcode(variant, code, ids)?;
                    added.push(number.clone());
                    codes.push((*i, number));
                }
                if added.is_empty() {
                    continue;
                }
                // However many were added, it is one change.
                product.version = base + 1;
                let event = OutboxDraft::product_upserted(ids, &product)?;
                let entry = AuditEntry::new(ids, audit::CATALOG_BARCODE_ADDED, "product", product.id)
                    .with_metadata(serde_json::json!({
                        "name": product.name, "version": product.version, "barcode": added.join(", "), "own": true,
                    }))
                    .linked_to(event.event_id);
                set = set.put_product(product, Some(base)).outbox(event).audit(entry);
            }
            if codes.is_empty() {
                continue;
            }
            self.store.apply(set.build()?).await?;
            given += codes.len();
            for (i, code) in codes {
                items[i].barcode = Some(code);
            }
        }
        Ok(given)
    }

    /// What the labels say, one after another, and how many goods got a number for it.
    async fn write(&self, ctx: &CommandContext, order: &LabelOrder) -> Result<(Vec<Label>, usize), AppError> {
        ctx.authorize(Permission::CatalogView)?;
        let mut count: BTreeMap<VariantId, u32> = BTreeMap::new();
        let mut asked: Vec<VariantId> = Vec::new();
        for (variant, n) in order.items.iter().filter(|(_, n)| *n > 0) {
            if !count.contains_key(variant) {
                asked.push(*variant);
            }
            let sum = count.entry(*variant).or_default();
            *sum = sum.saturating_add(*n);
        }
        let all: u64 = count.values().map(|n| u64::from(*n)).sum();
        if all == 0 {
            return Err(invalid("choose what to print labels for"));
        }
        if all > MAX_LABELS as u64 {
            return Err(invalid(&format!("at most {MAX_LABELS} labels at once")));
        }
        let mut items = self.labels.label_items(&asked).await?;
        let given = if order.give_numbers {
            self.give_numbers(ctx, &mut items).await?
        } else {
            0
        };
        let summary = self
            .setup
            .workspace_summary()
            .await?
            .ok_or_else(|| invalid("set up the business first"))?;
        let currency = CurrencyCode::new(&summary.currency_code)
            .ok()
            .and_then(|c| Currency::new(c, summary.currency_exponent).ok())
            .ok_or_else(|| AppError::Internal("the shop's currency is not known".into()))?;
        let mark = price_mark(&summary.currency_code);
        let labels = items
            .iter()
            .flat_map(|item| {
                let other = item.other_name.as_deref().filter(|_| order.other_name);
                let detail: Vec<&str> = [item.label.as_str(), other.unwrap_or_default()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                let label = Label {
                    name: item.name.clone(),
                    detail: detail.join(" · "),
                    price: if order.price {
                        format!("{mark} {}", currency.format(item.price, NumberFormat::EN_US))
                    } else {
                        String::new()
                    },
                    per: if order.price && item.unit != Unit::Ea {
                        format!("/ {}", item.unit.code())
                    } else {
                        String::new()
                    },
                    barcode: item.barcode.clone(),
                };
                let n = count.get(&item.variant_id).copied().unwrap_or(0);
                std::iter::repeat_n(label, n as usize)
            })
            .collect();
        Ok((labels, given))
    }

    /// The labels as a PDF. `used` labels of the first sheet are gone already.
    pub async fn pdf(
        &self,
        ctx: &CommandContext,
        order: &LabelOrder,
        paper: LabelPaper,
        used: usize,
    ) -> Result<(Vec<u8>, usize), AppError> {
        let (labels, given) = self.write(ctx, order).await?;
        let pdf = render_labels(&labels, paper, used).map_err(|e| AppError::Internal(e.to_string()))?;
        Ok((pdf, given))
    }

    /// The labels on the receipt printer, each cut off, or with a line to cut along where the
    /// printer has no knife.
    pub async fn print(
        &self,
        ctx: &CommandContext,
        order: &LabelOrder,
    ) -> Result<(PrintResult, usize), AppError> {
        let wanted: u64 = order.items.iter().map(|(_, n)| u64::from(*n)).sum();
        if wanted > MAX_ON_RECEIPT_PAPER as u64 {
            return Err(invalid(&format!(
                "at most {MAX_ON_RECEIPT_PAPER} labels at once on the receipt printer"
            )));
        }
        let (labels, given) = self.write(ctx, order).await?;
        let caps = self.printer.capabilities();
        let paper = self
            .receipts
            .receipt_info(ctx.register.register_id, ctx.actor()?.user_id)
            .await?
            .paper_width_mm;
        let columns = columns_for(&caps, u16::try_from(paper).unwrap_or(80));
        let mut bytes = Vec::new();
        for label in &labels {
            let mut lines = label_lines(label, columns);
            if caps.cut == CutSupport::None {
                lines.push(TextLine {
                    text: "- ".repeat(columns / 2),
                    style: Style::Normal,
                });
            }
            bytes.extend(pos_receipts::encode(&lines, &encode_options(&caps, columns)));
        }
        // A slow printer needs about a second for each.
        let timeout =
            DEFAULT_PRINT_TIMEOUT + Duration::from_millis(1_500) * u32::try_from(labels.len()).unwrap_or(0);
        let result = tokio::time::timeout(timeout, self.printer.submit("labels", &bytes))
            .await
            .unwrap_or_else(|_| PrintResult::Uncertain("the printer did not answer".into()));
        Ok((result, given))
    }
}

/// What stands before a price on a label: "Rs." on every one in Sri Lanka, else the currency's code.
pub fn price_mark(currency: &str) -> &str {
    if currency == "LKR" { "Rs." } else { currency }
}

/// Whether a barcode says "one of this", as a label does.
fn is_own_of_one(b: &pos_domain::catalog::Barcode) -> bool {
    b.qualifier != BarcodeQualifier::Pack
}

#[cfg(test)]
mod tests {
    use super::till_digits;

    #[test]
    fn a_till_has_its_own_two_digits() {
        assert_eq!(till_digits("R01"), 1);
        assert_eq!(till_digits("R7"), 7);
        assert_eq!(till_digits("SHOP-112"), 12);
        assert_eq!(till_digits("FRONT"), till_digits("FRONT"));
        assert_ne!(till_digits("FRONT"), till_digits("BACK"));
    }
}
