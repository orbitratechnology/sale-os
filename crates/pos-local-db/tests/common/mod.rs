//! Shared fixture: a real workspace created through SetupService, with an owner context.
#![allow(dead_code)]

pub mod contract;
pub mod coverage;

use pos_application::auth::{Argon2PinHasher, PinHasher};
use pos_application::context::{Actor, CommandContext};
use pos_application::setup::{CreateWorkspace, NewTaxRate, SetupService};
use pos_domain::staff::Pin;
use pos_domain::{
    Clock, IdGenerator, RatePpm, Role, SessionId, TaxCategoryId, Timestamp, UserId, UuidV7Generator,
};
use pos_local_db::crypto::DbKey;
use pos_local_db::{DbOptions, LocalDb, SqliteStore};
use pos_testkit::FixedClock;
use std::sync::Arc;
use tempfile::TempDir;

pub struct Shop {
    pub _dir: TempDir,
    pub store: SqliteStore,
    pub clock: Arc<FixedClock>,
    pub owner: CommandContext,
    pub tax_category: TaxCategoryId,
    /// Cheap Argon2 parameters, for creating staff in tests.
    pub hasher: Arc<dyn PinHasher>,
}

impl Shop {
    /// A context for another role on the same register.
    pub fn as_role(&self, role: Role) -> CommandContext {
        let mut ctx = self.owner.clone();
        ctx.actor = Some(Actor {
            user_id: UserId::generate(&UuidV7Generator),
            role,
            session_id: SessionId::generate(&UuidV7Generator),
        });
        ctx
    }
}

/// The events' texts where `which` holds (SQL), as they were before they were packed.
pub async fn events(store: &SqliteStore, which: &str) -> Vec<String> {
    texts(store, "payload_json", "outbox_events", which).await
}

/// The same of the receipts' documents.
pub async fn documents(store: &SqliteStore, which: &str) -> Vec<String> {
    texts(store, "document_json", "receipts", which).await
}

async fn texts(store: &SqliteStore, column: &str, table: &str, which: &str) -> Vec<String> {
    let rows: Vec<(String, Option<Vec<u8>>)> = sqlx::query_as(&format!(
        "SELECT {column}, packed FROM {table} WHERE {which} ORDER BY rowid"
    ))
    .fetch_all(store.db().readers())
    .await
    .unwrap();
    rows.into_iter()
        .map(|(text, packed)| pos_local_db::packed::text(text, packed).unwrap())
        .collect()
}

/// The one event of a kind.
pub async fn event(store: &SqliteStore, event_type: &str) -> String {
    let mut all = events(store, &format!("event_type = '{event_type}'")).await;
    assert_eq!(all.len(), 1, "{event_type}");
    all.remove(0)
}

/// GBP, prices include tax, one 20% VAT rate in the default category.
pub async fn shop() -> Shop {
    shop_with("").await
}

/// As [`shop`], running `prepare` (SQL) on the new database before the workspace is set up
/// (e.g. the E17-T02 coverage triggers).
pub async fn shop_with(prepare: &str) -> Shop {
    open_shop(prepare, None).await
}

/// As [`shop`], encrypted with `key` if there is one.
pub async fn shop_keyed(key: Option<DbKey>) -> Shop {
    open_shop("", key).await
}

async fn open_shop(prepare: &str, key: Option<DbKey>) -> Shop {
    let dir = TempDir::new().unwrap();
    let mut opts = DbOptions::in_dir(dir.path());
    opts.key = key;
    let store = SqliteStore::new(LocalDb::open(&opts).await.unwrap());
    if !prepare.is_empty() {
        sqlx::raw_sql(prepare).execute(store.db().writer()).await.unwrap();
    }
    let hasher: Arc<dyn PinHasher> = Arc::new(Argon2PinHasher::with_params(256, 1, 1));
    let clock = Arc::new(FixedClock::new(Timestamp::from_millis(1_767_225_600_000)));
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7Generator);
    let setup = SetupService {
        store: Arc::new(store.clone()),
        setup: Arc::new(store.clone()),
        hasher: hasher.clone(),
        clock: clock.clone() as Arc<dyn Clock>,
        ids: ids.clone(),
    };
    let ws = setup
        .create_workspace(CreateWorkspace {
            business_name: "Shop".into(),
            shop_kind: None,
            colour: None,
            legal_name: None,
            address: serde_json::json!({}),
            phone: None,
            email: None,
            country_code: "GB".into(),
            timezone: "Europe/London".into(),
            currency_code: "GBP".into(),
            prices_include_tax: true,
            location_name: "Main".into(),
            register_name: "Till".into(),
            owner_name: "Olu".into(),
            owner_pin: Pin::parse("1234").unwrap(),
            tax_rates: vec![NewTaxRate {
                name: "VAT 20%".into(),
                rate: RatePpm::new(200_000).unwrap(),
            }],
        })
        .await
        .unwrap();
    let tax: String = sqlx::query_scalar("SELECT tax_category_id FROM tax_categories")
        .fetch_one(store.db().readers())
        .await
        .unwrap();
    let owner = CommandContext {
        register: ws.register,
        actor: Some(Actor {
            user_id: ws.owner_user_id,
            role: Role::Owner,
            session_id: SessionId::generate(&UuidV7Generator),
        }),
        clock: clock.clone(),
        ids,
        approval: None,
    };
    Shop {
        _dir: dir,
        store,
        clock,
        owner,
        tax_category: tax.parse().unwrap(),
        hasher,
    }
}
