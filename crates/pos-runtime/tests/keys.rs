//! The owner's key: printed as a sheet, replaced by a new one, and the lock on a data export.

use pos_application::auth::Argon2PinHasher;
use pos_domain::ErrorCode;
use pos_local_db::crypto::{DbKey, key_opens};
use pos_runtime::db_key::{DbKeyStore, MemoryDbKey, Slot};
use pos_runtime::dto::{CreateWorkspaceInput, TaxRateInput};
use pos_runtime::{AppServices, FileDialog, api};
use serde_json::json;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot::Receiver;

const PIN: &str = "1234";

/// Answers every dialog with the path given last.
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
}

struct Device {
    dir: tempfile::TempDir,
    keys: Arc<MemoryDbKey>,
    picks: Picks,
    restarts: Arc<AtomicUsize>,
}

impl Device {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            keys: Arc::default(),
            picks: Picks::default(),
            restarts: Arc::default(),
        }
    }

    async fn start(&self) -> AppServices {
        let restarts = self.restarts.clone();
        AppServices::start_with(
            self.dir.path(),
            None,
            Arc::new(Argon2PinHasher::with_params(8, 1, 1)),
            self.keys.clone(),
        )
        .await
        .with_file_dialog(Arc::new(self.picks.clone()))
        .with_restart(Arc::new(move || {
            restarts.fetch_add(1, Ordering::Relaxed);
        }))
    }

    fn pick(&self, path: impl Into<PathBuf>) {
        *self.picks.0.lock().unwrap() = Some(path.into());
    }
}

async fn shop(s: &AppServices) {
    let input = CreateWorkspaceInput {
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
    };
    let made = api::app::setup_create_workspace(s, input).await.unwrap();
    api::app::auth_login(s, made.owner_user_id, PIN.into())
        .await
        .unwrap();
}

async fn sign_in(s: &AppServices) {
    let who = api::app::auth_list_users(s).await.unwrap();
    api::app::auth_login(s, who[0].user_id, PIN.into()).await.unwrap();
}

fn backups_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "db"))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_key_takes_the_place_of_one_that_was_seen() {
    let till = Device::new();
    let s = till.start().await;
    shop(&s).await;
    let stick = tempfile::tempdir().unwrap();
    till.pick(stick.path());
    api::backup::backup_add_folder(&s).await.unwrap();
    api::backup::backup_now(&s).await.unwrap();
    let seen = api::backup::security_recovery_key(&s).await.unwrap();
    let old = DbKey::from_recovery_key(&seen.text).unwrap();
    let on_the_stick = backups_in(stick.path());
    assert_eq!(on_the_stick.len(), 1);

    let e = api::backup::security_recovery_key_change(&s, "9999".into())
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::AuthPinInvalid);
    assert_eq!(till.restarts.load(Ordering::Relaxed), 0);
    api::backup::security_recovery_key_change(&s, PIN.into())
        .await
        .unwrap();
    assert_eq!(till.restarts.load(Ordering::Relaxed), 1);
    drop(s);

    let s = till.start().await;
    sign_in(&s).await;
    let now = api::backup::security_recovery_key(&s).await.unwrap();
    assert_ne!(now.number, seen.number);
    let new = DbKey::from_recovery_key(&now.text).unwrap();
    let database = till.dir.path().join("pos.db");
    assert!(key_opens(&database, &new).await && !key_opens(&database, &old).await);
    let status = api::backup::backup_status(&s).await.unwrap();
    assert!(!status.recovery_key_confirmed, "the new one is on no paper yet");
    assert!(status.backups.iter().all(|b| b.old_key));

    // What the till does by itself soon after: its own backups open with the new key only, and a new
    // one is on the stick. Of the older one there the page says that it needs the old key.
    s.settle_keys().await;
    for b in backups_in(&till.dir.path().join("backups")) {
        assert!(key_opens(&b, &new).await && !key_opens(&b, &old).await, "{b:?}");
    }
    let there = backups_in(stick.path());
    assert_eq!(there.len(), 2);
    for b in &there {
        assert_eq!(key_opens(b, &old).await, on_the_stick.contains(b));
        assert_eq!(key_opens(b, &new).await, !on_the_stick.contains(b));
    }
    assert_eq!(till.keys.read(Slot::Previous).await.unwrap(), None);
    std::fs::remove_dir_all(till.dir.path().join("backups")).unwrap();
    let status = api::backup::backup_status(&s).await.unwrap();
    assert_eq!(status.backups.iter().filter(|b| b.old_key).count(), 1);
    // It comes back with the paper from then.
    let before = status.backups.iter().find(|b| b.old_key).unwrap().id.clone();
    let e = api::backup::backup_restore(&s, before.clone(), true, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::StoreLocked);
    let e = api::backup::backup_restore(&s, before.clone(), true, Some(now.text.clone()))
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::StoreLocked, "today's key does not open it");
    let told: Vec<String> = sqlx::query_scalar(
        "SELECT metadata_json FROM audit_events WHERE action = 'security.recovery_key_changed'",
    )
    .fetch_all(s.db.as_ref().unwrap().readers())
    .await
    .unwrap();
    assert_eq!(told.len(), 1);
    assert!(told[0].contains(&seen.number) && told[0].contains(&now.number));
    assert!(!told[0].contains(&now.groups[0]));

    api::backup::backup_restore(&s, before, true, Some(seen.text))
        .await
        .unwrap();
    assert!(key_opens(&database, &new).await, "the till keeps today's key");
    drop(s);
    let s = till.start().await;
    sign_in(&s).await;
    let key = api::backup::security_recovery_key(&s).await.unwrap();
    assert_eq!(key.number, now.number);
}

/// A keychain that is a file: as durable as the system's, and there for the next process.
struct FileKeys(PathBuf);

impl FileKeys {
    fn all(&self) -> std::collections::BTreeMap<String, String> {
        std::fs::read(&self.0)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl DbKeyStore for FileKeys {
    async fn read(&self, slot: Slot) -> Result<Option<DbKey>, String> {
        let kept = self.all().remove(&format!("{slot:?}"));
        kept.map(|k| DbKey::from_recovery_key(&k).map_err(|e| e.to_string()))
            .transpose()
    }
    async fn write(&self, slot: Slot, key: Option<&DbKey>) -> Result<(), String> {
        let mut all = self.all();
        match key {
            Some(key) => all.insert(format!("{slot:?}"), key.stored()),
            None => all.remove(&format!("{slot:?}")),
        };
        let new = self.0.with_extension("new");
        std::fs::write(&new, serde_json::to_vec(&all).unwrap()).map_err(|e| e.to_string())?;
        std::fs::rename(&new, &self.0).map_err(|e| e.to_string())
    }
}

async fn start_in(dir: &Path) -> AppServices {
    let hasher = Arc::new(Argon2PinHasher::with_params(8, 1, 1));
    AppServices::start_with(
        &dir.join("till"),
        None,
        hasher,
        Arc::new(FileKeys(dir.join("keys"))),
    )
    .await
}

/// Killed at any moment while its key changes, a till opens again with everything in it, and so does
/// each of its backups. The process that is killed is this test once more.
#[test]
fn a_till_that_is_killed_while_its_key_changes_opens_again() {
    const ME: &str = "a_till_that_is_killed_while_its_key_changes_opens_again";
    let rt = tokio::runtime::Runtime::new().unwrap();
    if let Some(dir) = std::env::var_os("CHANGES_ITS_KEY_IN") {
        rt.block_on(async {
            loop {
                let s = start_in(Path::new(&dir)).await;
                sign_in(&s).await;
                s.settle_keys().await;
                api::backup::security_recovery_key_change(&s, PIN.into())
                    .await
                    .unwrap();
            }
        });
    }
    let kills = std::env::var("KEY_KILLS").map_or(12, |n| n.parse().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let look = || async {
        let s = start_in(dir.path()).await;
        let db = s.db.as_ref().unwrap_or_else(|e| panic!("{e:?}")).clone();
        sign_in(&s).await;
        let changes: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_events WHERE action = 'security.recovery_key_changed'",
        )
        .fetch_one(db.readers())
        .await
        .unwrap();
        let whole: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(db.readers())
            .await
            .unwrap();
        assert_eq!(whole, "ok");
        let keys = FileKeys(dir.path().join("keys"));
        let mut kept = Vec::new();
        for slot in [Slot::Current, Slot::Previous] {
            kept.extend(keys.read(slot).await.unwrap());
        }
        for b in backups_in(&dir.path().join("till").join("backups")) {
            let mut opens = false;
            for key in &kept {
                opens |= key_opens(&b, key).await;
            }
            assert!(opens, "{b:?} opens with none of {} keys", kept.len());
        }
        db.close().await;
        changes
    };
    rt.block_on(async {
        let s = start_in(dir.path()).await;
        shop(&s).await;
        api::backup::backup_now(&s).await.unwrap();
        s.db.as_ref().unwrap().clone().close().await;
    });
    let mut changes = 0;
    for n in 0..kills {
        let mut till = std::process::Command::new(std::env::current_exe().unwrap())
            .args([ME, "--exact"])
            .env("CHANGES_ITS_KEY_IN", dir.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Spread over the first changes.
        let drawn = u64::from(uuid::Uuid::now_v7().into_bytes()[15]);
        std::thread::sleep(std::time::Duration::from_millis(150 + drawn * 6));
        till.kill().unwrap();
        till.wait().unwrap();
        let now = rt.block_on(look());
        assert!(now >= changes, "kill {n}: a change that was recorded is gone");
        changes = now;
    }
    println!("{kills} kills, {changes} changes of the key");
    assert!(changes > 0, "the key was never changed");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sheet_goes_to_the_printer_and_nowhere_else() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let paper = Arc::new(Mutex::new(Vec::new()));
    let out = paper.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let mut conn = conn;
            conn.set_read_timeout(Some(std::time::Duration::from_millis(300)))
                .ok();
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = conn.read(&mut buf) {
                out.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        }
    });
    let till = Device::new();
    let s = till.start().await;
    shop(&s).await;
    let printer = json!({"input": {"deviceId": null, "kind": "receipt_printer", "role": null, "name": "Front",
        "config": {"connection": {"kind": "network", "host": "127.0.0.1", "port": port}, "profileId": "TM-T88V"},
        "enabled": true, "baseVersion": null}});
    pos_runtime::dispatch(&s, "device_save", printer).await.unwrap();
    let key = api::backup::security_recovery_key(&s).await.unwrap();
    let words = json!({"words": {"title": "Recovery key", "about": format!("Key {}", key.number),
        "steps": ["Keep it away from this till.", "මෙය ටිල් එකෙන් ඈත්ව තබන්න."]}});
    let done = pos_runtime::dispatch(&s, "security_key_sheet_print", words)
        .await
        .unwrap();
    assert_ne!(done["result"], "failed", "{done}");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let printed = pos_receipts::escpos::decode(&paper.lock().unwrap());
    for group in &key.groups {
        assert!(printed.contains(group), "{group} in {printed}");
    }
    assert!(printed.contains("Nuwan Stores") && printed.contains(&key.number));

    // Not in any file of the till, whatever the form: as text, or as the code's own letters.
    let letters: String = key.text.chars().filter(char::is_ascii_alphanumeric).collect();
    let mut folders = vec![till.dir.path().to_owned()];
    while let Some(dir) = folders.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let at = e.unwrap().path();
            if at.is_dir() {
                folders.push(at);
                continue;
            }
            let bytes = std::fs::read(&at).unwrap();
            for secret in [&key.groups[0], &letters] {
                assert!(
                    !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                    "{at:?}"
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_export_is_locked_with_a_password_that_is_no_short_one() {
    let till = Device::new();
    let s = till.start().await;
    shop(&s).await;
    let to = tempfile::tempdir().unwrap();
    till.pick(to.path().join("all.zip"));
    let e = api::backup::data_export_full(&s, Some("short".into()))
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationFailed);
    let password = api::backup::export_password_suggested().unwrap();
    assert!(password.len() >= api::backup::EXPORT_PASSWORD_SHORTEST);
    api::backup::data_export_full(&s, Some(password.clone()))
        .await
        .unwrap()
        .unwrap();
    let bytes = std::fs::read(to.path().join("all.zip")).unwrap();
    assert!(!bytes.windows(12).any(|w| w == b"Nuwan Stores"));
    assert!(
        bytes.windows(11).any(|w| w == b"tables/sale"),
        "the names are not hidden"
    );
    let told: Vec<String> =
        sqlx::query_scalar("SELECT metadata_json FROM audit_events WHERE action = 'data.exported'")
            .fetch_all(s.db.as_ref().unwrap().readers())
            .await
            .unwrap();
    assert!(told[0].contains("\"locked\":true") && !told[0].contains(&password));
}
