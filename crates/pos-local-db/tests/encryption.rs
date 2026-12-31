//! ADR-023: the database and its backups are encrypted at rest (SQLCipher). Without the key a
//! file is unreadable and says so (`StoreError::Locked`); a database from before encryption,
//! and its backups, are converted on the first open with a key; a backup encrypted with
//! another computer's key is refused untouched.

mod common;

use pos_local_db::backup::{self, BackupKind};
use pos_local_db::crypto::{self, DbKey, FileKind};
use pos_local_db::{DbOptions, LocalDb, StoreError};
use sqlx::ConnectOptions;
use std::path::Path;

const SECRET: &str = "Very Secret Tea Co";

async fn write_name(db: &LocalDb) {
    sqlx::query("CREATE TABLE IF NOT EXISTS probe (v TEXT); INSERT INTO probe VALUES (?)")
        .bind(SECRET)
        .execute(db.writer())
        .await
        .unwrap();
}

async fn read_name(db: &LocalDb) -> String {
    sqlx::query_scalar("SELECT v FROM probe")
        .fetch_one(db.readers())
        .await
        .unwrap()
}

fn shows(path: &Path, text: &str) -> bool {
    let bytes = std::fs::read(path).unwrap();
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

#[tokio::test]
async fn encrypted_at_rest_with_backups_and_nothing_opens_without_the_key() {
    let dir = tempfile::TempDir::new().unwrap();
    let key = DbKey::generate().unwrap();
    let opts = DbOptions::in_dir(dir.path()).with_key(key.clone());
    let db = LocalDb::open(&opts).await.unwrap();
    write_name(&db).await;
    let made = db.backup(BackupKind::Manual).await.unwrap();
    assert!(
        backup::verify(&made.path, Some(&key), &std::env::temp_dir())
            .await
            .unwrap()
            .restorable()
    );
    db.clone().close().await;

    for f in [&opts.path, &made.path] {
        assert_eq!(crypto::file_kind(f), FileKind::Encrypted, "{}", f.display());
        assert!(!shows(f, SECRET), "{} shows the data", f.display());
    }
    // No key, or the wrong one: locked, and said so.
    for wrong in [None, Some(DbKey::generate().unwrap())] {
        let mut o = DbOptions::in_dir(dir.path());
        o.key = wrong.clone();
        assert!(matches!(LocalDb::open(&o).await, Err(StoreError::Locked)));
        assert!(matches!(
            backup::verify(&made.path, wrong.as_ref(), &std::env::temp_dir()).await,
            Err(StoreError::Locked)
        ));
    }
    // The recovery key, as written down, opens it.
    let written = key.recovery_key().to_lowercase().replace('-', " ");
    let back =
        LocalDb::open(&DbOptions::in_dir(dir.path()).with_key(DbKey::from_recovery_key(&written).unwrap()))
            .await
            .unwrap();
    assert_eq!(read_name(&back).await, SECRET);
    back.close().await;
}

#[tokio::test]
async fn a_database_from_before_encryption_and_its_backups_are_converted() {
    let dir = tempfile::TempDir::new().unwrap();
    let plain = DbOptions::in_dir(dir.path());
    let db = LocalDb::open(&plain).await.unwrap();
    write_name(&db).await;
    let old = db.backup(BackupKind::Daily).await.unwrap();
    db.clone().close().await;
    assert_eq!(crypto::file_kind(&plain.path), FileKind::Plain);
    assert!(shows(&old.path, SECRET));

    let key = DbKey::generate().unwrap();
    let db = LocalDb::open(&plain.clone().with_key(key.clone())).await.unwrap();
    assert_eq!(read_name(&db).await, SECRET, "nothing lost");
    let tables: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(db.readers())
        .await
        .unwrap();
    assert!(tables > 10, "the migration history came across");
    db.clone().close().await;
    for f in [&plain.path, &old.path] {
        assert_eq!(crypto::file_kind(f), FileKind::Encrypted, "{}", f.display());
        assert!(!shows(f, SECRET), "{} still shows the data", f.display());
    }
    assert!(
        backup::verify(&old.path, Some(&key), &std::env::temp_dir())
            .await
            .unwrap()
            .restorable()
    );
    // The old backup's description still reads.
    assert_eq!(backup::list(&plain.backups_dir)[0].id, old.id);
}

#[tokio::test]
async fn restore_takes_this_computers_backups_and_refuses_another_key() {
    let dir = tempfile::TempDir::new().unwrap();
    let key = DbKey::generate().unwrap();
    let opts = DbOptions::in_dir(dir.path()).with_key(key.clone());
    let db = LocalDb::open(&opts).await.unwrap();
    write_name(&db).await;
    let mine = db.backup(BackupKind::Manual).await.unwrap();
    db.clone().close().await;

    // A backup from another computer (another key) on the stick: refused, nothing replaced.
    let other_dir = tempfile::TempDir::new().unwrap();
    let other = LocalDb::open(&DbOptions::in_dir(other_dir.path()).with_key(DbKey::generate().unwrap()))
        .await
        .unwrap();
    let theirs = other.backup(BackupKind::Manual).await.unwrap();
    other.close().await;
    assert!(matches!(
        backup::restore(&opts, &theirs.path).await,
        Err(StoreError::Locked)
    ));
    assert!(!dir.path().join("pos.db.restoring").exists());

    // This computer's own: restored, still encrypted, opens with the key.
    let report = backup::restore(&opts, &mine.path).await.unwrap();
    assert_eq!(report.kept.unwrap().meta.kind, BackupKind::PreRestore);
    assert_eq!(crypto::file_kind(&opts.path), FileKind::Encrypted);
    let back = LocalDb::open(&opts).await.unwrap();
    assert_eq!(read_name(&back).await, SECRET);
    back.close().await;
}

/// Found by the crash runs on Windows: the till was killed while it made its very first file.
#[tokio::test]
async fn a_file_with_room_and_nothing_in_it_is_made_anew() {
    for key in [None, Some(DbKey::generate().unwrap())] {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = DbOptions::in_dir(dir.path());
        opts.key = key.clone();
        std::fs::write(&opts.path, [0_u8; 4096]).unwrap();
        assert_eq!(crypto::file_kind(&opts.path), FileKind::Missing);
        let db = LocalDb::open(&opts).await.unwrap();
        db.close().await;
        let kind = if key.is_some() {
            FileKind::Encrypted
        } else {
            FileKind::Plain
        };
        assert_eq!(crypto::file_kind(&opts.path), kind);

        // Something is in it: whatever is wrong, nobody throws it away.
        let mut damaged = std::fs::read(&opts.path).unwrap();
        damaged[..100].fill(0);
        std::fs::write(&opts.path, &damaged).unwrap();
        assert!(LocalDb::open(&opts).await.is_err());
        assert_eq!(std::fs::read(&opts.path).unwrap(), damaged);
    }
}

/// The power goes while a file is being written: SQLite takes that write back when it next opens the
/// file. Its own key opens it all the same, and another one does not.
#[tokio::test]
async fn a_file_cut_off_in_the_middle_of_a_write_opens_with_its_key() {
    let dir = tempfile::tempdir().unwrap();
    let (key, other) = (DbKey::generate().unwrap(), DbKey::generate().unwrap());
    let path = dir.path().join("shared.sqlite");
    let new = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let mut c = crypto::keyed(new, &path, Some(&key)).connect().await.unwrap();
    for sql in [
        "CREATE TABLE t (x BLOB)",
        "INSERT INTO t VALUES (randomblob(20000))",
        // So that pages go to the file before the change is done.
        "PRAGMA cache_size = 1",
        "BEGIN",
        "UPDATE t SET x = randomblob(200000)",
        "INSERT INTO t VALUES (randomblob(200000))",
    ] {
        sqlx::query(sql).execute(&mut c).await.unwrap();
    }
    let cut = dir.path().join("cut.sqlite");
    std::fs::copy(&path, &cut).unwrap();
    std::fs::copy(
        dir.path().join("shared.sqlite-journal"),
        dir.path().join("cut.sqlite-journal"),
    )
    .unwrap();
    assert!(!crypto::key_opens(&cut, &other).await);
    assert!(crypto::key_opens(&cut, &key).await);

    // What was there before is there, whole.
    let there = sqlx::sqlite::SqliteConnectOptions::new().filename(&cut);
    let mut c = crypto::keyed(there, &cut, Some(&key)).connect().await.unwrap();
    let rows: Vec<i64> = sqlx::query_scalar("SELECT length(x) FROM t")
        .fetch_all(&mut c)
        .await
        .unwrap();
    assert_eq!(rows, [20_000]);
    let whole: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut c)
        .await
        .unwrap();
    assert_eq!(whole, "ok");
}
