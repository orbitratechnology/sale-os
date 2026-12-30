//! E19-T04: a full export read back by its documented format holds what the till's database does.

use pos_devtools::export::Export;
use pos_devtools::{Profile, seed};
use pos_local_db::{DbOptions, LocalDb, full_export};
use sqlx::{ConnectOptions, Connection, Row, SqliteConnection};

/// Every row as SQL literals, so that NULL, a number and text cannot be taken for each other.
async fn literals(db: &mut SqliteConnection, table: &str, columns: &[String]) -> Vec<String> {
    let all: Vec<_> = columns.iter().map(|c| format!("quote(\"{c}\")")).collect();
    let mut rows: Vec<String> = sqlx::query(&format!("SELECT {} FROM \"{table}\"", all.join(" || ',' || ")))
        .fetch_all(db)
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    rows.sort();
    rows
}

#[tokio::test]
async fn an_export_reads_back_as_the_database_was() {
    let dir = tempfile::tempdir().unwrap();
    let till = dir.path().join("till");
    seed(&till, Profile::Demo20, 7).await.unwrap();
    let db = LocalDb::open(&DbOptions::in_dir(&till)).await.unwrap();
    let (zip, loaded) = (dir.path().join("export.zip"), dir.path().join("loaded.db"));
    full_export::write(&db, &zip, "0.1.0-test", 1_800_000_000_000)
        .await
        .unwrap();

    let export = Export::open(&zip).unwrap();
    export.to_sqlite(&loaded).await.unwrap();
    assert!(
        export.to_sqlite(&loaded).await.is_err(),
        "never over a file that is there"
    );

    let mut back = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&loaded)
        .connect()
        .await
        .unwrap();
    let mut was = db.readers().acquire().await.unwrap();
    let (mut rows, mut hidden) = (0, 0);
    for (t, _) in export.tables() {
        let columns: Vec<_> = t.columns.iter().map(|c| c.name.clone()).collect();
        let (is, was) = (
            literals(&mut back, &t.name, &columns).await,
            literals(&mut was, &t.name, &columns).await,
        );
        assert_eq!(is.len(), was.len(), "{}", t.name);
        rows += is.len();
        // PIN hashes inside JSON are replaced; those rows are different on purpose.
        let changed = |r: &&String| r.contains("[redacted]");
        hidden += is.iter().filter(changed).count();
        for row in is.iter().filter(|r| !changed(r)) {
            assert!(was.contains(row), "{}: {row}", t.name);
        }
    }
    assert_eq!(rows, export.row_count());
    assert!(
        hidden > 0 && hidden * 4 < rows,
        "{hidden} of {rows} rows hide a PIN"
    );
    let products = export.json_lines("products").unwrap();
    assert_eq!(products.len(), 20);
    assert!(products[0].starts_with("{\"product_id\": "), "{}", products[0]);
    back.close().await.unwrap();

    // One damaged byte is noticed, wherever it is: or it is in what an archive only repeats, and
    // everything reads back as it was.
    let bytes = std::fs::read(&zip).unwrap();
    let mut noticed = 0;
    for part in 0..64 {
        let mut bad = bytes.clone();
        let at = bytes.len() * part / 64;
        bad[at] ^= 0xff;
        std::fs::write(&zip, bad).unwrap();
        match Export::open(&zip) {
            Err(e) => {
                let said = format!("{e:#}");
                assert!(
                    said.contains("damaged") || said.contains("not a whole ZIP file"),
                    "byte {at}: {said}"
                );
                noticed += 1;
            }
            Ok(read) => {
                assert_eq!(read.tables().count(), export.tables().count(), "byte {at}");
                for (t, _) in export.tables() {
                    let rows = |e: &Export| e.json_lines(&t.name).unwrap();
                    assert!(rows(&read) == rows(&export), "byte {at}: {}", t.name);
                }
            }
        }
    }
    assert!(noticed > 32, "only {noticed} of 64 were noticed");
}
