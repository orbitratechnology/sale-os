//! A till comes back without a cloud: on a new device from a stick or a file, and in place of a
//! damaged database with what was sold since the backup.

use pos_application::auth::Argon2PinHasher;
use pos_domain::catalog::{ProductType, Unit};
use pos_domain::settlement::TenderKind;
use pos_domain::{ErrorCode, Money};
use pos_runtime::db_key::{DbKeyStore, MemoryDbKey, NoDbKey};
use pos_runtime::dto::{
    AddViaDto, CreateWorkspaceInput, ProductInputDto, TaxRateInput, TenderInputDto, VariantInputDto,
};
use pos_runtime::{AppServices, FileDialog, api};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot::Receiver;

const PIN: &str = "1234";

/// Answers the system's dialogs with the path given last.
#[derive(Clone, Default)]
struct Picks(Arc<Mutex<Option<PathBuf>>>);

impl Picks {
    fn answer(&self) -> Receiver<Option<PathBuf>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(self.0.lock().unwrap().take()).unwrap();
        rx
    }
}

impl FileDialog for Picks {
    fn ask(&self, _: &str, _: (&str, &[&str])) -> Receiver<Option<PathBuf>> {
        self.answer()
    }
    fn folder(&self) -> Receiver<Option<PathBuf>> {
        self.answer()
    }
    fn open(&self, _: (&str, &[&str])) -> Receiver<Option<PathBuf>> {
        self.answer()
    }
}

/// A device: its folder and its keychain stay when the app starts again.
struct Device {
    dir: tempfile::TempDir,
    keys: Arc<dyn DbKeyStore>,
    picks: Picks,
    restarts: Arc<AtomicUsize>,
}

impl Device {
    fn new() -> Self {
        Self::with(Arc::new(MemoryDbKey::default()))
    }

    fn with(keys: Arc<dyn DbKeyStore>) -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            keys,
            picks: Picks::default(),
            restarts: Arc::default(),
        }
    }

    async fn start(&self) -> AppServices {
        let hasher = Arc::new(Argon2PinHasher::with_params(8, 1, 1));
        let restarts = self.restarts.clone();
        AppServices::start_with(self.dir.path(), None, hasher, self.keys.clone())
            .await
            .with_file_dialog(Arc::new(self.picks.clone()))
            .with_restart(Arc::new(move || {
                restarts.fetch_add(1, Ordering::Relaxed);
            }))
    }

    fn pick(&self, path: impl Into<PathBuf>) {
        *self.picks.0.lock().unwrap() = Some(path.into());
    }

    fn database(&self) -> PathBuf {
        self.dir.path().join("pos.db")
    }

    fn restarted(&self) -> usize {
        self.restarts.swap(0, Ordering::Relaxed)
    }
}

async fn closed(s: AppServices) {
    s.db.clone().unwrap().close().await;
}

/// A shop with one product, its owner signed in.
async fn shop(s: &AppServices) {
    let made = api::app::setup_create_workspace(
        s,
        CreateWorkspaceInput {
            from_setup_file: false,
            business_name: "Nuwan Stores".into(),
            legal_name: None,
            address_lines: Vec::new(),
            phone: None,
            email: None,
            country_code: "LK".into(),
            timezone: "Asia/Colombo".into(),
            currency_code: "LKR".into(),
            prices_include_tax: true,
            location_name: "Main".into(),
            register_name: "Till 1".into(),
            shop_kind: None,
            colour: None,
            owner_name: "Nuwan".into(),
            owner_pin: PIN.into(),
            tax_rates: vec![TaxRateInput {
                name: "VAT".into(),
                rate_ppm: 180_000,
            }],
        },
    )
    .await
    .unwrap();
    api::app::auth_login(s, made.owner_user_id, PIN.into())
        .await
        .unwrap();
    goods(s, "Tea").await;
}

async fn goods(s: &AppServices, name: &str) {
    let taxes = api::sale::tax_list(s).await.unwrap();
    let input = ProductInputDto {
        name: name.into(),
        other_name: None,
        description: None,
        category_id: None,
        product_type: ProductType::Stock,
        unit: Unit::Ea,
        tax_category_id: taxes[0].tax_category_id,
        quick_select: false,
        icon: None,
        colour: None,
        variants: vec![VariantInputDto {
            variant_id: None,
            sku: None,
            options: std::collections::BTreeMap::new(),
            price: Money::from_minor(25_000),
            wholesale_price: None,
            cost: None,
            track_stock: true,
            low_stock_threshold: None,
            scan_qty: None,
            shelf: None,
            barcodes: Vec::new(),
        }],
    };
    api::sale::product_create(s, input).await.unwrap();
}

async fn text(s: &AppServices, sql: &str) -> Vec<String> {
    sqlx::query_scalar(sql)
        .fetch_all(s.db.as_ref().unwrap().readers())
        .await
        .unwrap()
}

async fn receipts(s: &AppServices) -> Vec<String> {
    text(s, "SELECT receipt_number FROM sales ORDER BY receipt_seq").await
}

async fn sell(s: &AppServices) -> String {
    let item: String = text(s, "SELECT variant_id FROM product_variants LIMIT 1")
        .await
        .remove(0);
    api::sale::cart_add_variant(s, item.parse().unwrap(), None, AddViaDto::Search)
        .await
        .unwrap();
    let cart = api::sale::cart_current(s).await.unwrap();
    let paid = TenderInputDto {
        kind: TenderKind::Cash,
        amount: cart.total,
        reference: None,
    };
    api::sale::checkout_complete(s, cart.cart_id, cart.revision, vec![paid], None)
        .await
        .unwrap()
        .receipt_number
}

async fn sign_in(s: &AppServices) {
    let who = api::app::auth_list_users(s).await.unwrap();
    api::app::auth_login(s, who[0].user_id, PIN.into()).await.unwrap();
}

fn overwrite(path: &Path, from: usize, len: usize) {
    let mut bytes = std::fs::read(path).unwrap();
    for b in &mut bytes[from..from + len] {
        *b = 0x5a;
    }
    std::fs::write(path, bytes).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_till_comes_back_from_a_stick_with_its_recovery_key() {
    let old = Device::new();
    let s = old.start().await;
    shop(&s).await;
    sell(&s).await;
    sell(&s).await;
    let stick = tempfile::tempdir().unwrap();
    old.pick(stick.path().join("Sale OS"));
    api::backup::backup_add_folder(&s).await.unwrap();
    api::backup::backup_now(&s).await.unwrap();
    let key = api::backup::security_recovery_key(&s).await.unwrap().text;
    let sold = receipts(&s).await;
    closed(s).await;
    drop(old);

    let new = Device::new();
    let s = new.start().await;
    let ways = api::recover::recover_ways(&s).await.unwrap();
    assert!(ways.possible && !ways.here && !ways.cloud, "{ways:?}");
    // The owner picks the stick, not the folder on it.
    new.pick(stick.path());
    let found = api::recover::recover_choose_folder(&s).await.unwrap().unwrap();
    assert_eq!(found[0].sales, Some(2));
    let id = found[0].id.clone();
    // Nothing without the key, nor with another one or half of it.
    let other = pos_local_db::crypto::DbKey::from_bytes([1; 32]).recovery_key();
    for (wrong, code) in [
        (None, ErrorCode::StoreLocked),
        (Some(other), ErrorCode::StoreLocked),
        (Some(key[..20].to_owned()), ErrorCode::ValidationFailed),
    ] {
        let e = api::recover::recover_here(&s, id.clone(), wrong, None)
            .await
            .unwrap_err();
        assert_eq!(e.code, code);
    }
    assert_eq!(new.restarted(), 0);
    let till = api::recover::recover_check(&s, id.clone(), Some(key.to_lowercase()))
        .await
        .unwrap();
    assert_eq!(
        (till.business.as_str(), till.register.as_str(), till.sales),
        ("Nuwan Stores", "Till 1", 2)
    );
    assert_eq!(till.last_receipt.as_ref(), sold.last());
    api::recover::recover_here(&s, id, Some(key.clone()), None)
        .await
        .unwrap();
    assert_eq!(new.restarted(), 1);
    drop(s);

    let s = new.start().await;
    assert_eq!(receipts(&s).await, sold);
    sign_in(&s).await;
    let next = sell(&s).await;
    assert!(next.ends_with("000003"), "{next}");
    assert_eq!(api::backup::security_recovery_key(&s).await.unwrap().text, key);
    let told = "SELECT metadata_json FROM audit_events WHERE action = 'backup.restored'";
    assert!(text(&s, told).await[0].contains("\"newDevice\":true"));
    // The shop is there: nothing more can be put in its place without signing in.
    assert!(!api::recover::recover_ways(&s).await.unwrap().possible);
    assert!(api::recover::recover_choose_folder(&s).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn one_file_will_do_and_a_plain_one_is_encrypted_here() {
    let old = Device::with(Arc::new(NoDbKey));
    let s = old.start().await;
    shop(&s).await;
    sell(&s).await;
    let made = api::backup::backup_now(&s).await.unwrap();
    closed(s).await;
    let post = tempfile::tempdir().unwrap();
    let file = post.path().join("from my email (2).db");
    std::fs::copy(old.dir.path().join("backups").join(made.id), &file).unwrap();

    let new = Device::new();
    let s = new.start().await;
    assert!(
        api::recover::recover_choose_file(&s).await.unwrap().is_none(),
        "cancelled"
    );
    new.pick(&file);
    let found = api::recover::recover_choose_file(&s).await.unwrap().unwrap();
    assert_eq!(found.sales, None, "its description did not come along");
    api::recover::recover_here(&s, found.id, None, None)
        .await
        .unwrap();
    drop(s);
    let s = new.start().await;
    assert_eq!(receipts(&s).await.len(), 1);
    closed(s).await;
    let bytes = std::fs::read(new.database()).unwrap();
    assert!(
        !bytes.starts_with(b"SQLite format 3"),
        "encrypted with this device's key"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_till_comes_back_with_what_it_sold_since_its_backup() {
    let till = Device::new();
    let s = till.start().await;
    shop(&s).await;
    sell(&s).await;
    api::backup::backup_now(&s).await.unwrap();
    sell(&s).await;
    goods(&s, "Mug").await;
    sell(&s).await;
    let sold = receipts(&s).await;
    closed(s).await;
    // A page in the middle: the file opens, and the check at the start finds it.
    let size = std::fs::metadata(till.database()).unwrap().len() as usize;
    let good = std::fs::read(till.database()).unwrap();
    let mut seen = false;
    for part in [2, 3, 4, 5] {
        std::fs::write(till.database(), &good).unwrap();
        overwrite(&till.database(), size / part / 4096 * 4096, 4096);
        let s = till.start().await;
        for _ in 0..100 {
            if s.damaged() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        seen |= s.damaged();
        if let Ok(db) = s.db.clone() {
            db.close().await;
        }
    }
    assert!(seen, "a damaged page is noticed");

    // Where the file begins: it does not open at all.
    std::fs::write(till.database(), &good).unwrap();
    overwrite(&till.database(), 16, 2048);
    let s = till.start().await;
    let e = api::app::app_bootstrap_state(&s).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::StoreCorrupt, "damaged, not locked");
    assert!(s.damaged());
    let offer = api::recover::repair_offer(&s).await.unwrap().expect("a backup");
    assert_eq!(
        (offer.till.sales, offer.till.business.as_str()),
        (1, "Nuwan Stores")
    );
    let id = offer.till.backup.id;

    // Only the owner's PIN will do, and guessing is held up.
    for left in [4, 3, 2, 1] {
        let e = api::recover::repair(&s, id.clone(), None, "9999".into())
            .await
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::AuthPinInvalid);
        assert_eq!(e.details.unwrap().remaining_attempts, Some(left));
    }
    for pin in ["9999", PIN] {
        let e = api::recover::repair(&s, id.clone(), None, pin.into())
            .await
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::AuthLockedOut);
    }
    drop(s);

    // The rest of the file is lost with its beginning: a page in it is worth more.
    let page = good.len() / 4096 / 2 * 4096;
    std::fs::write(till.database(), &good).unwrap();
    overwrite(&till.database(), page, 4096);
    let s = till.start().await;
    s.mark_damaged();
    let offer = api::recover::repair_offer(&s).await.unwrap().expect("a backup");
    let done = api::recover::repair(&s, offer.till.backup.id, None, PIN.into())
        .await
        .unwrap();
    assert_eq!(done.sales_back, offer.sales_since);
    assert_eq!(done.whole, offer.whole);
    assert_eq!(till.restarted(), 1);
    drop(s);
    let s = till.start().await;
    assert!(!s.damaged());
    let back = receipts(&s).await;
    assert_eq!(back.len() as u32, 1 + done.sales_back);
    assert_eq!(back[..], sold[..back.len()]);
    if done.whole {
        assert_eq!(back, sold);
    }
    let kept = s.db.as_ref().unwrap().backups();
    assert!(
        kept.iter()
            .any(|b| b.meta.kind == pos_local_db::backup::BackupKind::PreRestore)
    );
    sign_in(&s).await;
    sell(&s).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn backups_that_are_still_here_are_offered_when_the_database_is_gone() {
    let till = Device::new();
    let s = till.start().await;
    shop(&s).await;
    sell(&s).await;
    api::backup::backup_now(&s).await.unwrap();
    closed(s).await;
    for f in ["pos.db", "pos.db-wal", "pos.db-shm"] {
        let _ = std::fs::remove_file(till.dir.path().join(f));
    }
    let s = till.start().await;
    // It made itself a new, empty database, and by now a backup of that.
    s.db.as_ref()
        .unwrap()
        .backup(pos_local_db::backup::BackupKind::Daily)
        .await
        .unwrap();
    assert!(api::recover::recover_ways(&s).await.unwrap().here);
    let found = api::recover::recover_look_here(&s).await.unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    // This device still has the key.
    api::recover::recover_here(&s, found[0].id.clone(), None, None)
        .await
        .unwrap();
    drop(s);
    let s = till.start().await;
    assert_eq!(receipts(&s).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_till_that_forgot_where_copies_go_says_so() {
    let till = Device::new();
    let s = till.start().await;
    shop(&s).await;
    let stick = tempfile::tempdir().unwrap();
    till.pick(stick.path());
    api::backup::backup_add_folder(&s).await.unwrap();
    assert_eq!(s.backup_notice(), None);
    // Half of the file, as a power cut could leave it.
    let at = till.dir.path().join("backup-config.json");
    let text = std::fs::read_to_string(&at).unwrap();
    std::fs::write(&at, &text[..text.len() / 2]).unwrap();

    let now = api::backup::backup_status(&s).await.unwrap();
    assert!(now.places.is_empty() && now.places_forgotten);
    assert!(s.backup_notice().is_some(), "the owner is told");
    // Something else is kept there meanwhile: it does not hide the loss.
    api::backup::backup_remind_after(&s, 3).await.unwrap();
    assert!(api::backup::backup_status(&s).await.unwrap().places_forgotten);
    till.pick(stick.path());
    let now = api::backup::backup_add_folder(&s).await.unwrap();
    assert!(!now.places.is_empty() && !now.places_forgotten);
    assert_eq!(s.backup_notice(), None);
}
