//! Each till's backups in the cloud (ADR-028): sent in pieces, listed when whole, the newest
//! kept, never past the room there is, and gone with the business.

mod common;

use axum::http::{Method, StatusCode};
use cloud_api::Config;
use cloud_api::local::Cloud;
use cloud_api::sync::Appliers;
use common::{Tenant, bytes, call, new_backup, second_register, send_backup, tenant};
use pos_sync::backups::{BackupProgress, CloudBackup, KEPT, PIECE_BYTES};
use serde_json::{Value, json};

fn piece_len() -> usize {
    usize::try_from(PIECE_BYTES).unwrap()
}

/// A file of two whole pieces and a rest.
fn file(seed: u8) -> Vec<u8> {
    (0..piece_len() * 2 + 77)
        .map(|i| seed.wrapping_add(u8::try_from(i % 251).unwrap()))
        .collect()
}

fn cloud() -> Cloud {
    common::state_with(Appliers::standard())
}

async fn announce(s: &Cloud, t: &Tenant, new: &Value) -> (StatusCode, String) {
    call(
        s,
        Method::POST,
        "/v1/backups",
        Some(&t.device_token),
        Some(new.clone()),
    )
    .await
}

fn progress(have: u64, complete: bool) -> BackupProgress {
    BackupProgress { have, complete }
}

async fn list(s: &Cloud, token: &str, query: &str) -> Vec<CloudBackup> {
    let (code, text) = call(s, Method::GET, &format!("/v1/backups{query}"), Some(token), None).await;
    assert_eq!(code, StatusCode::OK, "{text}");
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn a_backup_goes_up_in_pieces_and_comes_back_the_same() {
    let s = cloud();
    let t = tenant(&s, "Shop").await;
    let file = file(1);
    let new = new_backup(&file, "2026-11-17T18:30:00Z");
    let id = new["backupId"].as_str().unwrap();
    let read = |text: &[u8]| serde_json::from_slice::<BackupProgress>(text).unwrap();
    let path = |n: usize| format!("/v1/backups/{id}/pieces/{n}");
    let put = async |n: usize, body: &[u8]| bytes(&s, Method::PUT, &path(n), &t.device_token, body).await;
    let parts: Vec<&[u8]> = file.chunks(piece_len()).collect();

    // Nothing is taken that was not announced.
    assert_eq!(put(0, parts[0]).await.0, StatusCode::NOT_FOUND);
    let (code, text) = announce(&s, &t, &new).await;
    assert_eq!(code, StatusCode::OK, "{text}");
    assert_eq!(read(text.as_bytes()), progress(0, false));

    // Out of order, damaged, or too short: refused, and nothing is stored.
    assert_eq!(put(1, parts[1]).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(put(0, parts[1]).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(put(0, &parts[0][1..]).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(s.vault().keys().is_empty());

    let (code, text) = put(0, parts[0]).await;
    assert_eq!((code, read(&text)), (StatusCode::OK, progress(1, false)));
    // The answer was lost: the same piece again changes nothing.
    assert_eq!(read(&put(0, parts[0]).await.1), progress(1, false));
    // The till restarts and asks where it was.
    assert_eq!(
        read(announce(&s, &t, &new).await.1.as_bytes()),
        progress(1, false)
    );
    // Not listed, and not to be read, before it is whole.
    assert!(list(&s, &t.device_token, "").await.is_empty());
    let get = async |n: usize| bytes(&s, Method::GET, &path(n), &t.device_token, b"").await;
    assert_eq!(get(0).await.0, StatusCode::NOT_FOUND);

    put(1, parts[1]).await;
    assert_eq!(read(&put(2, parts[2]).await.1), progress(3, true));
    assert_eq!(read(announce(&s, &t, &new).await.1.as_bytes()), progress(3, true));

    let owner = format!("?businessId={}", t.business);
    for all in [
        list(&s, &t.device_token, "").await,
        list(&s, &t.user_token, &owner).await,
    ] {
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].backup_id.as_str(), all[0].register_id), (id, t.register));
        assert_eq!((all[0].register_code.as_str(), all[0].about.sales), ("R01", 3));
        assert_eq!(all[0].size_bytes, u64::try_from(file.len()).unwrap());
    }
    let mut back = Vec::new();
    for n in 0..3 {
        let (code, part) = get(n).await;
        assert_eq!(code, StatusCode::OK);
        back.extend_from_slice(&part);
    }
    assert!(back == file, "the file came back changed");
    assert_eq!(get(3).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_till_reads_its_own_backups_and_the_owner_every_tills() {
    let s = cloud();
    let one = tenant(&s, "Shop").await;
    let two = second_register(&s, &one).await;
    let first = send_backup(&s, &one, b"till one", "2026-11-17T18:30:00Z").await;
    let second = send_backup(&s, &two, b"till two", "2026-11-17T19:30:00Z").await;
    let ids = |all: Vec<CloudBackup>| all.into_iter().map(|b| b.backup_id).collect::<Vec<_>>();
    assert_eq!(
        ids(list(&s, &one.device_token, "").await),
        std::slice::from_ref(&first)
    );
    let owner = format!("?businessId={}", one.business);
    assert_eq!(
        ids(list(&s, &one.user_token, &owner).await),
        [second.clone(), first.clone()]
    );
    let other = format!("/v1/backups/{second}/pieces/0");
    let (code, _) = bytes(&s, Method::GET, &other, &one.device_token, b"").await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    let (code, _) = bytes(&s, Method::PUT, &other, &one.device_token, b"till two").await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    let (code, got) = bytes(&s, Method::GET, &format!("{other}{owner}"), &one.user_token, b"").await;
    assert_eq!((code, &got[..]), (StatusCode::OK, &b"till two"[..]));
}

#[tokio::test]
async fn the_newest_backups_of_each_till_are_kept() {
    let s = cloud();
    let one = tenant(&s, "Shop").await;
    let two = second_register(&s, &one).await;
    send_backup(&s, &two, b"the other till", "2026-10-01T08:00:00Z").await;
    for day in 1..=KEPT + 2 {
        let at = format!("2026-11-{day:02}T18:30:00Z");
        send_backup(&s, &one, format!("day {day}").as_bytes(), &at).await;
    }
    let days: Vec<String> = list(&s, &one.device_token, "")
        .await
        .into_iter()
        .map(|b| b.about.created_at[..10].to_owned())
        .collect();
    assert_eq!(days.len(), KEPT);
    assert_eq!(
        (days[0].as_str(), days[KEPT - 1].as_str()),
        ("2026-11-09", "2026-11-03")
    );
    assert_eq!(list(&s, &two.device_token, "").await.len(), 1);
    // The files of the others are gone too.
    assert_eq!(s.vault().keys().len(), KEPT + 1);
}

#[tokio::test]
async fn what_the_store_still_holds_is_counted_and_deleted_later() {
    let s = cloud();
    let one = tenant(&s, "Shop").await;
    s.vault().lock(true);
    for day in 1..=KEPT + 2 {
        let at = format!("2026-11-{day:02}T18:30:00Z");
        send_backup(&s, &one, format!("day {day}").as_bytes(), &at).await;
    }
    let stored = async || pos_cloud_db::directory::stored(s.directory()).await.unwrap();
    assert_eq!(list(&s, &one.device_token, "").await.len(), KEPT);
    assert_eq!(s.vault().keys().len(), KEPT + 2);
    assert_eq!(stored().await, 5 * 9, "held files take room");
    s.vault().lock(false);
    send_backup(&s, &one, b"day A", "2026-11-20T18:30:00Z").await;
    assert_eq!(s.vault().keys().len(), KEPT);
    assert_eq!(stored().await, 5 * 7);
}

#[tokio::test]
async fn no_backup_is_taken_past_the_room_there_is() {
    let config = Config {
        backup_limit_bytes: 20,
        ..common::config()
    };
    let s = Cloud::in_memory(config).unwrap();
    let (a, b) = (tenant(&s, "A").await, tenant(&s, "B").await);
    send_backup(&s, &a, b"twelve bytes", "2026-11-17T18:30:00Z").await;
    // The room is everyone's together.
    let new = new_backup(b"nine more", "2026-11-17T18:30:00Z");
    let (code, text) = announce(&s, &b, &new).await;
    assert_eq!(code, StatusCode::CONFLICT, "{text}");
    assert!(text.contains("SYNC_BACKUPS_FULL"), "{text}");
    send_backup(&s, &b, b"only8!!!", "2026-11-17T18:30:00Z").await;
}

#[tokio::test]
async fn a_description_that_does_not_add_up_is_refused() {
    let s = cloud();
    let t = tenant(&s, "Shop").await;
    let good = new_backup(b"a till", "2026-11-17T18:30:00Z");
    for (at, wrong) in [
        ("/backupId", json!("../../other")),
        ("/sizeBytes", json!(0)),
        ("/sizeBytes", json!(PIECE_BYTES + 1)),
        ("/sizeBytes", json!(1u64 << 40)),
        ("/pieces", json!([])),
        ("/pieces/0", json!("X".repeat(64))),
        ("/about/fileName", json!("")),
        ("/about/kind", json!("k".repeat(101))),
        ("/about/createdAt", json!("yesterday")),
        ("/about/sales", json!(-1)),
    ] {
        let mut new = good.clone();
        *new.pointer_mut(at).unwrap() = wrong;
        let (code, text) = announce(&s, &t, &new).await;
        assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY, "{at}: {text}");
    }
}

#[tokio::test]
async fn a_deleted_business_leaves_no_backup() {
    let s = Cloud::in_memory(Config {
        deletion_grace_days: 0,
        ..common::config()
    })
    .unwrap();
    let (t, other) = (tenant(&s, "Shop").await, tenant(&s, "Other").await);
    send_backup(&s, &t, &file(3), "2026-11-17T18:30:00Z").await;
    send_backup(&s, &other, b"stays", "2026-11-17T18:30:00Z").await;
    // One that was never finished.
    announce(&s, &t, &new_backup(b"half", "2026-11-18T18:30:00Z")).await;
    let (code, text) = call(
        &s,
        Method::POST,
        &format!("/v1/businesses/{}/deletion", t.business),
        Some(&t.user_token),
        Some(json!({"confirmName": t.name})),
    )
    .await;
    assert_eq!(code, StatusCode::ACCEPTED, "{text}");
    // While the store holds a file, the business is not said to be gone.
    s.vault().lock(true);
    s.wake_due().await.unwrap_err();
    assert_eq!(s.vault().keys().len(), 4);
    s.vault().lock(false);
    s.wake_due().await.unwrap();
    assert_eq!(s.vault().keys().len(), 1);
    let left = pos_cloud_db::directory::stored(s.directory()).await.unwrap();
    assert_eq!(left, 5);
}
