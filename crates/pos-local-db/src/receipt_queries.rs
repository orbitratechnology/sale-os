//! Receipt reads (E13-T02/T03).

use crate::{SqliteStore, packed};
use pos_application::queries::{QueryError, ReceiptInfo, ReceiptQueries};
use pos_domain::{ReceiptId, RegisterId, SaleId, UserId};

fn q(e: impl std::fmt::Display) -> QueryError {
    QueryError(e.to_string())
}

/// A JSON array of strings from a setting value; anything else is no lines.
fn lines(v: Option<String>) -> Vec<String> {
    v.and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .unwrap_or_default()
}

/// A receipt's id, and the two columns its document is in.
pub(crate) type Document = (String, String, Option<Vec<u8>>);

pub(crate) fn document((id, text, packed): Document) -> Result<(ReceiptId, String), QueryError> {
    Ok((id.parse().map_err(q)?, packed::text(text, packed).map_err(q)?))
}

#[async_trait::async_trait]
impl ReceiptQueries for SqliteStore {
    async fn receipt_info(&self, register: RegisterId, cashier: UserId) -> Result<ReceiptInfo, QueryError> {
        let r = self.db().readers();
        let (business, address, phone, tax_no, register_name, code): (
            String,
            String,
            Option<String>,
            Option<String>,
            String,
            String,
        ) = sqlx::query_as(
            "SELECT b.name, b.address_json, b.phone, b.tax_registration_no, r.name, r.code
                 FROM registers r JOIN businesses b ON b.business_id = r.business_id WHERE r.register_id = ?",
        )
        .bind(register.to_string())
        .fetch_one(r)
        .await
        .map_err(q)?;
        let cashier_name: Option<String> =
            sqlx::query_scalar("SELECT display_name FROM staff_users WHERE user_id = ?")
                .bind(cashier.to_string())
                .fetch_optional(r)
                .await
                .map_err(q)?;
        let setting = |key: &'static str| async move {
            sqlx::query_scalar::<_, String>("SELECT value_json FROM business_settings WHERE key = ? LIMIT 1")
                .bind(key)
                .fetch_optional(r)
                .await
                .map_err(q)
        };
        let address: serde_json::Value = serde_json::from_str(&address).unwrap_or_default();
        let address_lines = address
            .get("lines")
            .and_then(|l| l.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        // A business not registered for VAT prints no tax number and issues no tax invoices.
        let registered = setting("tax.registered").await?.as_deref().map(str::trim) != Some("false");
        let width = setting("receipt.paper_width_mm")
            .await?
            .and_then(|v| v.trim().parse::<u32>().ok());
        Ok(ReceiptInfo {
            business_name: business,
            address_lines,
            phone,
            tax_registration_no: tax_no.filter(|_| registered),
            tax_registered: registered,
            header_lines: lines(setting("receipt.header_lines").await?),
            footer_lines: lines(setting("receipt.footer_lines").await?),
            names: match setting("receipt.names").await?.as_deref().map(str::trim) {
                Some("\"first\"") => pos_application::queries::Names::First,
                Some("\"second\"") => pos_application::queries::Names::Second,
                _ => pos_application::queries::Names::Both,
            },
            register_name,
            register_code: code,
            cashier_name: cashier_name.unwrap_or_default(),
            paper_width_mm: if width == Some(58) { 58 } else { 80 },
            auto_print: setting("receipt.auto_print").await?.as_deref().map(str::trim) == Some("true"),
        })
    }

    async fn sale_receipt(&self, sale: SaleId) -> Result<Option<(ReceiptId, String)>, QueryError> {
        let row: Option<Document> = sqlx::query_as(
            "SELECT receipt_id, document_json, packed FROM receipts WHERE source_type = 'sale' AND source_id = ?
             ORDER BY content_version DESC LIMIT 1",
        )
        .bind(sale.to_string())
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        row.map(document).transpose()
    }

    async fn tax_invoice_receipt(&self, sale: SaleId) -> Result<Option<(ReceiptId, String)>, QueryError> {
        let row: Option<Document> = sqlx::query_as(
            "SELECT receipt_id, document_json, packed FROM receipts WHERE source_type = 'tax_invoice' AND source_id = ?
             ORDER BY content_version DESC LIMIT 1",
        )
        .bind(sale.to_string())
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        row.map(document).transpose()
    }

    async fn return_receipt(
        &self,
        ret: pos_domain::ReturnId,
    ) -> Result<Option<(ReceiptId, String)>, QueryError> {
        let row: Option<Document> = sqlx::query_as(
            "SELECT receipt_id, document_json, packed FROM receipts WHERE source_type = 'return' AND source_id = ?
             ORDER BY content_version DESC LIMIT 1",
        )
        .bind(ret.to_string())
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        row.map(document).transpose()
    }

    async fn last_sale(&self, register: RegisterId) -> Result<Option<SaleId>, QueryError> {
        let id: Option<String> = sqlx::query_scalar(
            "SELECT sale_id FROM sales WHERE register_id = ? ORDER BY receipt_seq DESC LIMIT 1",
        )
        .bind(register.to_string())
        .fetch_optional(self.db().readers())
        .await
        .map_err(q)?;
        id.map(|i| i.parse().map_err(q)).transpose()
    }
}

type JobRow = (
    String,
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    String,
    i64,
    i64,
    Option<String>,
);
const JOB_COLUMNS: &str = "job_id, receipt_id, adapter, copy_kind, status, attempt_count, last_error_code, requested_by, created_at, updated_at, target";

fn job(row: JobRow) -> Result<pos_application::records::PrintJobRecord, QueryError> {
    use pos_application::records::{PrintJobRecord, PrintStatus};
    let (id, receipt, adapter, copy, status, attempts, error, by, created, updated, target) = row;
    Ok(PrintJobRecord {
        job_id: id.parse().map_err(q)?,
        receipt_id: receipt.parse().map_err(q)?,
        // Only adapters this build knows are ever written.
        adapter: match adapter.as_str() {
            "virtual" => "virtual",
            "pdf" => "pdf",
            "os_spooler" => "os_spooler",
            "escpos_usb" => "escpos_usb",
            "escpos_net" => "escpos_net",
            "escpos_serial" => "escpos_serial",
            "escpos_file" => "escpos_file",
            other => return Err(QueryError(format!("unknown print adapter {other:?}"))),
        },
        target,
        reprint: copy == "reprint",
        status: PrintStatus::parse(&status)
            .ok_or_else(|| QueryError(format!("unknown print status {status:?}")))?,
        attempt_count: u32::try_from(attempts).map_err(q)?,
        last_error_code: error,
        requested_by: by.parse().map_err(q)?,
        created_at: pos_domain::Timestamp::from_millis(created),
        updated_at: pos_domain::Timestamp::from_millis(updated),
    })
}

#[async_trait::async_trait]
impl pos_application::queries::PrintQueries for SqliteStore {
    async fn print_job(
        &self,
        id: pos_domain::PrintJobId,
    ) -> Result<Option<pos_application::records::PrintJobRecord>, QueryError> {
        let row: Option<JobRow> =
            sqlx::query_as(&format!("SELECT {JOB_COLUMNS} FROM print_jobs WHERE job_id = ?"))
                .bind(id.to_string())
                .fetch_optional(self.db().readers())
                .await
                .map_err(q)?;
        row.map(job).transpose()
    }

    async fn receipt_jobs(
        &self,
        receipt: ReceiptId,
    ) -> Result<Vec<pos_application::records::PrintJobRecord>, QueryError> {
        let rows: Vec<JobRow> = sqlx::query_as(&format!(
            "SELECT {JOB_COLUMNS} FROM print_jobs WHERE receipt_id = ? ORDER BY created_at, rowid"
        ))
        .bind(receipt.to_string())
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter().map(job).collect()
    }

    async fn open_receipts(
        &self,
        since: pos_domain::Timestamp,
    ) -> Result<Vec<pos_application::printing::WaitingReceipt>, QueryError> {
        let rows: Vec<JobRow> = sqlx::query_as(&format!(
            "SELECT {JOB_COLUMNS} FROM print_jobs AS j
             WHERE status IN ('queued', 'submitted', 'failed', 'unknown') AND created_at >= ?
               AND NOT EXISTS (SELECT 1 FROM print_jobs x WHERE x.receipt_id = j.receipt_id
                 AND (x.status = 'completed' OR (x.created_at, x.rowid) > (j.created_at, j.rowid)))
             ORDER BY created_at, rowid"
        ))
        .bind(since.as_millis())
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let job = job(row)?;
            let document =
                pos_application::queries::PrintQueries::receipt_document(self, job.receipt_id).await?;
            let number = document
                .and_then(|d| serde_json::from_str::<serde_json::Value>(&d).ok())
                .and_then(|d| Some(d.pointer("/meta/receiptNumber")?.as_str()?.to_owned()));
            out.push(pos_application::printing::WaitingReceipt {
                job,
                number: number.unwrap_or_default(),
            });
        }
        Ok(out)
    }

    async fn receipt_document(&self, receipt: ReceiptId) -> Result<Option<String>, QueryError> {
        let row: Option<Document> =
            sqlx::query_as("SELECT receipt_id, document_json, packed FROM receipts WHERE receipt_id = ?")
                .bind(receipt.to_string())
                .fetch_optional(self.db().readers())
                .await
                .map_err(q)?;
        Ok(row.map(document).transpose()?.map(|(_, text)| text))
    }
}

#[async_trait::async_trait]
impl pos_application::devices::DeviceQueries for SqliteStore {
    async fn devices(
        &self,
        register: pos_domain::RegisterId,
    ) -> Result<Vec<pos_application::records::DeviceRecord>, QueryError> {
        use pos_application::records::{DeviceKind, DeviceRecord};
        type Row = (
            String,
            String,
            String,
            String,
            String,
            String,
            bool,
            i64,
            i64,
            i64,
        );
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT device_id, register_id, kind, role, name, config_json, enabled, version, created_at, updated_at
             FROM devices WHERE register_id = ? ORDER BY kind, role",
        )
        .bind(register.to_string())
        .fetch_all(self.db().readers())
        .await
        .map_err(q)?;
        rows.into_iter()
            .map(
                |(id, reg, kind, role, name, config, enabled, version, created, updated)| {
                    Ok(DeviceRecord {
                        device_id: id.parse().map_err(q)?,
                        register_id: reg.parse().map_err(q)?,
                        kind: DeviceKind::parse(&kind)
                            .ok_or_else(|| QueryError(format!("unknown device kind {kind:?}")))?,
                        role,
                        name,
                        config: serde_json::from_str(&config).map_err(q)?,
                        enabled,
                        version: u64::try_from(version).map_err(q)?,
                        created_at: pos_domain::Timestamp::from_millis(created),
                        updated_at: pos_domain::Timestamp::from_millis(updated),
                    })
                },
            )
            .collect()
    }
}
