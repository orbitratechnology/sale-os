//! The single write path (ADR-008).
//!
//! Every business mutation goes through one shape:
//! use case → domain decisions → [`WriteSet`] → [`LocalStore::apply`], which runs one
//! `BEGIN IMMEDIATE` transaction. A `WriteSet` can only be obtained from
//! [`WriteSetBuilder::build`], which rejects sets that break the invariants:
//!
//! - at least one audit entry;
//! - every syncable record has an outbox event for the same aggregate, carrying the right
//!   `base_version` (ADR-009, ADR-011);
//! - record versions are bumped by exactly one;
//! - event IDs and number slots are unique, and audit links point at events in the set.
//!
//! The store fills in envelope fields (business/location/register, `local_sequence`,
//! `occurred_at`) and allocates register-local numbers inside the transaction.

use crate::audit::AuditEntry;
use crate::records::{
    AggregateRef, BusinessRecord, DeviceIdentity, LocationRecord, RegisterRecord, SessionEnd, SettingRecord,
    StaffRecord, TaxCategoryRecord, TaxRateRecord, ThrottleRecord,
};
use pos_domain::{
    BusinessId, ErrorCode, EventId, HasErrorCode, IdGenerator, LocationId, RegisterId, SessionId, Timestamp,
    UserId,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// Who, where and when, for every row in the set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteContext {
    pub business_id: BusinessId,
    pub location_id: LocationId,
    pub register_id: RegisterId,
    /// `None` only for system actions (setup before the owner exists, sync, migrations).
    pub actor: Option<UserId>,
    pub occurred_at: Timestamp,
}

/// Register-local human-readable number sequences (docs/backlog/04, `register_counters`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Counter {
    Receipt,
    Return,
    InventoryDocument,
}

impl Counter {
    pub const fn column_name(self) -> &'static str {
        match self {
            Counter::Receipt => "receipt_seq",
            Counter::Return => "return_seq",
            Counter::InventoryDocument => "inventory_doc_seq",
        }
    }
}

/// Names a number allocated inside the transaction, so records in the same set can use it
/// and the caller can read it from [`AppliedWriteSet::numbers`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NumberSlot(pub &'static str);

/// A record write. Upserts carry the version the caller based its edit on
/// (`None` = the record must not exist yet), checked inside the transaction (ADR-011).
#[derive(Clone, Debug, PartialEq)]
pub enum WriteOp {
    PutBusiness {
        record: BusinessRecord,
        expected_version: Option<u64>,
    },
    PutLocation {
        record: LocationRecord,
        expected_version: Option<u64>,
    },
    PutRegister {
        record: RegisterRecord,
        expected_version: Option<u64>,
    },
    PutSetting {
        record: SettingRecord,
        expected_version: Option<u64>,
    },
    AllocateNumber {
        counter: Counter,
        slot: NumberSlot,
    },
    PutStaff {
        record: StaffRecord,
        expected_version: Option<u64>,
    },
    PutTaxRate {
        record: TaxRateRecord,
        expected_version: Option<u64>,
    },
    PutCategory {
        record: crate::records::CategoryRecord,
        expected_version: Option<u64>,
    },
    /// The whole product aggregate (product + variants + barcodes), ADR-019.
    PutProduct {
        product: pos_domain::catalog::Product,
        business_id: BusinessId,
        expected_version: Option<u64>,
    },
    PutDeal {
        deal: pos_domain::deals::Deal,
        business_id: BusinessId,
        expected_version: Option<u64>,
    },
    PutTaxCategory {
        record: TaxCategoryRecord,
        expected_version: Option<u64>,
    },
    /// Binds this installation to its register, once (E04-T01). Local only.
    SetDeviceIdentity(DeviceIdentity),
    /// The whole draft cart (E09-T01). Local only, never synced (ADR-009).
    /// `expected_revision` is the stored revision the change was based on, `None` for a cart
    /// that was never saved. A stale write fails with `CartRevisionMismatch` instead of
    /// overwriting a concurrent change (a lost scan).
    PutCart {
        cart: pos_domain::cart::Cart,
        opened_by: UserId,
        expected_revision: Option<u64>,
    },
    /// A completed sale (E09-T08): header, lines, tenders and their first status events. Its
    /// receipt number comes from `receipt_slot`, allocated earlier in the same set.
    ///
    /// The sale joins the register's open cash session, looked up inside the transaction (so
    /// a close cannot slip in between). With `require_cash_session` and no open session it
    /// fails with `CashSessionRequired`.
    InsertSale {
        sale: pos_domain::sale::SaleSnapshot,
        receipt_slot: NumberSlot,
        require_cash_session: bool,
    },
    /// Stock movements (E11-T01), with the balance projection updated in the same
    /// transaction. Part of the fact named by `aggregate` (e.g. the sale).
    AppendMovements {
        movements: Vec<pos_domain::inventory::StockMovement>,
        aggregate: AggregateRef,
    },
    /// An immutable receipt document (E13-T02), stored as JSON. With `receipt_slot`, the
    /// store fills `meta.receiptNumber` and `barcode` from the number a sale in the same set
    /// was given.
    InsertReceipt {
        receipt_id: pos_domain::ReceiptId,
        source_type: &'static str,
        source_id: String,
        content_version: u32,
        document: serde_json::Value,
        receipt_slot: Option<NumberSlot>,
    },
    /// A completed return (E12-T02): header, lines and refunds. Its number comes from
    /// `number_slot` (the Return counter) and is reported like a receipt number, so the
    /// event and the return receipt can carry it. RET-004 is checked again inside the
    /// transaction: two returns of the last unit cannot both succeed.
    /// Like a sale, it joins the open cash session (cash refunds leave that drawer).
    InsertReturn {
        ret: pos_domain::returns::ReturnSnapshot,
        number_slot: NumberSlot,
        require_cash_session: bool,
    },
    /// A posted inventory document's header (E11-T02/T03); its movements go in an
    /// `AppendMovements` op in the same set. Its `{register}-IN-{seq:06}` number comes from
    /// `number_slot` (the InventoryDocument counter) and is reported like a receipt number.
    InsertInventoryDocument {
        doc: pos_domain::stock_docs::DocumentSnapshot,
        number_slot: NumberSlot,
    },
    /// Switches this installation's register mode (PRD §7.1 step 9), only if it is still
    /// `from` (else `ModeChanged`). Local only: each sale records its own mode.
    SetRegisterMode {
        from: crate::records::RegisterMode,
        to: crate::records::RegisterMode,
    },
    /// Recomputes every stock balance from the movements (E11-T06, INV-004). Local only:
    /// balances are a projection; the movements are the record.
    RebuildStockBalances,
    /// Opens the register's cash session (E15-T02). Fails with `CashSessionAlreadyOpen` if
    /// one is open. The store gives it the next `{register}-Z-{seq:04}` number, reported in
    /// `receipt_numbers` under `number_slot`.
    OpenCashSession {
        session: pos_domain::cash::OpenedSession,
        number_slot: NumberSlot,
    },
    /// Closes the session, once. The store recomputes the totals from the sales and returns
    /// in it inside the transaction; if they differ from `closed.totals` (a sale landed in
    /// between) it fails with `CashSessionChanged` and nothing is written.
    CloseCashSession {
        closed: pos_domain::cash::ClosedSession,
    },
    /// Records cash moved without a sale. Fails with `CashSessionNotOpen` unless its session is
    /// this register's open one.
    /// Counts a payment of a finished sale as what it was.
    CorrectPayment {
        correction: pos_domain::cash::PaymentCorrection,
    },
    RecordCashMovement {
        movement: pos_domain::cash::CashMovement,
    },
    /// Records a tax invoice (D-02): the store gives it the register's next sequence and the
    /// number `{prefix}{register code}_{seq:05}`, reported in `receipt_numbers` under
    /// `number_slot` (so its document, inserted after it, carries the number).
    InsertTaxInvoice {
        invoice: crate::records::TaxInvoiceRecord,
        number_slot: NumberSlot,
    },
    /// Creates or replaces a device attached to this till (local only, ADR-024).
    PutDevice(crate::records::DeviceRecord),
    /// Removes a device from this till.
    RemoveDevice(pos_domain::DeviceId),
    /// Creates or updates a print job and appends its state change to `print_job_events`
    /// (E13-T06). Local only.
    /// This till's photo of a product; `None` takes it away. Local only for now (CAT-010).
    PutProductPhoto {
        product_id: pos_domain::ProductId,
        jpeg: Option<Vec<u8>>,
    },
    /// The shop's logo; `None` takes it away. Local only.
    PutLogo(Option<Vec<u8>>),
    /// A picture for the customer's screen; `None` takes it away. Local only.
    PutDisplayPicture {
        picture_id: uuid::Uuid,
        jpeg: Option<Vec<u8>>,
    },
    PutPrintJob {
        job: crate::records::PrintJobRecord,
        detail: serde_json::Value,
    },
    /// A kitchen ticket, or how far it has got. What it says never changes. Local only.
    PutKitchenTicket(crate::records::KitchenTicketRecord),
    /// The next order number of the day. Fails with `CartRevisionMismatch` if another order took it
    /// meanwhile.
    TakeOrderNumber {
        business_date: pos_domain::BusinessDate,
        number: u32,
    },
    /// Sets the open cart aside (POS-012): `open` → `parked` with its label, if its revision
    /// is still `expected_revision`. The lines stay.
    ParkCart {
        cart_id: pos_domain::CartId,
        expected_revision: u64,
        label: Option<String>,
        parked_by: UserId,
    },
    /// Makes a parked cart the open one again (POS-012). Fails with `CartRevisionMismatch` if
    /// it is no longer parked (resumed or discarded at the same time).
    ResumeCart {
        cart_id: pos_domain::CartId,
    },
    /// Voids a parked cart without resuming it (POS-012). Fails with `CartRevisionMismatch`
    /// if it is no longer parked.
    DiscardParkedCart {
        cart_id: pos_domain::CartId,
        reason: String,
    },
    /// Gives a parked cart its label, or takes it away. Fails with `CartRevisionMismatch` if it is
    /// no longer parked.
    LabelParkedCart {
        cart_id: pos_domain::CartId,
        label: Option<String>,
    },
    /// Closes the open cart a sale was made from. Fails with `CartRevisionMismatch` if the
    /// cart changed since `expected_revision`.
    CloseCart {
        cart_id: pos_domain::CartId,
        sale_id: pos_domain::SaleId,
        expected_revision: u64,
    },
    /// Marks a scan delivery as processed (E07-T02, BAR-007). Fails with `ScanAlreadySeen`
    /// if it was. The store keeps the last 500 per register.
    RecordScanEvent {
        scan_event_id: pos_domain::ScanEventId,
    },
    /// Creates or replaces an import job (E06-T07; local staging, never synced).
    PutImportJob(crate::records::ImportJobRecord),
    /// Creates or replaces rows of an import job.
    PutImportRows {
        job_id: pos_domain::ImportJobId,
        rows: Vec<crate::records::ImportRowRecord>,
    },
    /// Device-local login throttle (never synced).
    PutLoginThrottle(ThrottleRecord),
    /// Device-local session start.
    StartSession {
        session_id: SessionId,
        user_id: UserId,
    },
    /// Device-local session end (only if still open).
    EndSession {
        session_id: SessionId,
        reason: SessionEnd,
    },
    /// Marks an open sync conflict resolved, with the choices made (E18-T02; local only: the
    /// resolution travels as the aggregate's new event). Fails if it is no longer open.
    ResolveConflict {
        conflict_id: String,
        resolution: serde_json::Value,
    },
    /// Stores a payment attempt (E10-T02) and appends the change to `payment_attempt_events`.
    /// `expected` is the status the change was based on: `None` inserts a new attempt;
    /// otherwise the stored attempt must still have that status and be unused, or it fails
    /// with `PaymentAttemptChanged` (a concurrent poll got there first). Local only: see
    /// [`crate::payments`].
    PutPaymentAttempt {
        attempt: pos_domain::payment::PaymentAttempt,
        expected: Option<pos_domain::payment::AttemptStatus>,
        source: crate::records::AttemptEventSource,
        detail: serde_json::Value,
    },
    /// Links an approved attempt to the tender of the sale in the same set (which must come
    /// earlier in the set) and records the attempt's provider on the tender. Checked again
    /// inside the transaction: the attempt must still be approved by `approved_by`, unused,
    /// a sale payment for `cart_id` on this register, for exactly `amount`; otherwise it fails
    /// with `PaymentAttemptUnusable`.
    UsePaymentAttempt {
        attempt_id: pos_domain::PaymentAttemptId,
        tender_id: pos_domain::TenderId,
        cart_id: pos_domain::CartId,
        amount: pos_domain::Money,
        approved_by: &'static str,
    },
    /// Fails with `PaymentUnresolved` if the cart has a card payment whose outcome is open
    /// (pending, reconciliation required) or an approval no sale has used. Every sale checks
    /// it, after its own attempts are used, so a card cannot be charged for a cart that is
    /// then paid another way.
    CheckCartPayments {
        cart_id: pos_domain::CartId,
    },
}

/// How an op relates to sync.
enum SyncKind {
    /// Versioned master data: the version it writes and the version it expects (ADR-011).
    Master {
        aggregate: AggregateRef,
        version: u64,
        expected: Option<u64>,
    },
    /// An immutable fact: needs an outbox event, never versioned.
    Fact { aggregate: AggregateRef },
    /// Local only (draft carts, number allocation): no outbox event (ADR-009).
    LocalOnly,
}

impl WriteOp {
    fn sync(&self) -> SyncKind {
        let master = |aggregate, version, expected| SyncKind::Master {
            aggregate,
            version,
            expected,
        };
        match self {
            WriteOp::PutBusiness {
                record,
                expected_version,
            } => master(record.aggregate(), record.version, *expected_version),
            WriteOp::PutLocation {
                record,
                expected_version,
            } => master(record.aggregate(), record.version, *expected_version),
            WriteOp::PutRegister {
                record,
                expected_version,
            } => master(record.aggregate(), record.version, *expected_version),
            WriteOp::PutSetting {
                record,
                expected_version,
            } => master(record.aggregate(), record.version, *expected_version),
            WriteOp::PutStaff {
                record,
                expected_version,
            } => master(record.aggregate(), record.version, *expected_version),
            WriteOp::PutTaxRate {
                record,
                expected_version,
            } => master(record.aggregate(), record.version, *expected_version),
            WriteOp::PutCategory {
                record,
                expected_version,
            } => master(record.aggregate(), record.version, *expected_version),
            WriteOp::PutProduct {
                product,
                expected_version,
                ..
            } => master(product_aggregate(product), product.version, *expected_version),
            WriteOp::PutDeal {
                deal,
                expected_version,
                ..
            } => master(deal_aggregate(deal), deal.version, *expected_version),
            WriteOp::PutTaxCategory {
                record,
                expected_version,
            } => master(record.aggregate(), record.version, *expected_version),
            WriteOp::InsertSale { sale, .. } => SyncKind::Fact {
                aggregate: sale_aggregate(sale.id),
            },
            WriteOp::InsertReturn { ret, .. } => SyncKind::Fact {
                aggregate: return_aggregate(ret.id),
            },
            WriteOp::InsertInventoryDocument { doc, .. } => SyncKind::Fact {
                aggregate: inventory_document_aggregate(doc.id),
            },
            WriteOp::OpenCashSession { session, .. } => SyncKind::Fact {
                aggregate: cash_session_aggregate(session.id),
            },
            WriteOp::CloseCashSession { closed } => SyncKind::Fact {
                aggregate: cash_session_aggregate(closed.id),
            },
            WriteOp::CorrectPayment { correction } => SyncKind::Fact {
                aggregate: sale_aggregate(correction.sale_id),
            },
            WriteOp::InsertTaxInvoice { invoice, .. } => SyncKind::Fact {
                aggregate: sale_aggregate(invoice.sale_id),
            },
            WriteOp::RecordCashMovement { movement } => SyncKind::Fact {
                aggregate: cash_session_aggregate(movement.session_id),
            },
            WriteOp::AppendMovements { aggregate, .. } => SyncKind::Fact {
                aggregate: aggregate.clone(),
            },
            WriteOp::AllocateNumber { .. }
            | WriteOp::RebuildStockBalances
            | WriteOp::SetRegisterMode { .. }
            | WriteOp::PutPrintJob { .. }
            | WriteOp::PutKitchenTicket(_)
            | WriteOp::TakeOrderNumber { .. }
            | WriteOp::PutProductPhoto { .. }
            | WriteOp::PutLogo(_)
            | WriteOp::PutDisplayPicture { .. }
            | WriteOp::PutDevice(_)
            | WriteOp::RemoveDevice(_)
            | WriteOp::CloseCart { .. }
            | WriteOp::ParkCart { .. }
            | WriteOp::ResumeCart { .. }
            | WriteOp::DiscardParkedCart { .. }
            | WriteOp::LabelParkedCart { .. }
            | WriteOp::InsertReceipt { .. }
            | WriteOp::PutLoginThrottle(_)
            | WriteOp::SetDeviceIdentity(_)
            | WriteOp::PutCart { .. }
            | WriteOp::RecordScanEvent { .. }
            | WriteOp::PutImportJob(_)
            | WriteOp::PutImportRows { .. }
            | WriteOp::StartSession { .. }
            | WriteOp::EndSession { .. }
            | WriteOp::ResolveConflict { .. }
            | WriteOp::PutPaymentAttempt { .. }
            | WriteOp::UsePaymentAttempt { .. }
            | WriteOp::CheckCartPayments { .. } => SyncKind::LocalOnly,
        }
    }
}

/// Aggregate identity of an inventory document.
pub fn inventory_document_aggregate(id: pos_domain::InventoryDocumentId) -> AggregateRef {
    AggregateRef {
        aggregate_type: "inventory_document",
        aggregate_id: id.to_string(),
    }
}

/// Aggregate identity of a deal.
pub fn deal_aggregate(deal: &pos_domain::deals::Deal) -> AggregateRef {
    AggregateRef {
        aggregate_type: "deal",
        aggregate_id: deal.id.to_string(),
    }
}

/// Aggregate identity of a cash session.
pub fn cash_session_aggregate(id: pos_domain::CashSessionId) -> AggregateRef {
    AggregateRef {
        aggregate_type: "cash_session",
        aggregate_id: id.to_string(),
    }
}

/// Aggregate identity of a return.
pub fn return_aggregate(id: pos_domain::ReturnId) -> AggregateRef {
    AggregateRef {
        aggregate_type: "return",
        aggregate_id: id.to_string(),
    }
}

/// Aggregate identity of a sale.
pub fn sale_aggregate(id: pos_domain::SaleId) -> AggregateRef {
    AggregateRef {
        aggregate_type: "sale",
        aggregate_id: id.to_string(),
    }
}

/// Aggregate identity of a product.
pub fn product_aggregate(p: &pos_domain::catalog::Product) -> AggregateRef {
    AggregateRef {
        aggregate_type: "product",
        aggregate_id: p.id.to_string(),
    }
}

/// An outbox event before the store assigns its envelope (docs/backlog/07 §4).
#[derive(Clone, Debug, PartialEq)]
pub struct OutboxDraft {
    pub event_id: EventId,
    pub event_type: &'static str,
    pub schema_version: u32,
    pub aggregate: AggregateRef,
    /// Master data only (ADR-011): the version the edit was based on; 0 for a create.
    pub base_version: Option<u64>,
    pub payload: serde_json::Value,
    /// Set when the payload needs a number allocated in the same transaction: the store
    /// writes the sequence and the number into the payload from this slot, under
    /// `number_keys` (`receiptSeq` / `receiptNumber` unless said otherwise).
    pub receipt_slot: Option<NumberSlot>,
    pub number_keys: (&'static str, &'static str),
}

impl OutboxDraft {
    /// Asks the store to fill in the receipt number allocated for `slot` (E09-T08: the
    /// number only exists inside the transaction, and the event must carry it).
    pub fn with_receipt_number(mut self, slot: NumberSlot) -> Self {
        self.receipt_slot = Some(slot);
        self
    }

    /// Like [`Self::with_receipt_number`], under other keys (e.g. `documentSeq`/`documentNo`).
    pub fn with_number(mut self, slot: NumberSlot, seq_key: &'static str, number_key: &'static str) -> Self {
        self.receipt_slot = Some(slot);
        self.number_keys = (seq_key, number_key);
        self
    }

    pub fn new(
        ids: &dyn IdGenerator,
        event_type: &'static str,
        schema_version: u32,
        aggregate: AggregateRef,
        base_version: Option<u64>,
        payload: &impl Serialize,
    ) -> Result<Self, WriteSetError> {
        let payload = serde_json::to_value(payload).map_err(|e| WriteSetError::Payload(e.to_string()))?;
        Ok(Self {
            event_id: EventId::generate(ids),
            event_type,
            schema_version,
            aggregate,
            base_version,
            payload,
            receipt_slot: None,
            number_keys: ("receiptSeq", "receiptNumber"),
        })
    }

    fn master(
        ids: &dyn IdGenerator,
        event_type: &'static str,
        aggregate: AggregateRef,
        version: u64,
        payload: &impl Serialize,
    ) -> Result<Self, WriteSetError> {
        Self::new(
            ids,
            event_type,
            1,
            aggregate,
            Some(version.saturating_sub(1)),
            payload,
        )
    }

    pub fn business_updated(ids: &dyn IdGenerator, r: &BusinessRecord) -> Result<Self, WriteSetError> {
        Self::master(ids, "business.updated", r.aggregate(), r.version, r)
    }
    pub fn location_upserted(ids: &dyn IdGenerator, r: &LocationRecord) -> Result<Self, WriteSetError> {
        Self::master(ids, "location.upserted", r.aggregate(), r.version, r)
    }
    pub fn register_upserted(ids: &dyn IdGenerator, r: &RegisterRecord) -> Result<Self, WriteSetError> {
        Self::master(ids, "register.upserted", r.aggregate(), r.version, r)
    }
    pub fn setting_updated(ids: &dyn IdGenerator, r: &SettingRecord) -> Result<Self, WriteSetError> {
        Self::master(ids, "setting.updated", r.aggregate(), r.version, r)
    }
    pub fn product_upserted(
        ids: &dyn IdGenerator,
        p: &pos_domain::catalog::Product,
    ) -> Result<Self, WriteSetError> {
        Self::master(ids, "product.upserted", product_aggregate(p), p.version, p)
    }
    pub fn category_upserted(
        ids: &dyn IdGenerator,
        r: &crate::records::CategoryRecord,
    ) -> Result<Self, WriteSetError> {
        Self::master(ids, "category.upserted", r.aggregate(), r.version, r)
    }
    pub fn tax_rate_upserted(ids: &dyn IdGenerator, r: &TaxRateRecord) -> Result<Self, WriteSetError> {
        Self::master(ids, "tax_rate.upserted", r.aggregate(), r.version, r)
    }
    pub fn deal_upserted(
        ids: &dyn IdGenerator,
        deal: &pos_domain::deals::Deal,
    ) -> Result<Self, WriteSetError> {
        Self::master(ids, "deal.upserted", deal_aggregate(deal), deal.version, deal)
    }
    pub fn tax_category_upserted(
        ids: &dyn IdGenerator,
        r: &TaxCategoryRecord,
    ) -> Result<Self, WriteSetError> {
        Self::master(ids, "tax_category.upserted", r.aggregate(), r.version, r)
    }
    pub fn staff_upserted(ids: &dyn IdGenerator, r: &StaffRecord) -> Result<Self, WriteSetError> {
        Self::master(ids, "staff.upserted", r.aggregate(), r.version, r)
    }
    /// A standalone audit entry that must reach the cloud (login failures, lockouts...).
    pub fn audit_recorded(ids: &dyn IdGenerator, entry: &AuditEntry) -> Result<Self, WriteSetError> {
        let aggregate = AggregateRef {
            aggregate_type: "audit",
            aggregate_id: entry.audit_id.to_string(),
        };
        let payload = serde_json::json!({
            "auditId": entry.audit_id,
            "action": entry.action,
            "entityType": entry.entity_type,
            "entityId": entry.entity_id,
            "metadata": entry.metadata,
        });
        Self::new(ids, "audit.recorded", 1, aggregate, None, &payload)
    }
}

/// Why a set of writes is not acceptable. These are programming errors in a use case, not
/// operator errors, so they map to `INTERNAL`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WriteSetError {
    #[error("a write set must contain at least one audit entry")]
    MissingAudit,
    #[error("syncable record {0:?} has no outbox event in the same write set")]
    MissingOutbox(AggregateRef),
    #[error("outbox event for {aggregate:?} has base_version {actual:?}, expected {expected:?}")]
    BaseVersionMismatch {
        aggregate: AggregateRef,
        expected: Option<u64>,
        actual: Option<u64>,
    },
    #[error("record {aggregate:?} must be written at version {expected}, got {actual}")]
    VersionNotIncremented {
        aggregate: AggregateRef,
        expected: u64,
        actual: u64,
    },
    #[error("duplicate event id {0}")]
    DuplicateEventId(EventId),
    #[error("duplicate number slot {0:?}")]
    DuplicateSlot(NumberSlot),
    #[error("audit entry links to event {0}, which is not in this write set")]
    DanglingAuditLink(EventId),
    #[error("write set touches business {found}, but the context is business {expected}")]
    ForeignBusiness { expected: BusinessId, found: BusinessId },
    #[error("payload could not be serialised: {0}")]
    Payload(String),
}

impl HasErrorCode for WriteSetError {
    fn error_code(&self) -> ErrorCode {
        ErrorCode::Internal
    }
}

/// A validated set of writes. Obtainable only through [`WriteSetBuilder::build`].
#[derive(Clone, Debug, PartialEq)]
pub struct WriteSet {
    context: WriteContext,
    ops: Vec<WriteOp>,
    outbox: Vec<OutboxDraft>,
    audit: Vec<AuditEntry>,
    replay: Option<Replay>,
}

/// E19-T03: this write set re-creates, after a restore, an event the cloud already has from
/// this register. The store gives the allocated numbers their original values and writes
/// the original event (same id, sequence and payload, with the cloud's outcome) instead of
/// the draft, so the till is as it was when it made the event.
#[derive(Clone, Debug, PartialEq)]
pub struct Replay {
    pub event_id: EventId,
    pub local_sequence: u64,
    pub event_type: String,
    /// The payload as the cloud received it.
    pub payload: serde_json::Value,
    /// `applied`, `conflict` or `rejected`: the event's outbox status.
    pub status: &'static str,
    /// The numbers the event was given, per counter.
    pub numbers: Vec<(Counter, u64)>,
}

impl WriteSet {
    pub fn builder(context: WriteContext) -> WriteSetBuilder {
        WriteSetBuilder {
            context,
            ops: Vec::new(),
            outbox: Vec::new(),
            audit: Vec::new(),
            resolving: BTreeSet::new(),
            replay: None,
        }
    }
    pub fn context(&self) -> &WriteContext {
        &self.context
    }
    pub fn ops(&self) -> &[WriteOp] {
        &self.ops
    }
    pub fn outbox(&self) -> &[OutboxDraft] {
        &self.outbox
    }
    pub fn audit(&self) -> &[AuditEntry] {
        &self.audit
    }
    /// Set when this re-creates an event after a restore (E19-T03).
    pub fn replay(&self) -> Option<&Replay> {
        self.replay.as_ref()
    }
}

#[derive(Clone, Debug)]
pub struct WriteSetBuilder {
    context: WriteContext,
    ops: Vec<WriteOp>,
    outbox: Vec<OutboxDraft>,
    audit: Vec<AuditEntry>,
    /// Aggregates whose new version follows the cloud's, not the local one (E18-T02).
    resolving: BTreeSet<AggregateRef>,
    replay: Option<Replay>,
}

impl WriteSetBuilder {
    pub fn put_business(mut self, record: BusinessRecord, expected_version: Option<u64>) -> Self {
        self.ops.push(WriteOp::PutBusiness {
            record,
            expected_version,
        });
        self
    }
    pub fn put_location(mut self, record: LocationRecord, expected_version: Option<u64>) -> Self {
        self.ops.push(WriteOp::PutLocation {
            record,
            expected_version,
        });
        self
    }
    pub fn put_register(mut self, record: RegisterRecord, expected_version: Option<u64>) -> Self {
        self.ops.push(WriteOp::PutRegister {
            record,
            expected_version,
        });
        self
    }
    /// A write made elsewhere: a change to master data, read from its event.
    pub(crate) fn op(mut self, op: WriteOp) -> Self {
        self.ops.push(op);
        self
    }
    pub fn put_setting(mut self, record: SettingRecord, expected_version: Option<u64>) -> Self {
        self.ops.push(WriteOp::PutSetting {
            record,
            expected_version,
        });
        self
    }
    pub fn allocate_number(mut self, counter: Counter, slot: NumberSlot) -> Self {
        self.ops.push(WriteOp::AllocateNumber { counter, slot });
        self
    }
    pub fn put_staff(mut self, record: StaffRecord, expected_version: Option<u64>) -> Self {
        self.ops.push(WriteOp::PutStaff {
            record,
            expected_version,
        });
        self
    }
    pub fn put_product(
        mut self,
        product: pos_domain::catalog::Product,
        expected_version: Option<u64>,
    ) -> Self {
        let business_id = self.context.business_id;
        self.ops.push(WriteOp::PutProduct {
            product,
            business_id,
            expected_version,
        });
        self
    }
    pub fn put_deal(mut self, deal: pos_domain::deals::Deal, expected_version: Option<u64>) -> Self {
        let business_id = self.context.business_id;
        self.ops.push(WriteOp::PutDeal {
            deal,
            business_id,
            expected_version,
        });
        self
    }
    pub fn put_tax_rate(mut self, record: TaxRateRecord, expected_version: Option<u64>) -> Self {
        self.ops.push(WriteOp::PutTaxRate {
            record,
            expected_version,
        });
        self
    }
    pub fn put_category(
        mut self,
        record: crate::records::CategoryRecord,
        expected_version: Option<u64>,
    ) -> Self {
        self.ops.push(WriteOp::PutCategory {
            record,
            expected_version,
        });
        self
    }
    pub fn put_tax_category(mut self, record: TaxCategoryRecord, expected_version: Option<u64>) -> Self {
        self.ops.push(WriteOp::PutTaxCategory {
            record,
            expected_version,
        });
        self
    }
    pub fn put_cart(
        mut self,
        cart: pos_domain::cart::Cart,
        opened_by: UserId,
        expected_revision: Option<u64>,
    ) -> Self {
        self.ops.push(WriteOp::PutCart {
            cart,
            opened_by,
            expected_revision,
        });
        self
    }
    pub fn insert_sale(
        mut self,
        sale: pos_domain::sale::SaleSnapshot,
        receipt_slot: NumberSlot,
        require_cash_session: bool,
    ) -> Self {
        self.ops.push(WriteOp::InsertSale {
            sale,
            receipt_slot,
            require_cash_session,
        });
        self
    }
    pub fn insert_inventory_document(
        mut self,
        doc: pos_domain::stock_docs::DocumentSnapshot,
        number_slot: NumberSlot,
    ) -> Self {
        self.ops
            .push(WriteOp::InsertInventoryDocument { doc, number_slot });
        self
    }
    pub fn set_register_mode(
        mut self,
        from: crate::records::RegisterMode,
        to: crate::records::RegisterMode,
    ) -> Self {
        self.ops.push(WriteOp::SetRegisterMode { from, to });
        self
    }
    pub fn rebuild_stock_balances(mut self) -> Self {
        self.ops.push(WriteOp::RebuildStockBalances);
        self
    }
    pub fn open_cash_session(
        mut self,
        session: pos_domain::cash::OpenedSession,
        number_slot: NumberSlot,
    ) -> Self {
        self.ops.push(WriteOp::OpenCashSession { session, number_slot });
        self
    }
    pub fn close_cash_session(mut self, closed: pos_domain::cash::ClosedSession) -> Self {
        self.ops.push(WriteOp::CloseCashSession { closed });
        self
    }
    pub fn correct_payment(mut self, correction: pos_domain::cash::PaymentCorrection) -> Self {
        self.ops.push(WriteOp::CorrectPayment { correction });
        self
    }
    pub fn record_cash_movement(mut self, movement: pos_domain::cash::CashMovement) -> Self {
        self.ops.push(WriteOp::RecordCashMovement { movement });
        self
    }
    pub fn append_movements(
        mut self,
        movements: Vec<pos_domain::inventory::StockMovement>,
        aggregate: AggregateRef,
    ) -> Self {
        if !movements.is_empty() {
            self.ops.push(WriteOp::AppendMovements { movements, aggregate });
        }
        self
    }
    pub fn insert_receipt(
        mut self,
        receipt_id: pos_domain::ReceiptId,
        source: (&'static str, String),
        content_version: u32,
        document: serde_json::Value,
        receipt_slot: Option<NumberSlot>,
    ) -> Self {
        self.ops.push(WriteOp::InsertReceipt {
            receipt_id,
            source_type: source.0,
            source_id: source.1,
            content_version,
            document,
            receipt_slot,
        });
        self
    }
    pub fn insert_tax_invoice(
        mut self,
        invoice: crate::records::TaxInvoiceRecord,
        number_slot: NumberSlot,
    ) -> Self {
        self.ops.push(WriteOp::InsertTaxInvoice { invoice, number_slot });
        self
    }
    pub fn put_device(mut self, device: crate::records::DeviceRecord) -> Self {
        self.ops.push(WriteOp::PutDevice(device));
        self
    }
    pub fn remove_device(mut self, device: pos_domain::DeviceId) -> Self {
        self.ops.push(WriteOp::RemoveDevice(device));
        self
    }
    pub fn put_product_photo(mut self, product_id: pos_domain::ProductId, jpeg: Option<Vec<u8>>) -> Self {
        self.ops.push(WriteOp::PutProductPhoto { product_id, jpeg });
        self
    }
    pub fn put_logo(mut self, png: Option<Vec<u8>>) -> Self {
        self.ops.push(WriteOp::PutLogo(png));
        self
    }
    pub fn put_display_picture(mut self, picture_id: uuid::Uuid, jpeg: Option<Vec<u8>>) -> Self {
        self.ops.push(WriteOp::PutDisplayPicture { picture_id, jpeg });
        self
    }
    pub fn put_print_job(mut self, job: crate::records::PrintJobRecord, detail: serde_json::Value) -> Self {
        self.ops.push(WriteOp::PutPrintJob { job, detail });
        self
    }
    pub fn put_kitchen_ticket(mut self, ticket: crate::records::KitchenTicketRecord) -> Self {
        self.ops.push(WriteOp::PutKitchenTicket(ticket));
        self
    }
    pub fn take_order_number(mut self, business_date: pos_domain::BusinessDate, number: u32) -> Self {
        self.ops.push(WriteOp::TakeOrderNumber {
            business_date,
            number,
        });
        self
    }
    pub fn insert_return(
        mut self,
        ret: pos_domain::returns::ReturnSnapshot,
        number_slot: NumberSlot,
        require_cash_session: bool,
    ) -> Self {
        self.ops.push(WriteOp::InsertReturn {
            ret,
            number_slot,
            require_cash_session,
        });
        self
    }
    pub fn park_cart(
        mut self,
        cart_id: pos_domain::CartId,
        expected_revision: u64,
        label: Option<String>,
        parked_by: UserId,
    ) -> Self {
        self.ops.push(WriteOp::ParkCart {
            cart_id,
            expected_revision,
            label,
            parked_by,
        });
        self
    }
    pub fn resume_cart(mut self, cart_id: pos_domain::CartId) -> Self {
        self.ops.push(WriteOp::ResumeCart { cart_id });
        self
    }
    pub fn label_parked_cart(mut self, cart_id: pos_domain::CartId, label: Option<String>) -> Self {
        self.ops.push(WriteOp::LabelParkedCart { cart_id, label });
        self
    }
    pub fn discard_parked_cart(mut self, cart_id: pos_domain::CartId, reason: String) -> Self {
        self.ops.push(WriteOp::DiscardParkedCart { cart_id, reason });
        self
    }
    pub fn close_cart(
        mut self,
        cart_id: pos_domain::CartId,
        sale_id: pos_domain::SaleId,
        expected_revision: u64,
    ) -> Self {
        self.ops.push(WriteOp::CloseCart {
            cart_id,
            sale_id,
            expected_revision,
        });
        self
    }
    pub fn record_scan(mut self, scan_event_id: pos_domain::ScanEventId) -> Self {
        self.ops.push(WriteOp::RecordScanEvent { scan_event_id });
        self
    }

    pub fn put_import_job(mut self, job: crate::records::ImportJobRecord) -> Self {
        self.ops.push(WriteOp::PutImportJob(job));
        self
    }

    pub fn put_import_rows(
        mut self,
        job_id: pos_domain::ImportJobId,
        rows: Vec<crate::records::ImportRowRecord>,
    ) -> Self {
        self.ops.push(WriteOp::PutImportRows { job_id, rows });
        self
    }
    pub fn set_device_identity(mut self, identity: DeviceIdentity) -> Self {
        self.ops.push(WriteOp::SetDeviceIdentity(identity));
        self
    }
    pub fn put_login_throttle(mut self, record: ThrottleRecord) -> Self {
        self.ops.push(WriteOp::PutLoginThrottle(record));
        self
    }
    pub fn start_session(mut self, session_id: SessionId, user_id: UserId) -> Self {
        self.ops.push(WriteOp::StartSession { session_id, user_id });
        self
    }
    pub fn end_session(mut self, session_id: SessionId, reason: SessionEnd) -> Self {
        self.ops.push(WriteOp::EndSession { session_id, reason });
        self
    }
    pub fn put_payment_attempt(
        mut self,
        attempt: pos_domain::payment::PaymentAttempt,
        expected: Option<pos_domain::payment::AttemptStatus>,
        source: crate::records::AttemptEventSource,
        detail: serde_json::Value,
    ) -> Self {
        self.ops.push(WriteOp::PutPaymentAttempt {
            attempt,
            expected,
            source,
            detail,
        });
        self
    }
    pub fn use_payment_attempt(
        mut self,
        attempt: &pos_domain::payment::PaymentAttempt,
        tender_id: pos_domain::TenderId,
        approved_by: &'static str,
    ) -> Self {
        self.ops.push(WriteOp::UsePaymentAttempt {
            attempt_id: attempt.id(),
            tender_id,
            cart_id: attempt.cart_id(),
            amount: attempt.amount(),
            approved_by,
        });
        self
    }
    pub fn check_cart_payments(mut self, cart_id: pos_domain::CartId) -> Self {
        self.ops.push(WriteOp::CheckCartPayments { cart_id });
        self
    }
    pub fn outbox(mut self, draft: OutboxDraft) -> Self {
        self.outbox.push(draft);
        self
    }
    /// Any op (e.g. one built from a snapshot by `sync::inbound_master`).
    pub fn push(mut self, op: WriteOp) -> Self {
        self.ops.push(op);
        self
    }
    /// A conflict resolution (E18-T02): `aggregate`'s new version is the cloud's version + 1,
    /// which its event names as the base, whatever the local version was.
    pub fn resolving(mut self, aggregate: AggregateRef) -> Self {
        self.resolving.insert(aggregate);
        self
    }
    pub fn resolve_conflict(mut self, conflict_id: String, resolution: serde_json::Value) -> Self {
        self.ops.push(WriteOp::ResolveConflict {
            conflict_id,
            resolution,
        });
        self
    }
    pub fn audit(mut self, entry: AuditEntry) -> Self {
        self.audit.push(entry);
        self
    }

    /// Validates the ADR-008 invariants and returns the immutable set.
    /// Re-creates an event the cloud already has (E19-T03); the set must carry exactly one
    /// outbox draft, of the same event type.
    pub fn replaying(mut self, replay: Replay) -> Self {
        self.replay = Some(replay);
        self
    }

    pub fn build(self) -> Result<WriteSet, WriteSetError> {
        if let Some(r) = &self.replay
            && (self.outbox.len() != 1 || self.outbox[0].event_type != r.event_type)
        {
            return Err(WriteSetError::Payload(format!(
                "a replay of {} needs exactly one outbox draft of that type",
                r.event_type
            )));
        }
        // Only purely local edits (e.g. adding a cart line) may skip the audit row.
        let local_only =
            self.outbox.is_empty() && self.ops.iter().all(|op| matches!(op.sync(), SyncKind::LocalOnly));
        if self.audit.is_empty() && !(local_only && !self.ops.is_empty()) {
            return Err(WriteSetError::MissingAudit);
        }

        let mut event_ids = BTreeSet::new();
        for e in &self.outbox {
            if !event_ids.insert(e.event_id) {
                return Err(WriteSetError::DuplicateEventId(e.event_id));
            }
        }
        for a in &self.audit {
            if let Some(link) = a.outbox_event_id
                && !event_ids.contains(&link)
            {
                return Err(WriteSetError::DanglingAuditLink(link));
            }
        }

        let mut slots = BTreeSet::new();
        let by_aggregate: BTreeMap<&AggregateRef, &OutboxDraft> =
            self.outbox.iter().map(|e| (&e.aggregate, e)).collect();
        for op in &self.ops {
            if let WriteOp::AllocateNumber { slot, .. } = op
                && !slots.insert(*slot)
            {
                return Err(WriteSetError::DuplicateSlot(*slot));
            }
            self.check_business(op)?;
            let (aggregate, version, expected) = match op.sync() {
                SyncKind::LocalOnly => continue,
                SyncKind::Fact { aggregate } => match by_aggregate.get(&aggregate) {
                    Some(event) if event.base_version.is_none() => continue,
                    Some(event) => {
                        return Err(WriteSetError::BaseVersionMismatch {
                            aggregate,
                            expected: None,
                            actual: event.base_version,
                        });
                    }
                    None => return Err(WriteSetError::MissingOutbox(aggregate)),
                },
                SyncKind::Master {
                    aggregate,
                    version,
                    expected,
                } => (aggregate, version, expected),
            };
            if self.resolving.contains(&aggregate) {
                let Some(event) = by_aggregate.get(&aggregate) else {
                    return Err(WriteSetError::MissingOutbox(aggregate));
                };
                let base = event.base_version.unwrap_or(0);
                if event.base_version.is_none() || version != base + 1 {
                    return Err(WriteSetError::VersionNotIncremented {
                        aggregate,
                        expected: base + 1,
                        actual: version,
                    });
                }
                continue;
            }
            let required = expected.unwrap_or(0) + 1;
            if version != required {
                return Err(WriteSetError::VersionNotIncremented {
                    aggregate,
                    expected: required,
                    actual: version,
                });
            }
            let Some(event) = by_aggregate.get(&aggregate) else {
                return Err(WriteSetError::MissingOutbox(aggregate));
            };
            let base = Some(expected.unwrap_or(0));
            if event.base_version != base {
                return Err(WriteSetError::BaseVersionMismatch {
                    aggregate,
                    expected: base,
                    actual: event.base_version,
                });
            }
        }

        Ok(WriteSet {
            context: self.context,
            ops: self.ops,
            outbox: self.outbox,
            audit: self.audit,
            replay: self.replay,
        })
    }

    fn check_business(&self, op: &WriteOp) -> Result<(), WriteSetError> {
        let found = match op {
            WriteOp::PutBusiness { record, .. } => record.business_id,
            WriteOp::PutLocation { record, .. } => record.business_id,
            WriteOp::PutRegister { record, .. } => record.business_id,
            WriteOp::PutSetting { record, .. } => record.business_id,
            WriteOp::PutStaff { record, .. } => record.business_id,
            WriteOp::PutTaxRate { record, .. } => record.business_id,
            WriteOp::PutCategory { record, .. } => record.business_id,
            WriteOp::PutProduct { business_id, .. } | WriteOp::PutDeal { business_id, .. } => *business_id,
            WriteOp::PutTaxCategory { record, .. } => record.business_id,
            WriteOp::SetDeviceIdentity(d) => d.business_id,
            WriteOp::AllocateNumber { .. }
            | WriteOp::InsertSale { .. }
            | WriteOp::InsertReturn { .. }
            | WriteOp::OpenCashSession { .. }
            | WriteOp::CloseCashSession { .. }
            | WriteOp::RecordCashMovement { .. }
            | WriteOp::CorrectPayment { .. }
            | WriteOp::InsertInventoryDocument { .. }
            | WriteOp::RebuildStockBalances
            | WriteOp::SetRegisterMode { .. }
            | WriteOp::PutPrintJob { .. }
            | WriteOp::PutKitchenTicket(_)
            | WriteOp::TakeOrderNumber { .. }
            | WriteOp::PutProductPhoto { .. }
            | WriteOp::PutLogo(_)
            | WriteOp::PutDisplayPicture { .. }
            | WriteOp::InsertTaxInvoice { .. }
            | WriteOp::PutDevice(_)
            | WriteOp::RemoveDevice(_)
            | WriteOp::InsertReceipt { .. }
            | WriteOp::AppendMovements { .. }
            | WriteOp::CloseCart { .. }
            | WriteOp::ParkCart { .. }
            | WriteOp::ResumeCart { .. }
            | WriteOp::DiscardParkedCart { .. }
            | WriteOp::LabelParkedCart { .. }
            | WriteOp::PutLoginThrottle(_)
            | WriteOp::PutCart { .. }
            | WriteOp::RecordScanEvent { .. }
            | WriteOp::PutImportJob(_)
            | WriteOp::PutImportRows { .. }
            | WriteOp::StartSession { .. }
            | WriteOp::EndSession { .. }
            | WriteOp::ResolveConflict { .. }
            | WriteOp::PutPaymentAttempt { .. }
            | WriteOp::UsePaymentAttempt { .. }
            | WriteOp::CheckCartPayments { .. } => return Ok(()),
        };
        if found != self.context.business_id {
            return Err(WriteSetError::ForeignBusiness {
                expected: self.context.business_id,
                found,
            });
        }
        Ok(())
    }
}

/// What `apply` allocated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppliedWriteSet {
    /// Register-local numbers allocated for each requested slot.
    pub numbers: BTreeMap<NumberSlot, u64>,
    /// Formatted receipt numbers (`{prefix}{register}-{seq:06}`) for slots a sale used.
    pub receipt_numbers: BTreeMap<NumberSlot, String>,
    /// `(event_id, local_sequence)` for every outbox event, in insertion order.
    pub outbox: Vec<(EventId, u64)>,
}

/// Why `apply` failed. Nothing was written in every case.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WriteError {
    #[error("{aggregate:?} is at version {actual:?}, the edit was based on {expected:?}")]
    VersionConflict {
        aggregate: AggregateRef,
        expected: Option<u64>,
        actual: Option<u64>,
    },
    #[error("unique constraint violated: {constraint}")]
    UniqueViolation { constraint: String },
    #[error("database is busy")]
    Busy,
    #[error("database integrity problem: {0}")]
    Corrupt(String),
    /// SQLITE_FULL: no space left for the write; the transaction was rolled back.
    #[error("the disk is full")]
    DiskFull,
    /// E19-T03: a restored, linked register is still bringing back its events from the cloud.
    #[error("this till is bringing back its sales from the cloud after a restore")]
    ReplayPending,
    #[error("database error: {0}")]
    Io(String),
    #[error("fault injected before statement {statement}")]
    FaultInjected { statement: usize },
    #[error("the cart changed since revision {expected:?}")]
    CartRevisionMismatch { expected: Option<u64> },
    #[error("scan event already processed")]
    ScanAlreadySeen,
    /// RET-004, checked inside the transaction.
    #[error("only {available_milli} milli-units of that line can still be returned")]
    ReturnQtyExceeds {
        line: pos_domain::SaleLineId,
        available_milli: i64,
    },
    #[error("no cash session is open on this register")]
    CashSessionRequired,
    #[error("a cash session is already open on this register")]
    CashSessionAlreadyOpen,
    #[error("the cash session is not open on this register")]
    CashSessionNotOpen,
    /// It was corrected meanwhile, or it cannot be: a terminal took it.
    #[error("that payment is not recorded like that any more")]
    PaymentNotAsRecorded,
    /// A sale or return joined the session after its totals were read; read them again.
    #[error("the cash session changed while it was being closed")]
    CashSessionChanged,
    #[error("the register mode changed meanwhile")]
    ModeChanged,
    /// The attempt's status changed since it was read (another poll recorded it first).
    #[error("the card payment changed meanwhile")]
    PaymentAttemptChanged,
    #[error(
        "that card payment cannot pay for this sale (not approved, already used, another cart or amount)"
    )]
    PaymentAttemptUnusable,
    #[error("a card payment for this cart is not settled: finish or resolve it, use it, or reverse it")]
    PaymentUnresolved,
}

impl HasErrorCode for WriteError {
    fn error_code(&self) -> ErrorCode {
        match self {
            WriteError::VersionConflict { .. } => ErrorCode::ConflictVersion,
            WriteError::UniqueViolation { .. } => ErrorCode::ValidationFailed,
            WriteError::Busy => ErrorCode::StoreBusy,
            WriteError::Corrupt(_) => ErrorCode::StoreCorrupt,
            WriteError::DiskFull => ErrorCode::StoreDiskFull,
            WriteError::ReplayPending => ErrorCode::SyncReplayPending,
            WriteError::Io(_) | WriteError::FaultInjected { .. } => ErrorCode::StoreIo,
            WriteError::CartRevisionMismatch { .. } => ErrorCode::CartRevisionMismatch,
            // Turned into `ScanOutcome::Duplicate` by the scan service; never shown.
            WriteError::ScanAlreadySeen => ErrorCode::ScanInvalid,
            WriteError::ReturnQtyExceeds { .. } => ErrorCode::ReturnQtyExceeds,
            WriteError::CashSessionRequired | WriteError::CashSessionNotOpen => {
                ErrorCode::CashSessionRequired
            }
            WriteError::CashSessionAlreadyOpen => ErrorCode::CashSessionAlreadyOpen,
            WriteError::CashSessionChanged
            | WriteError::PaymentNotAsRecorded
            | WriteError::ModeChanged
            | WriteError::PaymentAttemptChanged => ErrorCode::ConflictVersion,
            WriteError::PaymentAttemptUnusable | WriteError::PaymentUnresolved => ErrorCode::ValidationFailed,
        }
    }
}

/// Published after every successful commit (consumed by the sync worker and the UI).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeNotice {
    pub aggregates: Vec<AggregateRef>,
    pub outbox_appended: bool,
}

/// The write port (implemented by `pos-local-db`).
#[async_trait::async_trait]
pub trait LocalStore: Send + Sync {
    /// Applies the whole set in one transaction, or nothing. The caller must not report
    /// success to the operator before this returns `Ok`.
    async fn apply(&self, write_set: WriteSet) -> Result<AppliedWriteSet, WriteError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{self, AuditEntry};
    use pos_domain::{Currency, LocationId, RegisterId};
    use pos_testkit::SeqIdGenerator;

    fn ctx(ids: &SeqIdGenerator) -> WriteContext {
        WriteContext {
            business_id: BusinessId::generate(ids),
            location_id: LocationId::generate(ids),
            register_id: RegisterId::generate(ids),
            actor: None,
            occurred_at: Timestamp::from_millis(1_000),
        }
    }

    fn setting(ctx: &WriteContext, key: &str, version: u64) -> SettingRecord {
        SettingRecord {
            business_id: ctx.business_id,
            key: key.into(),
            value: serde_json::json!(true),
            version,
            updated_at: ctx.occurred_at,
        }
    }

    fn audit(ids: &SeqIdGenerator) -> AuditEntry {
        AuditEntry::new(ids, audit::SETTINGS_UPDATED, "setting", "k")
    }

    #[test]
    fn audit_is_mandatory() {
        let ids = SeqIdGenerator::default();
        let err = WriteSet::builder(ctx(&ids)).build().unwrap_err();
        assert_eq!(
            err,
            WriteSetError::MissingAudit,
            "an empty set is not a local-only edit"
        );
        let err = WriteSet::builder(ctx(&ids))
            .allocate_number(Counter::Receipt, NumberSlot("r"))
            .outbox(OutboxDraft::setting_updated(&ids, &setting(&ctx(&ids), "k", 1)).unwrap());
        assert_eq!(
            err.build().unwrap_err(),
            WriteSetError::MissingAudit,
            "anything that syncs needs an audit row"
        );
    }

    #[test]
    fn syncable_record_requires_matching_outbox_event() {
        let ids = SeqIdGenerator::default();
        let c = ctx(&ids);
        let s = setting(&c, "inventory.allow_negative", 1);
        let err = WriteSet::builder(c.clone())
            .put_setting(s.clone(), None)
            .audit(audit(&ids))
            .build()
            .unwrap_err();
        assert_eq!(err, WriteSetError::MissingOutbox(s.aggregate()));

        // An event for a different aggregate does not count.
        let other = OutboxDraft::setting_updated(&ids, &setting(&c, "other", 1)).unwrap();
        let err = WriteSet::builder(c.clone())
            .put_setting(s.clone(), None)
            .outbox(other)
            .audit(audit(&ids))
            .build()
            .unwrap_err();
        assert!(matches!(err, WriteSetError::MissingOutbox(_)));

        let ok = WriteSet::builder(c)
            .outbox(OutboxDraft::setting_updated(&ids, &s).unwrap())
            .put_setting(s, None)
            .audit(audit(&ids))
            .build();
        assert!(ok.is_ok());
    }

    #[test]
    fn versions_must_increment_by_one_and_match_base_version() {
        let ids = SeqIdGenerator::default();
        let c = ctx(&ids);
        // Editing version 3 must write version 4.
        let s = setting(&c, "k", 3);
        let err = WriteSet::builder(c.clone())
            .outbox(OutboxDraft::setting_updated(&ids, &s).unwrap())
            .put_setting(s, Some(3))
            .audit(audit(&ids))
            .build()
            .unwrap_err();
        assert!(matches!(
            err,
            WriteSetError::VersionNotIncremented {
                expected: 4,
                actual: 3,
                ..
            }
        ));

        let s = setting(&c, "k", 4);
        let mut event = OutboxDraft::setting_updated(&ids, &s).unwrap();
        event.base_version = Some(2);
        let err = WriteSet::builder(c.clone())
            .outbox(event)
            .put_setting(s.clone(), Some(3))
            .audit(audit(&ids))
            .build();
        assert!(matches!(err, Err(WriteSetError::BaseVersionMismatch { .. })));

        let ok = WriteSet::builder(c)
            .outbox(OutboxDraft::setting_updated(&ids, &s).unwrap())
            .put_setting(s, Some(3))
            .audit(audit(&ids))
            .build();
        assert!(ok.is_ok());
    }

    #[test]
    fn duplicate_ids_slots_and_dangling_links_are_rejected() {
        let ids = SeqIdGenerator::default();
        let c = ctx(&ids);
        let s = setting(&c, "k", 1);
        let e = OutboxDraft::setting_updated(&ids, &s).unwrap();
        let err = WriteSet::builder(c.clone())
            .outbox(e.clone())
            .outbox(e)
            .audit(audit(&ids))
            .build()
            .unwrap_err();
        assert!(matches!(err, WriteSetError::DuplicateEventId(_)));

        let err = WriteSet::builder(c.clone())
            .allocate_number(Counter::Receipt, NumberSlot("receipt"))
            .allocate_number(Counter::Receipt, NumberSlot("receipt"))
            .audit(audit(&ids))
            .build()
            .unwrap_err();
        assert_eq!(err, WriteSetError::DuplicateSlot(NumberSlot("receipt")));

        let missing = EventId::generate(&ids);
        let err = WriteSet::builder(c)
            .audit(audit(&ids).linked_to(missing))
            .build()
            .unwrap_err();
        assert_eq!(err, WriteSetError::DanglingAuditLink(missing));
    }

    #[test]
    fn records_from_another_business_are_rejected() {
        let ids = SeqIdGenerator::default();
        let c = ctx(&ids);
        let mut s = setting(&c, "k", 1);
        s.business_id = BusinessId::generate(&ids);
        let err = WriteSet::builder(c)
            .outbox(OutboxDraft::setting_updated(&ids, &s).unwrap())
            .put_setting(s, None)
            .audit(audit(&ids))
            .build()
            .unwrap_err();
        assert!(matches!(err, WriteSetError::ForeignBusiness { .. }));
    }

    #[test]
    fn master_events_use_catalogue_names_and_base_versions() {
        let ids = SeqIdGenerator::default();
        let c = ctx(&ids);
        let r = BusinessRecord {
            business_id: c.business_id,
            name: "Shop".into(),
            legal_name: None,
            tax_registration_no: None,
            address: serde_json::json!({}),
            phone: None,
            email: None,
            logo_path: None,
            country_code: "GB".into(),
            timezone: "Europe/London".into(),
            currency: Currency::from_iso("GBP").unwrap(),
            prices_include_tax: true,
            version: 1,
            created_at: c.occurred_at,
            updated_at: c.occurred_at,
        };
        let e = OutboxDraft::business_updated(&ids, &r).unwrap();
        assert_eq!(
            (e.event_type, e.schema_version, e.base_version),
            ("business.updated", 1, Some(0))
        );
        assert_eq!(e.payload["name"], "Shop");
        assert_eq!(e.payload["currency"]["code"], "GBP");
    }
}
