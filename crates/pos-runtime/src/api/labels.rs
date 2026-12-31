//! Price labels (CAT-014): what they are made for, as a PDF, and on the receipt printer.

use crate::api::app::err;
use crate::api::sale::write_replacing;
use crate::dto::SavedFileDto;
use crate::{ApiError, AppServices};
pub use pos_application::labels::price_mark;
use pos_application::labels::{LabelItem, LabelOrder};
use pos_device_ports::PrintResult;
use pos_domain::catalog::{Look, Unit};
use pos_domain::{Money, ProductId, VariantId};
pub use pos_receipts::labels::LabelPaper;
use serde::{Deserialize, Serialize};

/// One thing a label can be made for.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelItemDto {
    pub product_id: ProductId,
    pub variant_id: VariantId,
    pub look: Look,
    pub name: String,
    pub other_name: Option<String>,
    pub label: String,
    pub sku: Option<String>,
    pub price: Money,
    pub unit: Unit,
    /// `null`: it gets a number of the shop's own when its label is made.
    pub barcode: Option<String>,
}

impl From<LabelItem> for LabelItemDto {
    fn from(i: LabelItem) -> Self {
        Self {
            product_id: i.product_id,
            variant_id: i.variant_id,
            look: i.look,
            name: i.name,
            other_name: i.other_name,
            label: i.label,
            sku: i.sku,
            price: i.price,
            unit: i.unit,
            barcode: i.barcode,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelOrderDto {
    /// How many of each.
    pub items: Vec<(VariantId, u32)>,
    pub price: bool,
    pub other_name: bool,
    /// Give a number of the shop's own to what has no barcode. Needs a manager.
    pub give_numbers: bool,
}

impl From<LabelOrderDto> for LabelOrder {
    fn from(o: LabelOrderDto) -> Self {
        Self {
            items: o.items,
            price: o.price,
            other_name: o.other_name,
            give_numbers: o.give_numbers,
        }
    }
}

/// The bars of a barcode as a label has them, left to right: `true` for black. Empty where the code
/// has none.
pub fn label_bars(code: &str) -> Vec<bool> {
    pos_receipts::ean::Symbol::of(code)
        .map(|s| s.modules)
        .or_else(|| pos_receipts::code128::modules(code))
        .unwrap_or_default()
}

/// The goods of `variants`, in that order.
pub async fn label_items(
    services: &AppServices,
    variants: Vec<VariantId>,
) -> Result<Vec<LabelItemDto>, ApiError> {
    let ctx = services.context().await?;
    let items = services.app()?.labels.items(&ctx, &variants).await.map_err(err)?;
    Ok(items.into_iter().map(Into::into).collect())
}

/// Everything that has no barcode, by name (at most 1,000).
pub async fn label_items_without_barcode(services: &AppServices) -> Result<Vec<LabelItemDto>, ApiError> {
    let ctx = services.context().await?;
    let items = services.app()?.labels.without_barcode(&ctx).await.map_err(err)?;
    Ok(items.into_iter().map(Into::into).collect())
}

/// Saves the labels as a PDF where the user says. `used` labels of the first sheet are gone
/// already. `null` when the user cancels: numbers given on the way stay with their goods.
pub async fn labels_save(
    services: &AppServices,
    order: LabelOrderDto,
    paper: LabelPaper,
    used: u32,
) -> Result<Option<SavedFileDto>, ApiError> {
    let ctx = services.context().await?;
    let used = usize::try_from(used).unwrap_or(0);
    let (pdf, _) = services
        .app()?
        .labels
        .pdf(&ctx, &order.into(), paper, used)
        .await
        .map_err(err)?;
    let Some(path) = services.save_where("price-labels.pdf", "PDF", "pdf").await else {
        return Ok(None);
    };
    write_replacing(&path, &pdf).map_err(ApiError::internal)?;
    services.file_dialog.saved(&path);
    Ok(Some(SavedFileDto {
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: path.display().to_string(),
    }))
}

/// How printing labels went.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum LabelsPrintedDto {
    Printed,
    /// Nothing was printed. `why` is a print failure such as `paper_out`.
    Failed {
        why: String,
    },
    /// Sent, but the printer did not say whether it printed.
    Uncertain,
}

/// Prints the labels on the receipt printer.
pub async fn labels_print(
    services: &AppServices,
    order: LabelOrderDto,
) -> Result<LabelsPrintedDto, ApiError> {
    let ctx = services.context().await?;
    let (result, _) = services
        .app()?
        .labels
        .print(&ctx, &order.into())
        .await
        .map_err(err)?;
    Ok(match result {
        PrintResult::Printed => LabelsPrintedDto::Printed,
        PrintResult::Failed(f) => LabelsPrintedDto::Failed {
            why: f.code().to_owned(),
        },
        PrintResult::Uncertain(why) => {
            tracing::warn!("labels: {why}");
            LabelsPrintedDto::Uncertain
        }
    })
}
