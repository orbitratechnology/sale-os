//! Copies of the backups in several places: each gets what it should, a damaged one is noticed, and
//! the owner hears when none has left the till for long.

use pos_application::auth::Argon2PinHasher;
use pos_domain::Timestamp;
use pos_runtime::db_key::MemoryDbKey;
use pos_runtime::dto::{CreateWorkspaceInput, TaxRateInput};
use pos_runtime::{AppServices, BackupNotice, FileDialog, api};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot::Receiver;

const DAY: i64 = 24 * 3_600_000;
const PIN: &str = "1234";

#[derive(Clone, Default)]
struct Picks(Arc<Mutex<Option<PathBuf>>>);

impl Picks {
    fn answer(&self) -> Receiver<Option<PathBuf>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(self.0.lock().unwrap().take()).unwrap();
        rx
    }
    fn next(&self, path: impl Into<PathBuf>) {
        *self.0.lock().unwrap() = Some(path.into());
    }
}

impl FileDialog for Picks {
    fn ask(&self, _: &str, _: (&str, &[&str])) -> Receiver<Option<PathBuf>> {
        self.answer()
    }
    fn folder(&self) -> Receiver<Option<PathBuf>> {
        self.answer()
    }
}

struct Till {
    s: AppServices,
    picks: Picks,
    _dir: tempfile::TempDir,
}

impl Till {
    /// A shop with its owner signed in. `places` are remembered from before, as paths and whether
    /// they go online.
    async fn new(places: &[(&Path, bool)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let places: Vec<_> = places
            .iter()
            .enumerate()
            .map(|(n, (path, online))| {
                json!({ "id": n.to_string(), "to": { "kind": "folder", "path": path }, "online": online })
            })
            .collect();
        let kept = json!({ "places": places }).to_string();
        std::fs::write(dir.path().join("backup-config.json"), kept).unwrap();
        let picks = Picks::default();
        let hasher = Arc::new(Argon2PinHasher::with_params(8, 1, 1));
        let s = AppServices::start_with(dir.path(), None, hasher, Arc::new(MemoryDbKey::default()))
            .await
            .with_file_dialog(Arc::new(picks.clone()));
        let made = api::app::setup_create_workspace(
            &s,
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
        api::app::auth_login(&s, made.owner_user_id, PIN.into())
            .await
            .unwrap();
        Self { s, picks, _dir: dir }
    }

    async fn status(&self) -> api::backup::BackupStatusDto {
        api::backup::backup_status(&self.s).await.unwrap()
    }

    async fn look(&self, now: i64) {
        self.s
            .look_after_backups(Timestamp::from_millis(now))
            .await
            .unwrap();
    }

    /// As if something was sold for real: the reminder is not for those who practise.
    async fn sells(&self) {
        sqlx::query(
            "INSERT INTO sales (sale_id, business_id, location_id, register_id, cart_id, receipt_seq, receipt_number,
               status, mode, currency_code, currency_exponent, prices_include_tax, subtotal_minor,
               line_discount_total_minor, order_discount_total_minor, tax_total_minor, rounding_minor, total_minor,
               tendered_total_minor, change_minor, tax_breakdown_json, cashier_user_id, occurred_at, business_date,
               timezone, created_at)
             SELECT 's', business_id, location_id, register_id, 'c', 900, 'R01-000900', 'completed', 'live', 'LKR', 2, 1,
               100, 0, 0, 0, 0, 100, 100, 0, '[]', (SELECT user_id FROM staff_users LIMIT 1), 1, '2026-01-01',
               'Asia/Colombo', 1 FROM registers",
        )
        .execute(self.s.db.as_ref().unwrap().writer())
        .await
        .unwrap();
    }
}

fn copies(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".db"))
        .collect();
    all.sort();
    all
}

fn now() -> i64 {
    pos_domain::Clock::now(&pos_domain::SystemClock).as_millis()
}

#[tokio::test(flavor = "multi_thread")]
async fn sticks_get_every_backup_and_a_drive_one_a_day_that_says_nothing() {
    let (a, b, drive) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let gone = a.path().join("unplugged");
    let till = Till::new(&[(b.path(), false), (drive.path(), true), (&gone, false)]).await;
    till.picks.next(a.path());
    let first = api::backup::backup_now(&till.s).await.unwrap();
    // Choosing a folder copies at once.
    let status = api::backup::backup_add_folder(&till.s).await.unwrap();
    assert_eq!(status.places.len(), 4);
    for dir in [a.path(), b.path(), drive.path()] {
        assert_eq!(copies(dir), std::slice::from_ref(&first.id));
    }
    assert!(status.places[2].away, "the others do not wait for it");
    assert_eq!(till.s.backup_notice(), None);
    assert!(!gone.exists(), "no folder is made where a stick is out");

    // Backups that nobody asked for: the drive has had its one today.
    let db = till.s.db.as_ref().unwrap().clone();
    let second = db.backup(pos_local_db::backup::BackupKind::Hourly).await.unwrap();
    till.look(now()).await;
    assert_eq!(
        copies(a.path()).len(),
        2,
        "a copy that was missing is made up for"
    );
    assert_eq!(copies(drive.path()).len(), 1);
    till.look(now() + DAY).await;
    assert_eq!(copies(drive.path()).len(), 2);

    // Beside a copy on the web nothing tells how the shop does.
    let beside = std::fs::read_to_string(drive.path().join(format!("{}.json", first.id))).unwrap();
    assert!(!beside.contains("sales"), "{beside}");
    assert!(!beside.contains("Nuwan"), "{beside}");
    let bytes = std::fs::read(drive.path().join(&first.id)).unwrap();
    assert!(!bytes.windows(12).any(|w| w == b"Nuwan Stores"));

    // The stick comes back.
    std::fs::create_dir(&gone).unwrap();
    till.look(now()).await;
    assert!(copies(&gone).len() == 1 && !till.status().await.places[2].away);
    assert!(second.meta.till.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_place_twice_and_a_sixth_are_refused() {
    let dirs: Vec<_> = (0..6).map(|_| tempfile::tempdir().unwrap()).collect();
    let till = Till::new(&[]).await;
    api::backup::backup_now(&till.s).await.unwrap();
    for d in &dirs[..5] {
        till.picks.next(d.path());
        api::backup::backup_add_folder(&till.s).await.unwrap();
    }
    assert!(!till.status().await.room);
    for d in [&dirs[0], &dirs[5]] {
        till.picks.next(d.path());
        assert!(api::backup::backup_add_folder(&till.s).await.is_err());
    }
    // One that no longer gets copies keeps those it has.
    let id = till.status().await.places[0].id.clone();
    let left = api::backup::backup_remove_place(&till.s, id).await.unwrap();
    assert_eq!((left.places.len(), left.room), (4, true));
    assert_eq!(copies(dirs[0].path()).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn copies_are_read_back_by_themselves_and_a_bad_one_is_replaced() {
    let stick = tempfile::tempdir().unwrap();
    let till = Till::new(&[(stick.path(), false)]).await;
    api::backup::backup_now(&till.s).await.unwrap();
    // The first quiet looks read back what is here, and then what is there.
    let start = now();
    for n in 0..4 {
        till.look(start + n).await;
    }
    let place = till.status().await.places.remove(0);
    assert!(place.checked_at.is_some() && !place.damaged, "{place:?}");

    // The stick is failing.
    for copy in copies(stick.path()) {
        let copy = stick.path().join(copy);
        let mut bytes = std::fs::read(&copy).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid..mid + 4096].fill(0x5a);
        std::fs::write(&copy, bytes).unwrap();
    }
    let whole = api::backup::backup_check_place(&till.s, place.id).await.unwrap();
    assert!(!whole);
    let place = till.status().await.places.remove(0);
    assert!(place.damaged && place.checked_at.is_none(), "{place:?}");
    assert_eq!(till.s.backup_notice(), Some(BackupNotice::Failed));

    // A new one goes there at the next look, though nothing was sold since.
    till.look(now()).await;
    let id = till.status().await.places[0].id.clone();
    assert!(api::backup::backup_check_place(&till.s, id).await.unwrap());
    assert_eq!(till.s.backup_notice(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_week_without_a_copy_elsewhere_is_worth_a_word() {
    let (same_disk, drive) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // In a test the folder is on the disk the till's data is on: a copy there saves nobody.
    let till = Till::new(&[(same_disk.path(), false)]).await;
    let start = now();
    till.look(start).await;
    assert!(till.status().await.places[0].same_disk);
    till.look(start + 30 * DAY).await;
    assert_eq!(till.s.backup_notice(), None, "they only practise");

    till.sells().await;
    till.look(start + 6 * DAY).await;
    assert_eq!(till.s.backup_notice(), None);
    till.look(start + 8 * DAY).await;
    assert_eq!(till.s.backup_notice(), Some(BackupNotice::Old { days: 8 }));
    // Not asked for: no word.
    api::backup::backup_remind_after(&till.s, 0).await.unwrap();
    till.look(start + 8 * DAY).await;
    assert_eq!(till.s.backup_notice(), None);
    api::backup::backup_remind_after(&till.s, 3).await.unwrap();
    till.look(start + 4 * DAY).await;
    assert_eq!(till.s.backup_notice(), Some(BackupNotice::Old { days: 4 }));

    // A copy that left it settles that.
    let at = till._dir.path().join("backup-config.json");
    let mut kept: serde_json::Value = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
    kept["places"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "drive", "to": { "kind": "folder", "path": drive.path() }, "online": true }));
    std::fs::write(&at, kept.to_string()).unwrap();
    api::backup::backup_copy_now(&till.s, "drive".into())
        .await
        .unwrap();
    assert_eq!(till.s.backup_notice(), None);
    assert!(till.status().await.safe_at.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_is_taken_away_as_one_file_and_noted() {
    let till = Till::new(&[]).await;
    let to = tempfile::tempdir().unwrap();
    till.picks.next(to.path().join("for my accountant"));
    let name = api::backup::backup_save_copy(&till.s, None).await.unwrap();
    assert_eq!(name.as_deref(), Some("for my accountant.db"));
    let bytes = std::fs::read(to.path().join("for my accountant.db")).unwrap();
    assert!(bytes.len() > 4096 && !bytes.starts_with(b"SQLite format 3"));
    let told: Vec<String> =
        sqlx::query_scalar("SELECT metadata_json FROM audit_events WHERE action = 'backup.copied'")
            .fetch_all(till.s.db.as_ref().unwrap().readers())
            .await
            .unwrap();
    assert_eq!(told.len(), 1);
    assert!(
        !told[0].contains(&*to.path().to_string_lossy()),
        "no folder: {}",
        told[0]
    );
    assert!(
        api::backup::backup_save_copy(&till.s, None)
            .await
            .unwrap()
            .is_none(),
        "cancelled"
    );
}
