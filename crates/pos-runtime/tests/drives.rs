//! Backups in the owner's Google Drive or OneDrive, against stand-ins: signing in on a phone, one
//! encrypted copy a day, everything that goes wrong on the way, and a lost till that comes back.

use drive_stand_in::{CLIENT_ID, CLIENT_SECRET, Of, StandIn};
use pos_application::auth::Argon2PinHasher;
use pos_domain::{ErrorCode, Timestamp};
use pos_runtime::api::backup::{BackupPlaceDto, DriveAnswerDto};
use pos_runtime::api::{app, backup, recover};
use pos_runtime::db_key::MemoryDbKey;
use pos_runtime::drives::{Addresses, Company, DriveApp, MemoryDriveKeys};
use pos_runtime::dto::{CreateWorkspaceInput, TaxRateInput};
use pos_runtime::{AppServices, BackupNotice};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const PIN: &str = "1234";
const DAY: i64 = 24 * 3_600_000;

/// One round of the worker, some milliseconds from now.
async fn look(s: &AppServices, later: i64) {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = i64::try_from(since.unwrap().as_millis()).unwrap();
    s.look_after_backups(Timestamp::from_millis(now + later))
        .await
        .unwrap();
}

fn registered(drive: &StandIn) -> DriveApp {
    let (sign_in, api) = drive.addresses();
    let (company, secret) = match drive.of() {
        Of::Google => (Company::Google, Some(CLIENT_SECRET)),
        Of::Microsoft => (Company::Microsoft, None),
    };
    DriveApp::new(company, CLIENT_ID, secret, Some(Addresses { sign_in, api })).unwrap()
}

fn company(drive: &StandIn) -> Company {
    registered(drive).company
}

struct Device {
    dir: tempfile::TempDir,
    keys: Arc<MemoryDbKey>,
    permissions: Arc<MemoryDriveKeys>,
    restarts: Arc<AtomicUsize>,
}

impl Device {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            keys: Arc::default(),
            permissions: Arc::default(),
            restarts: Arc::default(),
        }
    }

    async fn start(&self, drive: &StandIn) -> AppServices {
        let restarts = self.restarts.clone();
        let hasher = Arc::new(Argon2PinHasher::with_params(8, 1, 1));
        let s = AppServices::start_with(self.dir.path(), None, hasher, self.keys.clone())
            .await
            .with_restart(Arc::new(move || {
                restarts.fetch_add(1, Ordering::Relaxed);
            }));
        s.use_drives(vec![registered(drive)], self.permissions.clone());
        s
    }
}

async fn sign_in(s: &AppServices) {
    let who = app::auth_list_users(s).await.unwrap();
    app::auth_login(s, who[0].user_id, PIN.into()).await.unwrap();
}

async fn shop(s: &AppServices, name: &str) {
    let input = CreateWorkspaceInput {
        from_setup_file: false,
        business_name: name.into(),
        legal_name: None,
        address_lines: vec!["12 Temple Road".into()],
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
    app::setup_create_workspace(s, input).await.unwrap();
    sign_in(s).await;
}

/// Says yes on the phone, and waits until the till has heard it.
async fn agree(s: &AppServices, drive: &StandIn, place: Option<String>) {
    let code = backup::backup_drive_sign_in(s, company(drive), place)
        .await
        .unwrap();
    assert!(!code.user_code.is_empty() && code.page.starts_with("https://"));
    assert_eq!(
        backup::backup_drive_signed_in(s).await.unwrap(),
        DriveAnswerDto::Waiting
    );
    drive.approve();
    assert_eq!(
        backup::backup_drive_signed_in(s).await.unwrap(),
        DriveAnswerDto::Done
    );
}

async fn place(s: &AppServices) -> BackupPlaceDto {
    let now = backup::backup_status(s).await.unwrap();
    assert_eq!(now.places.len(), 1);
    now.places[0].clone()
}

/// The copy goes there by itself; this waits for it.
async fn until(what: &str, mut holds: impl AsyncFnMut() -> bool) {
    for _ in 0..600 {
        if holds().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never happened: {what}");
}

fn backups_there(drive: &StandIn) -> Vec<String> {
    let mut names: Vec<String> = drive.files().into_iter().map(|f| f.0).collect();
    names.retain(|n| n.ends_with(".db"));
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn a_drive_gets_one_encrypted_copy_a_day() {
    for of in [Of::Google, Of::Microsoft] {
        let drive = StandIn::start(of).await;
        let till = Device::new();
        let s = till.start(&drive).await;
        shop(&s, "Nuwan Stores").await;
        let status = backup::backup_status(&s).await.unwrap();
        assert_eq!(status.sign_in_to, [company(&drive)]);
        backup::backup_now(&s).await.unwrap();

        agree(&s, &drive, None).await;
        until("the first copy", async || place(&s).await.last_at.is_some()).await;
        let p = place(&s).await;
        assert!(
            p.online && !p.same_disk && p.company == Some(company(&drive)),
            "{p:?}"
        );
        assert!(p.name.contains(company(&drive).drive()), "{}", p.name);
        assert!(
            !p.name.contains("nuwan@"),
            "the address is not written out: {}",
            p.name
        );
        assert_eq!(backups_there(&drive).len(), 1);

        // Hours later nothing more goes there, the next day it does, and seven stay.
        look(&s, DAY / 8).await;
        assert_eq!(backups_there(&drive).len(), 1);
        for day in 1..10 {
            backup::backup_now(&s).await.unwrap();
            until("the copy that was asked for", async || {
                place(&s).await.sending.is_none() && backups_there(&drive).len() == (day + 1).min(7)
            })
            .await;
        }
        let descriptions = drive.files().into_iter().filter(|f| f.0.ends_with(".json"));
        assert_eq!(descriptions.count(), 7, "one beside each");

        // Read back and checked like any other copy.
        let id = place(&s).await.id;
        assert!(backup::backup_check_place(&s, id.clone()).await.unwrap());
        drive.damage(backups_there(&drive).last().unwrap());
        assert!(!backup::backup_check_place(&s, id.clone()).await.unwrap());
        assert!(place(&s).await.damaged);
        assert_eq!(s.backup_notice(), Some(BackupNotice::Failed));

        // Nobody there or on the way can read anything of the shop.
        let key = backup::security_recovery_key(&s).await.unwrap();
        let heard = drive.heard();
        for secret in [
            "Nuwan Stores",
            "Temple Road",
            "Till 1",
            "SQLite format 3",
            &key.groups[0],
        ] {
            let there = heard.windows(secret.len()).any(|w| w == secret.as_bytes());
            assert!(!there, "{of:?} heard {secret:?}");
        }
        // What the till remembers of it is no permission.
        for f in ["backup-config.json", "drive-uploads.json"] {
            let text = std::fs::read_to_string(till.dir.path().join(f)).unwrap();
            assert!(!text.contains("token") && !text.contains("nuwan@"), "{f}: {text}");
        }

        backup::backup_remove_place(&s, id).await.unwrap();
        assert!(backup::backup_status(&s).await.unwrap().places.is_empty());
        assert_eq!(backups_there(&drive).len(), 7, "those that are there stay");
    }
}

/// The first till ends with its runtime, as a program that is closed does.
#[test]
fn whatever_happens_to_the_line_the_copy_arrives() {
    let world = tokio::runtime::Runtime::new().unwrap();
    let drive = world.block_on(StandIn::start(Of::Google));
    let till = Device::new();
    let first = tokio::runtime::Runtime::new().unwrap();
    let made = first.block_on(async {
        let s = till.start(&drive).await;
        shop(&s, "Nuwan Stores").await;
        let made = backup::backup_now(&s).await.unwrap();
        // The line is cut in the middle of the first copy, and stays away.
        drive.cut_after(300_000);
        let code = backup::backup_drive_sign_in(&s, Company::Google, None)
            .await
            .unwrap();
        assert_eq!(code.minutes, 15);
        drive.approve();
        backup::backup_drive_signed_in(&s).await.unwrap();
        until("half of it", async || drive.heard_bytes() > 300_000).await;
        drive.offline(true);
        s.db.as_ref().unwrap().clone().close().await;
        made
    });
    first.shutdown_background();
    assert!(backups_there(&drive).is_empty());

    world.block_on(async {
        // The till is switched on the next day, and makes a newer backup before the line is back.
        let s = till.start(&drive).await;
        sign_in(&s).await;
        backup::backup_now(&s).await.unwrap();
        until("it is away", async || {
            let p = place(&s).await;
            p.away && p.sending.is_none()
        })
        .await;
        assert_eq!(
            s.backup_notice(),
            None,
            "a line that is down is no reason to call the owner"
        );
        drive.offline(false);
        let before = drive.asked();
        look(&s, 0).await;
        until("the one that had begun", async || {
            backups_there(&drive).contains(&made.id)
        })
        .await;
        let first = drive.files().into_iter().map(|f| f.0).next().unwrap();
        assert_eq!(first, made.id, "the one that had begun comes first");
        // It went on in the upload from before.
        let after = drive.asked().split_off(before.len());
        let goes_on = after.iter().find(|a| a.starts_with("PUT /upload/")).unwrap();
        assert!(before.contains(goes_on), "{goes_on} in {before:?}");
        until("the place knows it", async || place(&s).await.last_at.is_some()).await;
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_drive_and_a_permission_taken_back_are_said() {
    let drive = StandIn::start(Of::Microsoft).await;
    let till = Device::new();
    let s = till.start(&drive).await;
    shop(&s, "Nuwan Stores").await;
    backup::backup_now(&s).await.unwrap();
    drive.room(Some(1000));
    agree(&s, &drive, None).await;
    until("it is full", async || place(&s).await.full).await;
    assert_eq!(s.backup_notice(), Some(BackupNotice::Failed));
    drive.room(None);
    let id = place(&s).await.id;
    backup::backup_copy_now(&s, id.clone()).await.unwrap();
    until("there is room again", async || place(&s).await.last_at.is_some()).await;
    assert!(!place(&s).await.full);

    drive.revoke();
    backup::backup_now(&s).await.unwrap();
    until("it wants its owner", async || place(&s).await.sign_in).await;
    assert_eq!(s.backup_notice(), Some(BackupNotice::Failed));
    let asked = drive.asked().len();
    look(&s, 2 * DAY).await;
    assert_eq!(drive.asked().len(), asked, "it does not go on asking");
    // The same place goes on, whether it was chosen or added once more.
    for again in [Some(id.clone()), None] {
        agree(&s, &drive, again).await;
        until("it goes on", async || {
            let p = place(&s).await;
            !p.sign_in && p.sending.is_none() && backups_there(&drive).len() == 2
        })
        .await;
        assert_eq!(place(&s).await.id, id);
    }

    // The owner says no, or lets the code run out.
    backup::backup_drive_sign_in(&s, Company::Microsoft, None)
        .await
        .unwrap();
    drive.decline();
    assert_eq!(
        backup::backup_drive_signed_in(&s).await.unwrap(),
        DriveAnswerDto::Declined
    );
    assert_eq!(
        backup::backup_drive_signed_in(&s).await.unwrap(),
        DriveAnswerDto::Expired,
        "nothing waits any more"
    );
    drive.offline(true);
    let e = backup::backup_drive_sign_in(&s, Company::Microsoft, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::SyncOffline);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_till_comes_back_from_its_owners_drive() {
    for of in [Of::Google, Of::Microsoft] {
        let drive = StandIn::start(of).await;
        let till = Device::new();
        let s = till.start(&drive).await;
        shop(&s, "Nuwan Stores").await;
        // Another till's copies are in the same drive.
        let other = Device::new();
        let o = other.start(&drive).await;
        shop(&o, "Kamala Textiles").await;
        backup::backup_now(&o).await.unwrap();
        agree(&o, &drive, None).await;
        backup::backup_now(&s).await.unwrap();
        agree(&s, &drive, None).await;
        until("both copies", async || backups_there(&drive).len() == 2).await;
        until("both noted", async || place(&s).await.last_at.is_some()).await;
        let key = backup::security_recovery_key(&s).await.unwrap();
        drop(s);
        drop(till);

        let new = Device::new();
        let n = new.start(&drive).await;
        let ways = recover::recover_ways(&n).await.unwrap();
        assert_eq!(
            (ways.google, ways.microsoft),
            (of == Of::Google, of == Of::Microsoft)
        );
        recover::recover_drive_sign_in(&n, company(&drive)).await.unwrap();
        let waiting = recover::recover_drive_signed_in(&n).await.unwrap();
        assert_eq!(waiting.answer, DriveAnswerDto::Waiting);
        drive.approve();
        let there = recover::recover_drive_signed_in(&n).await.unwrap();
        assert_eq!((there.answer, there.found.len()), (DriveAnswerDto::Done, 2));
        let mine = there
            .found
            .iter()
            .find(|b| b.key.as_ref() == Some(&key.number))
            .expect("the paper says which");
        let e = recover::recover_here(&n, mine.id.clone(), None, None)
            .await
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::StoreLocked);
        let whose = recover::recover_check(&n, mine.id.clone(), Some(key.text.clone()))
            .await
            .unwrap();
        assert_eq!(whose.business, "Nuwan Stores");
        recover::recover_here(&n, mine.id.clone(), Some(key.text.clone()), None)
            .await
            .unwrap();
        assert_eq!(new.restarts.load(Ordering::Relaxed), 1);
        drop(n);

        // It goes on copying there without being asked.
        let n = new.start(&drive).await;
        sign_in(&n).await;
        let p = place(&n).await;
        assert!(p.company == Some(company(&drive)) && p.last_at.is_some(), "{p:?}");
        backup::backup_now(&n).await.unwrap();
        until("its next copy", async || backups_there(&drive).len() == 3).await;
        assert!(!place(&n).await.sign_in);
        // The other till's were left alone.
        let found = backup::backup_look_in_cloud(&n).await.unwrap();
        assert!(found.backups.iter().any(|b| b.only_in.is_some()));
    }
}

/// What is not encrypted goes to no company.
#[tokio::test(flavor = "multi_thread")]
async fn a_till_without_a_key_offers_no_drive() {
    let drive = StandIn::start(Of::Google).await;
    let dir = tempfile::tempdir().unwrap();
    let hasher = Arc::new(Argon2PinHasher::with_params(8, 1, 1));
    let s = AppServices::start_with_hasher(dir.path(), None, hasher).await;
    s.use_drives(vec![registered(&drive)], Arc::new(MemoryDriveKeys::default()));
    shop(&s, "Nuwan Stores").await;
    assert!(backup::backup_status(&s).await.unwrap().sign_in_to.is_empty());
    let e = backup::backup_drive_sign_in(&s, Company::Google, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationFailed);
    assert!(drive.asked().is_empty());
}
