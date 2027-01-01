//! Google Drive and OneDrive, against stand-ins that keep to their published rules: signing in,
//! files, and uploads that survive a cut line, a closed app and an hour that is over.

use drive_stand_in::{CLIENT_ID, CLIENT_SECRET, Of, StandIn};
use pos_application::link::CredentialStore;
use pos_sync_http::MemoryCredentials;
use pos_sync_http::drives::{Addresses, App, Asked, Company, DriveAccount, DriveError, Unfinished};
use pos_sync_http::drives::{sign_in, signed_in, which};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BOTH: [Of; 2] = [Of::Google, Of::Microsoft];

/// As the till keeps it: there after a restart.
#[derive(Default)]
struct Kept(Mutex<HashMap<String, String>>);

impl Unfinished for Kept {
    fn of(&self, file: &str) -> Option<String> {
        self.0.lock().unwrap().get(file).cloned()
    }
    fn keep(&self, file: &str, address: Option<&str>) {
        let mut all = self.0.lock().unwrap();
        match address {
            Some(a) => all.insert(file.into(), a.into()),
            None => all.remove(file),
        };
    }
}

fn app(drive: &StandIn, client_id: &str) -> App {
    let (sign_in, api) = drive.addresses();
    let (company, secret) = match drive.of() {
        Of::Google => (Company::Google, Some(CLIENT_SECRET)),
        Of::Microsoft => (Company::Microsoft, None),
    };
    App::new(company, client_id, secret, Some(Addresses { sign_in, api })).unwrap()
}

struct Person {
    drive: StandIn,
    app: App,
    kept: Arc<MemoryCredentials>,
}

impl Person {
    async fn new(of: Of) -> Self {
        let drive = StandIn::start(of).await;
        let app = app(&drive, CLIENT_ID);
        let code = sign_in(&app).await.unwrap();
        assert_eq!(signed_in(&app, &code).await, Ok(Asked::Waiting));
        drive.approve();
        let Asked::SignedIn(token) = signed_in(&app, &code).await.unwrap() else {
            panic!("not signed in");
        };
        let kept = Arc::new(MemoryCredentials::default());
        kept.set_refresh_token(token).await.unwrap();
        Self { drive, app, kept }
    }

    fn account(&self) -> DriveAccount {
        DriveAccount::new(self.app.clone(), self.kept.clone()).unwrap()
    }
}

/// A file in which no part is like another.
fn file(dir: &Path, name: &str, size: usize) -> (PathBuf, Vec<u8>) {
    let mut n = size as u64 | 1;
    let bytes: Vec<u8> = (0..size)
        .map(|_| {
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            (n >> 24) as u8
        })
        .collect();
    let at = dir.join(name);
    std::fs::write(&at, &bytes).unwrap();
    (at, bytes)
}

#[tokio::test]
async fn the_owner_signs_in_on_their_phone() {
    for of in BOTH {
        let drive = StandIn::start(of).await;
        let app = app(&drive, CLIENT_ID);
        let code = sign_in(&app).await.unwrap();
        assert_eq!(code.user_code, "GQVQ-JKEC");
        assert!(code.page.starts_with("https://"), "{}", code.page);
        assert!(!format!("{code:?}").contains("device-code"), "not in a log");
        drive.decline();
        assert_eq!(signed_in(&app, &code).await, Ok(Asked::Declined));
        let code = sign_in(&app).await.unwrap();
        drive.let_the_code_run_out();
        assert_eq!(signed_in(&app, &code).await, Ok(Asked::Expired));

        let unknown = self::app(&drive, "somebody-else");
        assert!(sign_in(&unknown).await.is_err());
        drive.offline(true);
        assert_eq!(sign_in(&app).await.unwrap_err(), DriveError::Offline);
    }
}

#[tokio::test]
async fn files_go_there_and_come_back() {
    let dir = tempfile::tempdir().unwrap();
    for of in BOTH {
        let me = Person::new(of).await;
        let there = me.account();
        assert!(there.owner().await.unwrap().unwrap().contains("uwan"));
        assert_eq!(there.files().await.unwrap(), []);
        // More than a page of them, and one of several pieces.
        let sizes = [40, 9_000_000, 4_194_304, 327_680, 7];
        let mut all = Vec::new();
        for (n, size) in sizes.into_iter().enumerate() {
            let name = format!("pos.daily.{n}.db");
            let (from, bytes) = file(dir.path(), &name, size);
            there.put(&name, &from, &Kept::default()).await.unwrap();
            all.push((name, bytes));
        }
        let mut found = there.files().await.unwrap();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        let there_now: Vec<u64> = found.iter().map(|f| f.size).collect();
        assert_eq!(there_now, sizes.map(|s| s as u64), "{of:?}");
        for (name, bytes) in &all {
            let to = dir.path().join("back");
            there.get(name, &to).await.unwrap();
            assert!(std::fs::read(&to).unwrap() == *bytes, "{of:?} {name}");
        }
        // One of the same name takes the other's place.
        let (from, bytes) = file(dir.path(), "again", 1234);
        there.put(&all[0].0, &from, &Kept::default()).await.unwrap();
        let same: Vec<_> = me.drive.files().into_iter().filter(|f| f.0 == all[0].0).collect();
        assert!(same.len() == 1 && same[0].1 == bytes, "{of:?}");
        there.remove(&all[1].0).await.unwrap();
        there.remove(&all[1].0).await.unwrap();
        assert_eq!(there.files().await.unwrap().len(), 4);
        let gone = there.get(&all[1].0, &dir.path().join("none")).await;
        assert!(matches!(gone, Err(DriveError::Refused(_))), "{gone:?}");
    }
}

const ALL: usize = 9_000_000;

/// No more was sent than the file and one piece twice.
fn went_on(me: &Person) {
    let sent = me.drive.heard_bytes();
    assert!(
        sent < ALL + 5_000_000,
        "{:?}: {sent} bytes for {ALL}",
        me.drive.of()
    );
}

#[tokio::test]
async fn an_upload_goes_on_where_it_was_cut() {
    let dir = tempfile::tempdir().unwrap();
    let (from, bytes) = file(dir.path(), "backup", ALL);
    for of in BOTH {
        for cut in [0, 1, 300_000, 5_000_000, 8_900_000, 8_999_999] {
            let me = Person::new(of).await;
            me.drive.cut_after(cut);
            // The line comes back at once: nobody hears of it.
            me.account().put("backup", &from, &Kept::default()).await.unwrap();
            assert!(me.drive.files()[0].1 == bytes, "{of:?} cut after {cut}");
            went_on(&me);
        }
    }
}

#[tokio::test]
async fn an_upload_goes_on_after_the_app_was_closed() {
    let dir = tempfile::tempdir().unwrap();
    let (from, bytes) = file(dir.path(), "backup", ALL);
    for of in BOTH {
        // Half way, and as the last piece has arrived.
        for after in [5_000_000, ALL as u64] {
            let me = Person::new(of).await;
            let kept = Kept::default();
            let account = me.account();
            me.drive.offline_after(after);
            let closed = async {
                while !me.drive.is_offline() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            };
            let first = tokio::select! {
                done = account.put("backup", &from, &kept) => Some(done),
                () = closed => None,
            };
            let all_there = after == ALL as u64;
            match &first {
                None => {}
                Some(Ok(()) | Err(DriveError::Offline)) if all_there => {}
                Some(done) => panic!("{of:?} offline after {after}: {done:?}"),
            }
            me.drive.offline(false);
            me.drive.an_hour_later();
            if first != Some(Ok(())) {
                me.account().put("backup", &from, &kept).await.unwrap();
            }
            let files = me.drive.files();
            assert!(
                files.len() == 1 && files[0].1 == bytes,
                "{of:?} offline after {after}"
            );
            went_on(&me);
            assert!(kept.0.lock().unwrap().is_empty(), "nothing is left to do");
        }

        // The company forgets an upload after a week: from the start then.
        let me = Person::new(of).await;
        let kept = Kept::default();
        let (_, api) = me.drive.addresses();
        let forgotten = api.replace("/api", "/upload/77");
        kept.keep(&which("backup", &from).unwrap(), Some(&forgotten));
        me.account().put("backup", &from, &kept).await.unwrap();
        assert!(me.drive.files()[0].1 == bytes);
    }
}

#[tokio::test]
async fn what_goes_wrong_is_told_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (from, _) = file(dir.path(), "backup", 400_000);
    for of in BOTH {
        let me = Person::new(of).await;
        let there = me.account();
        there.put("backup", &from, &Kept::default()).await.unwrap();

        me.drive.room(Some(500_000));
        let e = there.put("more", &from, &Kept::default()).await.unwrap_err();
        assert_eq!(e, DriveError::Full, "{of:?}");
        me.drive.room(None);

        // An hour is over: a new token, and nobody hears of it.
        me.drive.an_hour_later();
        there.files().await.unwrap();

        me.drive.busy(1);
        assert_eq!(there.files().await.unwrap_err(), DriveError::Busy);
        me.drive.offline(true);
        assert_eq!(there.files().await.unwrap_err(), DriveError::Offline);
        me.drive.offline(false);

        me.drive.revoke();
        assert_eq!(there.files().await.unwrap_err(), DriveError::SignIn, "{of:?}");
        let nobody = DriveAccount::new(me.app.clone(), Arc::new(MemoryCredentials::default())).unwrap();
        assert_eq!(nobody.files().await.unwrap_err(), DriveError::SignIn);
    }
}

/// Microsoft gives a new lasting token at each use and ends the old one: the new one is kept.
#[tokio::test]
async fn the_newest_token_is_kept() {
    let me = Person::new(Of::Microsoft).await;
    let first = me.kept.get_refresh_token().await.unwrap();
    for _ in 0..3 {
        me.drive.an_hour_later();
        // Another start of the app each time.
        me.account().files().await.unwrap();
    }
    assert_ne!(me.kept.get_refresh_token().await.unwrap(), first);
}

#[tokio::test]
async fn a_folder_that_was_thrown_away_is_made_anew() {
    let me = Person::new(Of::Google).await;
    let dir = tempfile::tempdir().unwrap();
    let (from, bytes) = file(dir.path(), "backup", 1000);
    let there = me.account();
    there.put("backup", &from, &Kept::default()).await.unwrap();
    me.drive.empty();
    there.put("backup", &from, &Kept::default()).await.unwrap();
    assert!(me.drive.files() == [("backup".to_owned(), bytes)]);
}

#[test]
fn only_a_safe_address_is_used() {
    for (sign_in, api) in [
        ("http://oauth2.example.com", "https://api.example.com"),
        ("https://oauth2.example.com", "http://api.example.com"),
    ] {
        let at = Addresses {
            sign_in: sign_in.into(),
            api: api.into(),
        };
        assert!(App::new(Company::Google, "x", None, Some(at)).is_err());
    }
}
