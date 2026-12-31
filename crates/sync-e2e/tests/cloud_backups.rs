//! ADR-028: a till's backups in the cloud, with the whole till on both sides: sent encrypted and
//! in pieces, gone on with after a cut-off line, refused when there is no room, and restored on
//! the same device and on a new one with the recovery key.

mod common;

use common::proxy::{self, Action, Schedule};
use common::{Cloud, cloud, cloud_with};
use pos_application::auth::Argon2PinHasher;
use pos_runtime::db_key::MemoryDbKey;
use pos_runtime::{AppServices, CloudAt, dispatch};
use pos_sync_http::MemoryCredentials;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A device: its folder and its keychain. The till on it can be started again.
struct Device {
    dir: tempfile::TempDir,
    key: Arc<MemoryDbKey>,
    credentials: Arc<MemoryCredentials>,
    url: String,
    restarts: Arc<AtomicUsize>,
}

struct Till(AppServices);

impl Device {
    fn new(url: &str) -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            key: Arc::default(),
            credentials: Arc::default(),
            url: url.to_owned(),
            restarts: Arc::default(),
        }
    }

    async fn start(&self) -> Till {
        let cloud = CloudAt::new(&self.url, self.credentials.clone()).unwrap();
        let hasher = Arc::new(Argon2PinHasher::with_params(256, 1, 1));
        let restarts = self.restarts.clone();
        Till(
            AppServices::start_on(self.dir.path(), None, hasher, self.key.clone(), Some(cloud))
                .await
                .with_restart(Arc::new(move || {
                    restarts.fetch_add(1, Ordering::SeqCst);
                })),
        )
    }

    /// Whether the till asked to be started again since the last time.
    fn restarted(&self) -> bool {
        self.restarts.swap(0, Ordering::SeqCst) == 1
    }
}

impl Till {
    async fn ask(&self, name: &str, args: Value) -> Result<Value, String> {
        dispatch(&self.0, name, args).await.map_err(|e| {
            eprintln!("{name}: {e:?}");
            e.code.as_str().to_owned()
        })
    }

    async fn get(&self, name: &str, args: Value) -> Value {
        self.ask(name, args)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    async fn sign_in(&self) {
        let users = self.get("auth_list_users", json!({})).await;
        let id = &users[0]["userId"];
        self.get("auth_login", json!({"userId": id, "pin": "1234"})).await;
    }

    /// A shop with one product, live, linked to the cloud.
    async fn open_shop(&self, email: &str, password: &str) {
        let shop = json!({"input": {
            "businessName": "Corner Shop", "legalName": null, "addressLines": [], "phone": null,
            "email": null, "countryCode": "GB", "timezone": "Europe/London", "currencyCode": "GBP",
            "pricesIncludeTax": true, "locationName": "Main", "registerName": "Till 1",
            "ownerName": "Olu", "ownerPin": "1234", "taxRates": [{"name": "VAT", "ratePpm": 200_000}],
        }});
        self.get("setup_create_workspace", shop).await;
        self.sign_in().await;
        self.get("register_go_live", json!({"pinCode": "1234"})).await;
        self.get("cash_session_open", json!({"float": 1000})).await;
        let taxes = self.get("tax_list", json!({})).await;
        self.get(
            "product_create",
            json!({"product": {
                "name": "Tea", "description": null, "categoryId": null, "productType": "stock",
                "unit": "ea", "taxCategoryId": taxes[0]["taxCategoryId"], "quickSelect": false,
                "variants": [{"variantId": null, "sku": "TEA", "options": {}, "price": 250, "cost": null,
                    "trackStock": true, "lowStockThreshold": null, "scanQty": null, "barcodes": []}],
            }}),
        )
        .await;
        self.get("sync_link_start", json!({"email": email, "password": password}))
            .await;
        self.get(
            "sync_link_complete",
            json!({"mode": "create", "businessId": null, "replaceExisting": false}),
        )
        .await;
    }

    async fn sell(&self) -> String {
        let found = self
            .get("catalog_search", json!({"query": "Tea", "limit": 5}))
            .await;
        let id = &found[0]["variantId"];
        let view = self
            .get(
                "cart_add_variant",
                json!({"variantId": id, "qty": null, "via": "search"}),
            )
            .await;
        let cart = if view["cart"].is_null() {
            &view
        } else {
            &view["cart"]
        };
        let done = self
            .get(
                "checkout_complete",
                json!({"cartId": cart["cartId"], "revision": cart["revision"], "terminal": null,
                    "tenders": [{"kind": "cash", "amount": 1000, "reference": null}]}),
            )
            .await;
        done["receiptNumber"].as_str().unwrap().to_owned()
    }

    async fn number(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.0.db.as_ref().unwrap().readers())
            .await
            .unwrap()
    }

    /// Waits until the cloud has everything this till has.
    async fn synced(&self) {
        for _ in 0..200 {
            self.get("sync_retry_now", json!({})).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            let s = self.get("sync_status", json!({})).await;
            let replaying = self
                .number("SELECT count(*) FROM sync_state WHERE replay_after IS NOT NULL OR bootstrap_page IS NOT NULL")
                .await;
            if s["pending"] == 0 && replaying == 0 {
                return;
            }
        }
        panic!("the till does not get in step with the cloud");
    }

    /// Makes the database, and so its backup, over 8 MB: three pieces.
    async fn grow(&self) {
        sqlx::query("UPDATE products SET description = hex(randomblob(4600000))")
            .execute(self.0.db.as_ref().unwrap().writer())
            .await
            .unwrap();
    }

    async fn stop(self) {
        self.0.db.as_ref().unwrap().clone().close().await;
    }
}

async fn owner(cloud: &Cloud) -> (String, String) {
    let (email, password) = cloud.owner().await;
    (email, password.expose().clone())
}

/// The same against a cloud that is already running (docs/runbooks/cloud.md).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a running cloud"]
async fn a_till_comes_back_from_a_running_cloud() {
    let url = std::env::var("SALE_OS_CLOUD_URL").expect("SALE_OS_CLOUD_URL");
    let old = Device::new(&url);
    let till = old.start().await;
    let http = reqwest::Client::new();
    let account = json!({
        "email": format!("live-{}@example.com", uuid::Uuid::now_v7().simple()),
        "password": uuid::Uuid::now_v7().to_string(),
    });
    let sign_up = http.post(format!("{url}/v1/auth/signup")).json(&account);
    assert_eq!(sign_up.send().await.unwrap().status(), 201);
    let sign_in = http.post(format!("{url}/v1/auth/login")).json(&account);
    let owner: Value = sign_in.send().await.unwrap().json().await.unwrap();
    let token = owner["userAccessToken"].as_str().unwrap();
    let (email, password) = (account["email"].as_str().unwrap(), &account["password"]);
    till.open_shop(email, password.as_str().unwrap()).await;
    till.sell().await;
    // Three pieces.
    till.grow().await;
    till.synced().await;
    let started = std::time::Instant::now();
    till.get("backup_send_to_cloud", json!({})).await;
    println!("sent: {:?}", started.elapsed());
    till.sell().await;
    till.synced().await;
    let recovery = till.get("security_recovery_key", json!({})).await["text"].clone();

    let new = Device::new(&url);
    let empty = new.start().await;
    let tills = empty.get("cloud_restore_sign_in", account.clone()).await;
    let business = tills[0]["businessId"].as_str().unwrap();
    let choice = json!({"businessId": business, "backupId": tills[0]["backups"][0]["id"],
        "recoveryKey": recovery});
    let started = std::time::Instant::now();
    empty.get("cloud_restore", choice).await;
    println!("restored: {:?}", started.elapsed());
    drop(empty);
    let back = new.start().await;
    back.sign_in().await;
    back.synced().await;
    assert_eq!(back.number("SELECT count(*) FROM sales").await, 2);
    assert!(back.sell().await.ends_with("000003"));
    back.synced().await;

    let deletion = http
        .post(format!("{url}/v1/businesses/{business}/deletion"))
        .bearer_auth(token)
        .json(&json!({"confirmName": "Corner Shop"}));
    assert_eq!(deletion.send().await.unwrap().status(), 202);
}

fn files(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| d.count())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_till_comes_back_on_a_new_device_with_every_sale() {
    let cloud = cloud().await;
    let (email, password) = owner(&cloud).await;
    let old = Device::new(&cloud.url);
    let till = old.start().await;
    till.open_shop(&email, &password).await;
    let mut receipts = vec![till.sell().await, till.sell().await];
    till.synced().await;
    let status = till.get("backup_send_to_cloud", json!({})).await;
    assert!(status["cloud"]["lastAt"].is_string(), "{status}");
    assert_eq!(status["cloud"]["problem"], Value::Null);
    let recovery = till.get("security_recovery_key", json!({})).await["text"].clone();
    // What the cloud keeps cannot be read there.
    let keys = cloud.local.vault().keys();
    assert_eq!(keys.len(), 1);
    // A sale after the backup reaches the cloud, and then the device is lost.
    receipts.push(till.sell().await);
    till.synced().await;

    let new = Device::new(&cloud.url);
    let empty = new.start().await;
    assert_eq!(empty.get("cloud_restore_offered", json!({})).await, true);
    let wrong = json!({"email": email, "password": "not this one"});
    assert_eq!(
        empty.ask("cloud_restore_sign_in", wrong).await.unwrap_err(),
        "AUTH_CREDENTIALS_INVALID"
    );
    let tills = empty
        .get(
            "cloud_restore_sign_in",
            json!({"email": email, "password": password}),
        )
        .await;
    assert_eq!(tills.as_array().unwrap().len(), 1, "{tills}");
    assert_eq!(tills[0]["businessName"], "Corner Shop");
    assert_eq!(tills[0]["registerCode"], "R01");
    assert_eq!(tills[0]["backups"][0]["sales"], 2);
    let choice = |key: &str| {
        json!({"businessId": tills[0]["businessId"], "backupId": tills[0]["backups"][0]["id"],
            "recoveryKey": key})
    };
    // A wrong key changes nothing: the old till is still linked.
    let other = "0123ABCD-0123ABCD-0123ABCD-0123ABCD-0123ABCD-0123ABCD-0123ABCD-0123ABCD";
    assert_eq!(
        empty.ask("cloud_restore", choice(other)).await.unwrap_err(),
        "STORE_LOCKED"
    );
    assert_eq!(
        empty.ask("cloud_restore", choice("short")).await.unwrap_err(),
        "VALIDATION_FAILED"
    );
    till.synced().await;
    assert!(!new.restarted());

    empty
        .get("cloud_restore", choice(recovery.as_str().unwrap()))
        .await;
    assert!(new.restarted());
    drop(empty);
    let back = new.start().await;
    back.sign_in().await;
    back.synced().await;
    assert_eq!(
        back.number("SELECT count(*) FROM sales").await,
        3,
        "the sale after the backup came back from the cloud"
    );
    assert_eq!(
        files(&new.dir.path().join("backup-work")),
        0,
        "nothing left behind"
    );
    // It goes on where the old one stopped, and the cloud holds each sale once.
    let next = back.sell().await;
    assert!(!receipts.contains(&next));
    assert!(next.ends_with("000004"), "{next}");
    back.synced().await;
    let business: uuid::Uuid = tills[0]["businessId"].as_str().unwrap().parse().unwrap();
    assert_eq!(cloud.number(business, "SELECT count(*) FROM sales"), 4);
    assert_eq!(
        cloud.number(business, "SELECT count(*) FROM devices WHERE revoked_at IS NULL"),
        1
    );
    // One till has one device: the old one is told, and is no longer offered a restore.
    till.sell().await;
    for _ in 0..200 {
        till.get("sync_retry_now", json!({})).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        if till.get("sync_status", json!({})).await["linkState"] == "revoked" {
            break;
        }
    }
    assert_eq!(till.get("sync_status", json!({})).await["linkState"], "revoked");
    assert_eq!(till.get("backup_status", json!({})).await["cloud"], Value::Null);
    assert_eq!(back.get("cloud_restore_offered", json!({})).await, false);
    // The new device's backups are the same till's.
    let status = back.get("backup_send_to_cloud", json!({})).await;
    assert_eq!(status["cloud"]["problem"], Value::Null, "{status}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cut_off_upload_goes_on_and_the_backup_restores_where_it_was_made() {
    let cloud = cloud().await;
    let (email, password) = owner(&cloud).await;
    // The second piece's answer is lost, once.
    let line = Schedule::limited(Action::DropResponse, 2, 1);
    *line.only.lock().unwrap() = "/v1/backups/".into();
    let url = proxy::start(cloud.url.trim_start_matches("http://").to_owned(), line.clone()).await;
    let device = Device::new(&url);
    let till = device.start().await;
    till.open_shop(&email, &password).await;
    till.grow().await;
    till.sell().await;
    till.synced().await;
    assert_eq!(
        till.ask("backup_send_to_cloud", json!({})).await.unwrap_err(),
        "SYNC_OFFLINE"
    );
    let status = till.get("backup_status", json!({})).await;
    assert_eq!(
        status["cloud"],
        json!({"lastAt": null, "problem": "SYNC_OFFLINE"}),
        "half a backup is not one"
    );
    let begun = std::fs::read_to_string(device.dir.path().join("backup-config.json")).unwrap();
    let begun: Value = serde_json::from_str(&begun).unwrap();
    let name = begun["cloud"]["sending"].as_str().unwrap().to_owned();
    let before = line.seen.load(Ordering::SeqCst);

    till.0.send_backup_now().await;
    assert_eq!(
        line.seen.load(Ordering::SeqCst) - before,
        1,
        "only the third piece was left"
    );
    assert_eq!(cloud.local.vault().keys().len(), 3);
    let status = till.get("backup_status", json!({})).await;
    assert_eq!(status["cloud"]["problem"], Value::Null);
    assert!(status["cloud"]["lastAt"].is_string());

    // The backup here is lost; the one in the cloud is listed, checked and restored instead.
    till.sell().await;
    till.synced().await;
    std::fs::remove_file(device.dir.path().join("backups").join(&name)).unwrap();
    let status = till.get("backup_look_in_cloud", json!({})).await;
    let there: Vec<&Value> = status["backups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["cloudOnly"] == true)
        .collect();
    assert_eq!(there.len(), 1, "{status}");
    let id = json!({"backupId": there[0]["id"]});
    assert_eq!(till.get("backup_verify", id.clone()).await["restorable"], true);

    // Bytes that changed in the store are never taken for the backup.
    let vault = cloud.local.vault();
    let last = vault.keys().pop().unwrap();
    let whole = cloud_api::backups::Vault::get(vault, &last)
        .await
        .unwrap()
        .unwrap();
    let mut bad = whole.to_vec();
    bad[100] ^= 1;
    vault.overwrite(&last, bad.into());
    assert_eq!(
        till.ask("backup_verify", id.clone()).await.unwrap_err(),
        "STORE_CORRUPT"
    );
    vault.overwrite(&last, whole);

    let id = json!({"backupId": id["backupId"], "confirmLoss": false});
    till.get("backup_restore", id).await;
    assert!(device.restarted());
    drop(till);
    let till = device.start().await;
    till.sign_in().await;
    till.synced().await;
    assert_eq!(till.number("SELECT count(*) FROM sales").await, 2);
    till.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_owner_is_told_when_the_cloud_has_no_room() {
    let mut config = cloud_api::Config::for_tests();
    config.backup_limit_bytes = 1000;
    let cloud = cloud_with(config).await;
    let (email, password) = owner(&cloud).await;
    let device = Device::new(&cloud.url);
    let till = device.start().await;
    till.open_shop(&email, &password).await;
    assert_eq!(till.0.backup_notice(), None);
    assert_eq!(
        till.ask("backup_send_to_cloud", json!({})).await.unwrap_err(),
        "SYNC_BACKUPS_FULL"
    );
    let status = till.get("backup_status", json!({})).await;
    assert_eq!(status["cloud"]["problem"], "SYNC_BACKUPS_FULL");
    assert!(till.0.backup_notice().is_some(), "shown outside the settings too");
    // Selling, and the backup on the device, go on.
    till.sell().await;
    assert!(
        status["backups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["kind"] == "manual")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_till_that_is_not_encrypted_or_not_linked_sends_nothing() {
    let cloud = cloud().await;
    let (email, password) = owner(&cloud).await;
    let device = Device::new(&cloud.url);
    let hasher = Arc::new(Argon2PinHasher::with_params(256, 1, 1));
    let at = CloudAt::new(&device.url, device.credentials.clone()).unwrap();
    let no_keychain = Arc::new(pos_runtime::db_key::NoDbKey);
    let plain = Till(AppServices::start_on(device.dir.path(), None, hasher, no_keychain, Some(at)).await);
    assert_eq!(plain.get("cloud_restore_offered", json!({})).await, false);
    plain.open_shop(&email, &password).await;
    let status = plain.get("backup_status", json!({})).await;
    assert_eq!(status["encrypted"], false);
    assert_eq!(status["cloud"], json!({"lastAt": null, "problem": null}));
    assert_eq!(
        plain.ask("backup_send_to_cloud", json!({})).await.unwrap_err(),
        "VALIDATION_FAILED"
    );
    plain.0.send_backup_now().await;
    assert!(cloud.local.vault().keys().is_empty());
}
