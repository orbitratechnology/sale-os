//! Canonical `ReceiptDocument` and its renderers (ADR-014): the document model (E13-T02),
//! monospace text for previews and printers (E13-T03), the printer encoder for ESC/POS, Star
//! Line Mode and plain text with code pages (E13-T01/T05), and PDF (E13-T04).

pub mod bidi;
pub mod code128;
pub mod codepage;
#[rustfmt::skip]
mod codepage_tables;
pub mod document;
pub mod ean;
pub mod escpos;
pub mod key_sheet;
pub mod kitchen;
pub mod labels;
pub mod logo;
pub mod order_list;
pub mod pdf;
pub mod printer;
pub mod raster;
pub mod star;
pub mod text;

pub use codepage::CodePage;
pub use printer::{CutMode, Dialect, DrawerPin, EncodeOptions, drawer_kick, encode, fit_line};

pub use document::{
    CONTENT_VERSION, CopyKind, DocumentKind, Meta, Names, ReceiptContext, ReceiptDocument, TaxInvoiceLine,
    TaxInvoiceSection, ZContext, ZSection, bill, charge_rows, return_receipt, sale_receipt, tax_invoice,
    z_summary,
};
