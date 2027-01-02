//! Audit rows for backups and restores (E19-T03) and the full data export (E19-T04). The backup files themselves are written by
//! the local database (`pos_local_db::backup`); this records who made or restored one.

use crate::audit::{self, AuditEntry};
use crate::context::{AppError, CommandContext};
use crate::devices::SwitchablePrinter;
use crate::printing::print_slip;
use crate::queries::ReceiptQueries;
use crate::{LocalStore, OutboxDraft, WriteSet};
use pos_device_ports::PrintResult;
use pos_domain::{ErrorCode, Permission};
use std::sync::Arc;

pub struct BackupAudit {
    pub store: Arc<dyn LocalStore>,
}

impl BackupAudit {
    async fn record(
        &self,
        ctx: &CommandContext,
        action: audit::AuditAction,
        file: &str,
        metadata: serde_json::Value,
    ) -> Result<(), AppError> {
        let ids = ctx.ids.as_ref();
        let entry = AuditEntry::new(ids, action, "backup", file).with_metadata(metadata);
        let set = WriteSet::builder(ctx.write_context())
            .outbox(OutboxDraft::audit_recorded(ids, &entry)?)
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        Ok(())
    }

    /// The owner made a backup (`backup.created`). Automatic ones are not audited: they are
    /// listed with their reason on the backups page.
    pub async fn created(&self, ctx: &CommandContext, file: &str, sales: i64) -> Result<(), AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        self.record(
            ctx,
            audit::BACKUP_CREATED,
            file,
            serde_json::json!({ "file": file, "sales": sales }),
        )
        .await
    }

    /// The owner took a backup away as a file (`backup.copied`): the name it was given, never the
    /// folder or the app it went to.
    pub async fn copied(&self, ctx: &CommandContext, file: &str, name: &str) -> Result<(), AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        self.record(
            ctx,
            audit::BACKUP_COPIED,
            file,
            serde_json::json!({ "file": file, "as": name }),
        )
        .await
    }

    /// Written into the restored database (`backup.restored`): which backup, when it was
    /// made, and the copy kept of the database it replaced.
    pub async fn restored(
        &self,
        ctx: &CommandContext,
        file: &str,
        backup_created_at: i64,
        kept: Option<&str>,
    ) -> Result<(), AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        self.record(
            ctx,
            audit::BACKUP_RESTORED,
            file,
            serde_json::json!({ "file": file, "backupCreatedAt": backup_created_at, "kept": kept }),
        )
        .await
    }

    /// Written into a till's database that came back without anyone signed in: on a new device
    /// with the recovery key, or in place of a damaged one with an owner's PIN.
    pub async fn brought_back(
        &self,
        ctx: &CommandContext,
        file: &str,
        about: serde_json::Value,
    ) -> Result<(), AppError> {
        self.record(ctx, audit::BACKUP_RESTORED, file, about).await
    }

    /// The owner wrote down how the shop is set up, for another shop (`data.setup_saved`).
    pub async fn setup_saved(
        &self,
        ctx: &CommandContext,
        file: &str,
        products: u32,
        costs: bool,
    ) -> Result<(), AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        let ids = ctx.ids.as_ref();
        let entry = AuditEntry::new(ids, audit::SETUP_SAVED, "data_export", file)
            .with_metadata(serde_json::json!({ "file": file, "products": products, "costs": costs }));
        let set = WriteSet::builder(ctx.write_context())
            .outbox(OutboxDraft::audit_recorded(ids, &entry)?)
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        Ok(())
    }

    /// The owner exported all the business's data (`data.exported`): the file's name (never
    /// its folder), the tables and the rows.
    pub async fn data_exported(
        &self,
        ctx: &CommandContext,
        file: &str,
        tables: usize,
        rows: u64,
        locked: bool,
    ) -> Result<(), AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        let ids = ctx.ids.as_ref();
        let entry = AuditEntry::new(ids, audit::DATA_EXPORTED, "data_export", file).with_metadata(
            serde_json::json!({ "file": file, "tables": tables, "rows": rows, "locked": locked }),
        );
        let set = WriteSet::builder(ctx.write_context())
            .outbox(OutboxDraft::audit_recorded(ids, &entry)?)
            .audit(entry)
            .build()?;
        self.store.apply(set).await?;
        Ok(())
    }

    /// The owner looked at the database recovery key (ADR-023). The key itself is never
    /// recorded, here or below; its number tells which one it was.
    pub async fn recovery_key_viewed(&self, ctx: &CommandContext, number: &str) -> Result<(), AppError> {
        self.key(
            ctx,
            audit::SECURITY_RECOVERY_KEY_VIEWED,
            serde_json::json!({ "key": number }),
        )
        .await
    }

    /// The owner had a new recovery key made.
    pub async fn recovery_key_changed(
        &self,
        ctx: &CommandContext,
        old: &str,
        new: &str,
    ) -> Result<(), AppError> {
        let about = serde_json::json!({ "from": old, "to": new });
        self.key(ctx, audit::SECURITY_RECOVERY_KEY_CHANGED, about).await
    }

    async fn key(
        &self,
        ctx: &CommandContext,
        action: audit::AuditAction,
        about: serde_json::Value,
    ) -> Result<(), AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        self.record(ctx, action, "database", about).await
    }

    /// Prints the sheet with the recovery key on the receipt printer. It needs a real one: what
    /// stands in for a printer that is not there writes what it gets into a file.
    pub async fn print_key_sheet(
        &self,
        ctx: &CommandContext,
        printer: &SwitchablePrinter,
        receipts: &dyn ReceiptQueries,
        sheet: &pos_receipts::key_sheet::KeySheet,
        number: &str,
    ) -> Result<PrintResult, AppError> {
        ctx.authorize(Permission::SettingsEdit)?;
        if !printer.is_configured() {
            return Err(AppError::Validation(
                "no receipt printer is set up".into(),
                ErrorCode::DeviceUnavailable,
            ));
        }
        self.key(
            ctx,
            audit::SECURITY_RECOVERY_KEY_PRINTED,
            serde_json::json!({ "key": number }),
        )
        .await?;
        print_slip(printer, receipts, ctx, "recovery-key", |columns| {
            pos_receipts::key_sheet::lines(sheet, columns)
        })
        .await
    }
}
