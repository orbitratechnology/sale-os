//! The second backup folder on a phone, against a folder that only this test opens: copies,
//! copies cut off, a folder that is gone, restore from it, and older settings.

use pos_runtime::api::{app, backup};
use pos_runtime::dto::{CreateWorkspaceInput, TaxRateInput};
use pos_runtime::{AppServices, BackupNotice, Chosen, FolderFile, PhoneFolder, Place};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
struct State {
    gone: bool,
    /// Only this many bytes of a backup arrive, and the copy then fails or claims to be whole.
    cut: Option<(usize, bool)>,
    /// What the user picks; none: they cancel.
    pick: Option<Place>,
    forgotten: Vec<String>,
}

/// A USB stick, seen through the system.
#[derive(Clone)]
struct Stick {
    dir: Arc<tempfile::TempDir>,
    state: Arc<Mutex<State>>,
}

impl Stick {
    fn new() -> Self {
        let stick = Self {
            dir: Arc::new(tempfile::tempdir().unwrap()),
            state: Arc::default(),
        };
        stick.with(|s| s.pick = Some(place("stick")));
        stick
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state.lock().unwrap())
    }

    fn at(&self, place: &Place, name: &str) -> io::Result<PathBuf> {
        assert!(!name.contains('/'), "{name}");
        if self.with(|s| s.gone) || place.key != "stick" {
            return Err(io::Error::new(io::ErrorKind::NotFound, "the stick is not there"));
        }
        Ok(self.dir.path().join(name))
    }

    fn names(&self) -> Vec<String> {
        let mut all: Vec<String> = std::fs::read_dir(self.dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        all.sort();
        all
    }
}

fn place(key: &str) -> Place {
    Place {
        key: key.into(),
        name: "Kingston 32 GB".into(),
    }
}

impl PhoneFolder for Stick {
    fn choose(&self) -> Chosen {
        let pick = self.with(|s| s.pick.clone());
        Box::pin(async { Ok(pick) })
    }

    fn files(&self, place: &Place) -> io::Result<Vec<FolderFile>> {
        std::fs::read_dir(self.at(place, "")?)?
            .map(|e| {
                let e = e?;
                Ok(FolderFile {
                    name: e.file_name().to_string_lossy().into_owned(),
                    size: e.metadata()?.len(),
                })
            })
            .collect()
    }

    fn put(&self, place: &Place, name: &str, from: &Path) -> io::Result<()> {
        let to = self.at(place, name)?;
        let cut = self.with(|s| s.cut).filter(|_| name.ends_with(".db"));
        let mut bytes = std::fs::read(from)?;
        if let Some((n, _)) = cut {
            bytes.truncate(n);
        }
        std::fs::write(to, bytes)?;
        match cut {
            Some((_, true)) => Err(io::Error::other("pulled out")),
            _ => Ok(()),
        }
    }

    fn get(&self, place: &Place, name: &str, to: &Path) -> io::Result<()> {
        std::fs::copy(self.at(place, name)?, to).map(drop)
    }

    fn remove(&self, place: &Place, name: &str) -> io::Result<()> {
        match std::fs::remove_file(self.at(place, name)?) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    fn forget(&self, place: &Place) {
        self.with(|s| s.forgotten.push(place.key.clone()));
    }
}

const PIN: &str = "1234";

fn workspace() -> CreateWorkspaceInput {
    CreateWorkspaceInput {
        from_setup_file: false,
        business_name: "Nuwan Stores".into(),
        shop_kind: None,
        colour: None,
        legal_name: None,
        address_lines: vec!["12 Galle Road".into(), "Colombo 3".into()],
        phone: Some("011 234 5678".into()),
        email: None,
        country_code: "LK".into(),
        timezone: "Asia/Colombo".into(),
        currency_code: "LKR".into(),
        prices_include_tax: true,
        location_name: "Main".into(),
        register_name: "Till 1".into(),
        owner_name: "Nuwan".into(),
        owner_pin: PIN.into(),
        tax_rates: vec![TaxRateInput {
            name: "VAT".into(),
            rate_ppm: 180_000,
        }],
    }
}

async fn start(dir: &Path, stick: &Stick) -> AppServices {
    let hasher = Arc::new(pos_application::auth::Argon2PinHasher::with_params(8, 1, 1));
    let s = AppServices::start_with_hasher(dir, None, hasher).await;
    s.set_phone_folder(Arc::new(stick.clone()));
    s
}

/// A shop with its owner signed in.
async fn shop(dir: &Path, stick: &Stick) -> (AppServices, pos_domain::UserId) {
    let s = start(dir, stick).await;
    let made = app::setup_create_workspace(&s, workspace()).await.unwrap();
    app::auth_login(&s, made.owner_user_id, PIN.into()).await.unwrap();
    (s, made.owner_user_id)
}

#[tokio::test]
async fn backups_are_copied_there_and_restored_from_there() {
    let (dir, stick) = (tempfile::tempdir().unwrap(), Stick::new());
    let (s, owner) = shop(dir.path(), &stick).await;
    let first = backup::backup_now(&s).await.unwrap();

    // The newest backup goes there at once, and every new one after it.
    let now = backup::backup_add_folder(&s).await.unwrap();
    assert_eq!(
        now.places.first().map(|p| p.name.as_str()),
        Some("Kingston 32 GB")
    );
    assert_eq!(stick.names(), [first.id.clone(), format!("{}.json", first.id)]);
    let second = backup::backup_now(&s).await.unwrap();
    assert_eq!(stick.names().len(), 4);
    let now = backup::backup_status(&s).await.unwrap();
    assert_eq!(now.places[0].problem, None);
    assert!(now.backups.iter().all(|b| b.only_in.is_none()));

    // The phone loses its own backups. The stick still has them, whole.
    std::fs::remove_dir_all(dir.path().join("backups")).unwrap();
    let now = backup::backup_status(&s).await.unwrap();
    let ids: Vec<&str> = now.backups.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, [second.id.as_str(), first.id.as_str()]);
    assert!(
        now.backups
            .iter()
            .all(|b| b.only_in.as_deref() == Some("Kingston 32 GB") && b.size_kb > 0)
    );
    let check = backup::backup_verify(&s, first.id.clone()).await.unwrap();
    assert!(check.restorable, "{check:?}");

    backup::backup_restore(&s, first.id.clone(), true, None)
        .await
        .unwrap();
    let left = std::fs::read_dir(dir.path().join("backup-work")).unwrap().count();
    assert_eq!(left, 0, "no copy of the shop's data is left lying about");

    // After the restart the folder is known, and is used again.
    let s = start(dir.path(), &stick).await;
    app::auth_login(&s, owner, PIN.into()).await.unwrap();
    let now = backup::backup_status(&s).await.unwrap();
    assert_eq!(
        now.places.first().map(|p| p.name.as_str()),
        Some("Kingston 32 GB")
    );
    let third = backup::backup_now(&s).await.unwrap();
    assert!(stick.names().contains(&format!("{}.json", third.id)));

    let now = backup::backup_remove_place(&s, now.places[0].id.clone())
        .await
        .unwrap();
    assert!(now.places.is_empty());
    assert_eq!(stick.with(|s| s.forgotten.clone()), ["stick"]);
}

#[tokio::test]
async fn a_copy_cut_off_is_told_and_never_offered() {
    let (dir, stick) = (tempfile::tempdir().unwrap(), Stick::new());
    let (s, _) = shop(dir.path(), &stick).await;
    backup::backup_add_folder(&s).await.unwrap();
    // Whether the system says so or not.
    for fails in [true, false] {
        stick.with(|s| s.cut = Some((1000, fails)));
        let made = backup::backup_now(&s).await.unwrap();
        let now = backup::backup_status(&s).await.unwrap();
        assert!(now.places[0].problem.is_some(), "fails: {fails}");
        assert_eq!(s.backup_notice(), Some(BackupNotice::Failed));
        assert!(stick.names().contains(&made.id));
        assert!(!stick.names().contains(&format!("{}.json", made.id)));
        std::fs::remove_file(dir.path().join("backups").join(&made.id)).unwrap();
        let now = backup::backup_status(&s).await.unwrap();
        assert!(
            now.backups.iter().all(|b| b.id != made.id),
            "a half copy is offered"
        );
    }
    // A later copy works and says so. What was cut off long ago goes, and nothing else.
    std::fs::write(stick.dir.path().join("pos.daily.1700000000000.db"), b"half").unwrap();
    std::fs::write(stick.dir.path().join("holiday.jpg"), b"mine").unwrap();
    stick.with(|s| s.cut = None);
    backup::backup_now(&s).await.unwrap();
    let now = backup::backup_status(&s).await.unwrap();
    assert_eq!(now.places[0].problem, None);
    assert_eq!(s.backup_notice(), None);
    let names = stick.names();
    assert!(names.contains(&"holiday.jpg".into()));
    assert!(!names.contains(&"pos.daily.1700000000000.db".into()));
}

#[tokio::test]
async fn a_stick_that_is_gone_stops_nothing() {
    let (dir, stick) = (tempfile::tempdir().unwrap(), Stick::new());
    let (s, _) = shop(dir.path(), &stick).await;
    backup::backup_add_folder(&s).await.unwrap();
    stick.with(|s| s.gone = true);
    let made = backup::backup_now(&s).await.unwrap();
    let now = backup::backup_status(&s).await.unwrap();
    assert!(now.backups.iter().any(|b| b.id == made.id));
    // It went home for the night: said on the page, and nobody is called.
    assert!(now.places[0].away && now.places[0].problem.is_none());
    assert_eq!(s.backup_notice(), None);
    // Cancelling keeps the folder; one that cannot be written says so at once.
    stick.with(|s| s.pick = None);
    let now = backup::backup_add_folder(&s).await.unwrap();
    assert_eq!(now.places.len(), 1);
    stick.with(|s| s.pick = Some(place("other")));
    assert!(backup::backup_add_folder(&s).await.is_err());
    assert_eq!(backup::backup_status(&s).await.unwrap().places.len(), 1);
    // Back again, it gets the newest at the next look, and not only the next backup.
    stick.with(|s| s.gone = false);
    s.look_after_backups(pos_domain::Timestamp::from_millis(1_800_000_000_000))
        .await
        .unwrap();
    assert!(!backup::backup_status(&s).await.unwrap().places[0].away);
}

#[tokio::test]
async fn only_the_newest_of_a_kind_stay() {
    let (dir, stick) = (tempfile::tempdir().unwrap(), Stick::new());
    let (s, _) = shop(dir.path(), &stick).await;
    backup::backup_add_folder(&s).await.unwrap();
    let mut made = Vec::new();
    for _ in 0..22 {
        made.push(backup::backup_now(&s).await.unwrap().id);
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    let names = stick.names();
    assert_eq!(names.iter().filter(|n| n.ends_with(".db")).count(), 20);
    assert!(!names.contains(&made[0]) && names.contains(&made[21]));
}

#[tokio::test]
async fn settings_from_before_still_load() {
    let (dir, stick) = (tempfile::tempdir().unwrap(), Stick::new());
    std::fs::write(
        dir.path().join("backup-config.json"),
        r#"{"secondaryFolder":"/media/usb","recoveryKeyConfirmedAt":1700000000000}"#,
    )
    .unwrap();
    let (s, _) = shop(dir.path(), &stick).await;
    let now = backup::backup_status(&s).await.unwrap();
    assert_eq!(now.places.first().map(|p| p.name.as_str()), Some("/media/usb"));
    assert!(now.recovery_key_confirmed);
}
