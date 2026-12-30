//! A shop's life against a cloud that is already running, over HTTP alone: Cloudflare's own
//! runtime (`wrangler dev`), or staging after a deployment (docs/runbooks/cloud.md).
//!
//! `SALE_OS_CLOUD_URL=... cargo test -p sync-e2e --test live -- --ignored --nocapture`
//!
//! It makes an account and a business of its own and asks for that business's deletion at the
//! end. With `SALE_OS_CLOUD_GRACE=0`, for a cloud whose `POS_DELETION_GRACE_DAYS` is 0, it
//! waits until the business is gone.

mod common;

use common::{Register, register_at};
use pos_application::link::OwnerSession;
use pos_application::sync::{Next, OsRandom, SyncTransport, SyncWorker, TransportError};
use pos_domain::catalog::ProductInput;
use pos_domain::{Money, Quantity, Secret, cart::AddVia};
use pos_sync::backups::{BackupAbout, NewBackup, PIECE_BYTES};
use pos_sync::reports::{GroupBy, SalesReport};
use pos_sync::{PushRequest, PushResponse, ResultStatus};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Sends every batch three times at once, as a till on a bad line might.
struct Thrice(Arc<pos_sync_http::DeviceSession>);

#[async_trait::async_trait]
impl SyncTransport for Thrice {
    async fn push(&self, req: PushRequest) -> Result<PushResponse, TransportError> {
        let (a, b, c) = tokio::join!(
            self.0.push(req.clone()),
            self.0.push(req.clone()),
            self.0.push(req)
        );
        let all = [a?, b?, c?];
        for i in 0..all[0].results.len() {
            let applied = all
                .iter()
                .filter(|r| r.results[i].status == ResultStatus::Applied)
                .count();
            assert_eq!(applied, 1, "an event was applied {applied} times");
        }
        Ok(all[0].clone())
    }
}

struct Http {
    url: String,
    client: reqwest::Client,
}

impl Http {
    async fn send(&self, method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> (u16, Value) {
        let method = method.parse().unwrap();
        let mut req = self.client.request(method, format!("{}{path}", self.url));
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        if let Some(body) = body {
            req = req.json(&body);
        }
        let res = req.send().await.unwrap();
        let status = res.status().as_u16();
        (status, res.json().await.unwrap_or(Value::Null))
    }
}

async fn reprice(r: &Register, name: &str, price: i64) {
    let id: String = sqlx::query_scalar("SELECT product_id FROM products WHERE name = ?")
        .bind(name)
        .fetch_one(r.store.db().readers())
        .await
        .unwrap();
    let id = id.parse().unwrap();
    let p = r.catalog().get(&r.owner, id).await.unwrap();
    let mut input = ProductInput {
        other_name: None,
        name: p.name.clone(),
        description: p.description.clone(),
        category_id: p.category_id,
        product_type: p.product_type,
        unit: p.unit,
        tax_category_id: p.tax_category_id,
        quick_select: p.quick_select,
        icon: p.icon,
        colour: p.colour,
        variants: vec![pos_domain::catalog::VariantInput::simple(Money::from_minor(
            price,
        ))],
    };
    input.variants[0].id = Some(p.variants[0].id);
    r.catalog().update(&r.owner, id, p.version, input).await.unwrap();
}

/// The register sends a backup of three pieces, each twice at once, and both it and the owner
/// read it back whole.
async fn backup(r: &Register, client: &pos_sync_http::CloudClient, owner: &OwnerSession, business: Uuid) {
    let hex = |bytes: &[u8]| {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    // Bytes that no line could make smaller, as an encrypted file's are, and new each time.
    let mut state = Uuid::now_v7().as_u128() | 1;
    let file: Vec<u8> = (0..(2 * PIECE_BYTES + 1_000_000) / 8)
        .flat_map(|_| {
            state = state.wrapping_mul(0xda94_2042_e4dd_58b5);
            ((state >> 64) as u64).to_le_bytes()
        })
        .collect();
    let pieces: Vec<&[u8]> = file.chunks(PIECE_BYTES as usize).collect();
    let new = NewBackup {
        backup_id: hex(&file),
        size_bytes: file.len() as u64,
        pieces: pieces.iter().map(|p| hex(p)).collect(),
        about: BackupAbout {
            file_name: "pos.daily.1.db".into(),
            kind: "daily".into(),
            created_at: "2026-12-28T08:00:00Z".into(),
            schema_version: 1,
            outbox_sequence: 1,
            sales: 1,
            app_version: "0.1.0".into(),
        },
    };
    let id = &new.backup_id;
    let started = Instant::now();
    assert_eq!(r.session.start_backup(&new).await.unwrap().have, 0);
    let mut damaged = pieces[0].to_vec();
    damaged[7] ^= 1;
    assert!(r.session.send_backup_piece(id, 0, &damaged).await.is_err());
    for (n, piece) in (0..).zip(&pieces) {
        let (a, b) = tokio::join!(
            r.session.send_backup_piece(id, n, piece),
            r.session.send_backup_piece(id, n, piece)
        );
        assert_eq!((a.unwrap().have, b.unwrap().have), (n + 1, n + 1));
    }
    println!(
        "a backup of {} bytes sent, each piece twice: {:?}",
        file.len(),
        started.elapsed()
    );
    assert!(
        r.session.start_backup(&new).await.unwrap().complete,
        "it is there already"
    );
    assert_eq!(r.session.backups().await.unwrap().len(), 1);
    let started = Instant::now();
    let listed = client.owner_backups(owner, business).await.unwrap();
    assert_eq!((listed.len(), &listed[0].backup_id), (1, id));
    let mut back = Vec::new();
    for n in 0..3 {
        back.extend(client.owner_backup_piece(owner, business, id, n).await.unwrap());
    }
    assert!(back == file, "the backup came back changed");
    println!("and read by the owner: {:?}", started.elapsed());
}

/// Everything the register sold, as the cloud adds it up.
async fn report(r: &Register) -> SalesReport {
    let day: String = sqlx::query_scalar("SELECT business_date FROM sales LIMIT 1")
        .fetch_one(r.store.db().readers())
        .await
        .unwrap();
    r.session
        .sales_report(&day, &day, GroupBy::Register)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a running cloud"]
async fn a_shop_from_its_first_day_to_its_deletion() {
    let url = std::env::var("SALE_OS_CLOUD_URL").expect("SALE_OS_CLOUD_URL");
    let sales: i64 = std::env::var("SALE_OS_CLOUD_SALES").map_or(40, |n| n.parse().unwrap());
    // The till's own client sets up TLS for the process.
    let client = pos_sync_http::CloudClient::new(&url, "0.1.0").unwrap();
    let http = Http {
        url: url.clone(),
        client: reqwest::Client::new(),
    };
    let (status, health) = http.send("GET", "/v1/health", None, None).await;
    assert_eq!((status, &health["database"]), (200, &json!("ok")), "{health}");

    let started = Instant::now();
    let email = format!("live-{}@example.com", Uuid::now_v7().simple());
    let password = Uuid::now_v7().to_string();
    let account = json!({"email": email, "password": password});
    let (status, body) = http
        .send("POST", "/v1/auth/signup", None, Some(account.clone()))
        .await;
    assert_eq!(status, 201, "{body}");
    let (status, _) = http.send("POST", "/v1/auth/signup", None, Some(account)).await;
    assert_eq!(status, 409, "the same email again");
    println!("sign-up, twice: {:?}", started.elapsed());
    let password = Secret::new(password);

    // Register 1: sales of three items made offline, then linked and sent.
    let one = register_at(&url, "1234").await;
    let items = [
        one.product("Cola", 120).await,
        one.product("Bread", 250).await,
        one.product("Gum", 75).await,
    ];
    one.go_live().await;
    let carts = one.carts();
    for _ in 0..sales {
        for item in &items[..2] {
            let unit = Some(Quantity::from_milli(1000));
            carts
                .add_variant(&one.owner, *item, unit, AddVia::Search)
                .await
                .unwrap();
        }
        one.sell(&carts, items[2], 1).await;
    }
    let started = Instant::now();
    let owner = one.sign_in(&email, &password).await;
    println!("sign-in: {:?}", started.elapsed());
    let linked = one.link.create(&one.owner, &owner, false).await.unwrap();
    let worker = SyncWorker::new(
        Arc::new(one.store.clone()),
        Arc::new(Thrice(one.session.clone())),
        one.clock.clone(),
        Arc::new(OsRandom),
    );
    let started = Instant::now();
    while worker.push_once().await.unwrap().next == Next::Immediately {}
    println!(
        "{sales} sales, each batch three times at once: {:?}",
        started.elapsed()
    );
    assert_eq!(one.sync().await, Next::Idle);
    let sum = |r: &SalesReport| {
        let count: i64 = r.rows.iter().map(|x| x.sales_count).sum();
        let gross: i64 = r.rows.iter().map(|x| x.gross_minor).sum();
        (count, gross)
    };
    assert_eq!(sum(&report(&one).await), (sales, sales * 445));

    backup(&one, &client, &owner, linked.business_id).await;

    // Register 2 joins, gets the catalogue, and both change one price while apart.
    let mut two = register_at(&url, "9999").await;
    let owner2 = two.sign_in(&email, &password).await;
    two.link
        .join(&two.owner, &owner2, linked.business_id)
        .await
        .unwrap();
    two.become_joined_owner().await;
    assert_eq!(two.local("SELECT count(*) FROM products").await, 3);
    assert_eq!(two.sync().await, Next::Idle);
    reprice(&one, "Cola", 130).await;
    reprice(&two, "Cola", 150).await;
    assert_eq!(one.sync().await, Next::Idle);
    assert_eq!(two.sync().await, Next::Idle);
    let conflicts = "SELECT count(*) FROM products WHERE name = 'Cola' AND sync_status = 'conflict'";
    assert_eq!((one.local(conflicts).await, two.local(conflicts).await), (0, 1));

    // The owner cuts register 2 off: it stops at its next word to the cloud.
    let token = Some(owner.token.expose().as_str());
    let (_, devices) = http.send("GET", "/v1/devices", token, None).await;
    let second = devices
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["registerCode"] == "R02")
        .unwrap();
    let path = format!("/v1/devices/{}/revoke", second["deviceId"].as_str().unwrap());
    assert_eq!(http.send("POST", &path, token, None).await.0, 204);
    let pulled = two.worker.pull_once().await.unwrap().next;
    assert_eq!(pulled, Next::Stopped("SYNC_DEVICE_REVOKED"));

    // And has it all removed.
    let path = format!("/v1/businesses/{}/deletion", linked.business_id);
    let name = Some(json!({"confirmName": "Corner Shop"}));
    let (status, body) = http.send("POST", &path, token, name).await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(one.sync().await, Next::Stopped("SYNC_DEVICE_REVOKED"));
    if std::env::var("SALE_OS_CLOUD_GRACE").as_deref() == Ok("0") {
        let gone = async {
            while http.send("GET", "/v1/businesses", token, None).await.1 != json!([]) {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(60), gone)
            .await
            .expect("the business is still there");
        println!("the business is gone");
    }
}
