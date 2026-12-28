//! The rules the tables and their queries keep by themselves, on ordinary SQLite.

use pos_cloud_db::business::{
    self, NewBusiness, NewDevice, Rotation, cancel_deletion, device_seen, ensure_register, insert_device,
    insert_refresh_token, record_unsent, request_deletion, revoke_device, spend_refresh_token,
};
use pos_cloud_db::local::LocalSql;
use pos_cloud_db::{DbError, Row, Sql, Value, directory, limits, schema, transaction};
use uuid::Uuid;

const MINUTE: i64 = 60_000;
const T0: i64 = 1_767_225_600_000;

fn rows(db: &LocalSql, sql: &str) -> Vec<Row> {
    Sql::query(db, sql, vec![]).unwrap()
}

fn number(db: &LocalSql, sql: &str) -> i64 {
    rows(db, sql)[0].int(0).unwrap()
}

/// A business's database with one register, and that register's device.
fn shop() -> (LocalSql, Uuid, Uuid) {
    let db = LocalSql::in_memory().unwrap();
    schema::create_business(&db, T0).unwrap();
    let new = NewBusiness {
        business_id: Uuid::now_v7(),
        owner_id: Uuid::now_v7(),
        name: "Corner Shop",
        country_code: "LK",
        timezone: "Asia/Colombo",
        currency_code: "LKR",
        currency_exponent: 2,
        prices_include_tax: true,
    };
    business::insert_business(&db, &new, T0).unwrap();
    let (register, device) = (Uuid::now_v7(), Uuid::now_v7());
    ensure_register(&db, Some(Uuid::now_v7()), register, "Till", Some("R01"))
        .unwrap()
        .unwrap();
    link(&db, register, device).unwrap();
    (db, register, device)
}

fn link(db: &LocalSql, register_id: Uuid, device_id: Uuid) -> Result<(), DbError> {
    let new = NewDevice {
        device_id,
        register_id,
        installation_id: Uuid::now_v7(),
        app_version: "0.1.0",
        os_info: None,
        registered_by: Uuid::now_v7(),
    };
    insert_device(db, &new, T0)
}

#[test]
fn opening_a_business_that_does_not_exist_writes_nothing() {
    let db = LocalSql::in_memory().unwrap();
    assert_eq!(schema::open_business(&db, T0), Ok(false));
    assert_eq!(number(&db, "SELECT count(*) FROM sqlite_master"), 0);
    schema::create_business(&db, T0).unwrap();
    schema::create_business(&db, T0 + 1).unwrap();
    assert_eq!(schema::open_business(&db, T0), Ok(true));
    let steps = i64::try_from(schema::BUSINESS.len()).unwrap();
    assert_eq!(number(&db, "SELECT count(*) FROM migrations"), steps);
}

/// An older cloud put back in place must not write to tables it does not know.
#[test]
fn a_database_from_a_newer_cloud_is_left_alone() {
    let (db, ..) = shop();
    db.script("INSERT INTO migrations VALUES (99, 0)").unwrap();
    let refused = schema::open_business(&db, T0).unwrap_err();
    assert!(!refused.is_final(), "the till keeps its events and tries again");
}

#[test]
fn a_transaction_that_fails_leaves_nothing() {
    let (db, ..) = shop();
    let r: Result<(), DbError> = transaction(&db, || {
        db.query("INSERT INTO claims VALUES ('sku', 'A', 'p')", vec![])?;
        db.query("INSERT INTO claims VALUES ('sku', 'A', 'q')", vec![])?;
        Ok(())
    });
    assert!(matches!(r, Err(DbError::Taken(_))), "{r:?}");
    assert_eq!(number(&db, "SELECT count(*) FROM claims"), 0);
    // And the next one works.
    transaction(&db, || {
        db.query("INSERT INTO claims VALUES ('sku', 'A', 'p')", vec![])
    })
    .unwrap();
    assert_eq!(number(&db, "SELECT count(*) FROM claims"), 1);
}

#[test]
fn receipt_codes_stay_unique_in_a_business() {
    let (db, first, _) = shop();
    let place = |id, location, code| ensure_register(&db, location, id, "Till", code).unwrap().unwrap();
    let second = place(Uuid::now_v7(), None, Some("R01"));
    assert_eq!(second.code, "R02", "R01 is the first register's");
    assert_eq!(place(Uuid::now_v7(), None, None).code, "R03");
    // One linked before keeps what it has, whatever it asks for.
    let again = place(first, Some(Uuid::now_v7()), Some("R09"));
    assert_eq!(
        (again.code.as_str(), again.location_id),
        ("R01", second.location_id)
    );
}

#[test]
fn a_register_has_one_active_device() {
    let (db, register, device) = shop();
    let taken = link(&db, register, Uuid::now_v7());
    assert!(matches!(taken, Err(DbError::Taken(_))), "{taken:?}");
    assert_eq!(revoke_device(&db, device, T0), Ok(Some(true)));
    assert_eq!(revoke_device(&db, device, T0), Ok(Some(false)));
    assert_eq!(revoke_device(&db, Uuid::now_v7(), T0), Ok(None));
    link(&db, register, Uuid::now_v7()).unwrap();
}

/// Every row written counts against a day's allowance, and tills ask twice a minute.
#[test]
fn being_heard_from_is_not_written_down_every_time() {
    let (db, register, device) = shop();
    let seen = |at| {
        assert_eq!(device_seen(&db, device, at), Ok(Some(true)));
        number(&db, "SELECT last_seen_at FROM devices")
    };
    assert_eq!(seen(T0), T0);
    assert_eq!(seen(T0 + 9 * MINUTE), T0);
    assert_eq!(seen(T0 + 11 * MINUTE), T0 + 11 * MINUTE);

    let said = |unsent, at| {
        record_unsent(&db, register, unsent, at).unwrap();
        number(&db, "SELECT unsent_at FROM registers")
    };
    assert_eq!(said(0, T0), T0);
    assert_eq!(said(0, T0 + MINUTE), T0);
    assert_eq!(said(3, T0 + MINUTE), T0 + MINUTE, "news is written at once");
    assert_eq!(said(3, T0 + 4 * MINUTE), T0 + 4 * MINUTE);
}

#[test]
fn a_refresh_token_works_once_and_a_copy_cuts_the_device_off() {
    let (db, register, device) = shop();
    let expires = T0 + 100 * MINUTE;
    insert_refresh_token(&db, device, 1, b"one", expires).unwrap();
    let spend = |n, hash: &[u8], at| spend_refresh_token(&db, device, n, hash, at).unwrap();
    assert_eq!(spend(1, b"guess", T0), Rotation::Unknown);
    assert_eq!(spend(2, b"one", T0), Rotation::Unknown);
    assert_eq!(
        spend(1, b"one", T0),
        Rotation::Spent {
            register_id: register
        }
    );
    insert_refresh_token(&db, device, 2, b"two", expires).unwrap();
    assert_eq!(spend(2, b"two", expires), Rotation::Expired);
    assert_eq!(spend(1, b"one", T0), Rotation::Reused);
    assert_eq!(spend(2, b"two", T0), Rotation::Revoked);
}

#[test]
fn spent_tokens_go_once_they_have_expired() {
    let (db, _, device) = shop();
    for n in 1..=20 {
        let at = T0 + n * MINUTE;
        insert_refresh_token(&db, device, n, &[1], at + 3 * MINUTE).unwrap();
        let r = spend_refresh_token(&db, device, n, &[1], at).unwrap();
        assert!(matches!(r, Rotation::Spent { .. }), "{n}: {r:?}");
    }
    assert!(number(&db, "SELECT count(*) FROM refresh_tokens") <= 4);
}

#[test]
fn a_deletion_can_be_cancelled_until_it_is_due() {
    let (db, _, device) = shop();
    assert_eq!(request_deletion(&db, T0 + MINUTE, T0), Ok(true));
    assert_eq!(
        request_deletion(&db, T0 + 9 * MINUTE, T0),
        Ok(false),
        "asked before"
    );
    assert_eq!(device_seen(&db, device, T0), Ok(Some(false)));
    assert_eq!(cancel_deletion(&db, T0), Ok(true));
    assert_eq!(cancel_deletion(&db, T0), Ok(false));
    assert_eq!(device_seen(&db, device, T0), Ok(Some(false)), "tills link again");
    request_deletion(&db, T0 + MINUTE, T0).unwrap();
    assert_eq!(cancel_deletion(&db, T0 + MINUTE), Ok(false), "too late");
}

#[test]
fn signing_in_too_often_must_wait_longer_each_time() {
    let db = LocalSql::in_memory().unwrap();
    schema::create_limits(&db, T0).unwrap();
    let attempt = |at| limits::attempt(&db, "email", at).unwrap();
    for _ in 0..limits::PER_WINDOW {
        assert_eq!(attempt(T0), None);
    }
    assert_eq!(attempt(T0), Some(MINUTE));
    // While blocked, an attempt changes nothing.
    let before = rows(&db, "SELECT * FROM attempts");
    assert_eq!(attempt(T0 + MINUTE / 2), Some(MINUTE / 2));
    assert_eq!(rows(&db, "SELECT * FROM attempts"), before);
    // Straight on: 2 minutes, 4, 8, ... and never more than an hour.
    let (mut at, mut waits) = (T0 + MINUTE, Vec::new());
    for _ in 0..8 {
        for _ in 0..limits::PER_WINDOW {
            assert_eq!(attempt(at), None);
        }
        let wait = attempt(at).unwrap();
        waits.push(wait / MINUTE);
        at += wait;
    }
    assert_eq!(waits, [2, 4, 8, 16, 32, 60, 60, 60]);
    // Another key is counted apart, and a quiet minute forgives.
    assert_eq!(limits::attempt(&db, "another", at), Ok(None));
    at += MINUTE;
    for _ in 0..limits::PER_WINDOW {
        assert_eq!(attempt(at), None);
    }
    assert_eq!(attempt(at), Some(MINUTE));
}

#[test]
fn limits_are_forgotten_when_they_no_longer_matter() {
    let db = LocalSql::in_memory().unwrap();
    assert_eq!(limits::forgettable(&db, T0), Ok(true), "nothing was ever counted");
    schema::create_limits(&db, T0).unwrap();
    limits::attempt(&db, "email", T0).unwrap();
    assert_eq!(limits::forgettable(&db, T0 + MINUTE / 2), Ok(false));
    assert_eq!(limits::forgettable(&db, T0 + MINUTE), Ok(true));
    for _ in 0..limits::PER_WINDOW {
        limits::attempt(&db, "email", T0).unwrap();
    }
    // Blocked until one minute, and its strike counts for one more.
    assert_eq!(limits::forgettable(&db, T0 + MINUTE), Ok(false));
    assert_eq!(limits::forgettable(&db, T0 + 2 * MINUTE), Ok(true));
}

#[tokio::test]
async fn the_directory_knows_whose_a_business_is() {
    let db = LocalSql::in_memory().unwrap().with_directory().unwrap();
    let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, email, made) in [
        (a, "a@example.com", true),
        (b, "b@example.com", true),
        (Uuid::now_v7(), "A@Example.com", false),
    ] {
        let r = directory::create_account(&db, id, email, "hash", T0).await;
        assert_eq!(r, Ok(made), "{email}");
    }
    assert_eq!(
        directory::account(&db, "A@EXAMPLE.COM")
            .await
            .unwrap()
            .map(|x| x.account_id),
        Some(a)
    );
    let shop = Uuid::now_v7();
    assert_eq!(directory::claim_business(&db, shop, a, T0).await, Ok(true));
    assert_eq!(
        directory::claim_business(&db, shop, a, T0).await,
        Ok(true),
        "again"
    );
    assert_eq!(directory::claim_business(&db, shop, b, T0).await, Ok(false));
    assert_eq!(directory::businesses_of(&db, a).await, Ok(vec![shop]));
    assert_eq!(directory::businesses_of(&db, b).await, Ok(vec![]));
    directory::forget_business(&db, shop).await.unwrap();
    assert_eq!(directory::owner_of(&db, shop).await, Ok(None));
}

#[test]
fn values_come_back_as_they_went_in() {
    let db = LocalSql::in_memory().unwrap();
    let sent = vec![
        Value::Null,
        Value::Int(-(1 << 53) + 1),
        Value::Text("කඩේ 🏪".into()),
        Value::Blob(vec![0, 255]),
    ];
    let back = Sql::query(&db, "SELECT ?1, ?2, ?3, ?4", sent.clone()).unwrap();
    assert_eq!(back, [Row(sent)]);
    let refused = Sql::query(&db, "SELECT ?1", vec![i64::MAX.into()]);
    assert_eq!(refused, Err(DbError::Range(i64::MAX)));
}
