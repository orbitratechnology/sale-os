//! E19-T04: a full export read back by its documented format holds what the till's database does.

use pos_devtools::export::Export;
use pos_devtools::{Profile, seed};
use pos_local_db::{DbOptions, LocalDb, full_export};
use sqlx::{ConnectOptions, Connection, Row, SqliteConnection};

/// Every row as SQL literals, so that NULL, a number and text cannot be taken for each other. A text that
/// is packed in the till's database (ADR-045) is the text it says.
async fn literals(db: &mut SqliteConnection, table: &str, columns: &[String]) -> Vec<String> {
    let packs: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_table_info(?) WHERE name = 'packed'")
        .bind(table)
        .fetch_one(&mut *db)
        .await
        .unwrap();
    let mut all: Vec<_> = columns.iter().map(|c| format!("quote(\"{c}\")")).collect();
    all.push(if packs > 0 { "packed" } else { "NULL" }.into());
    let mut rows: Vec<String> = sqlx::query(&format!("SELECT {} FROM \"{table}\"", all.join(", ")))
        .fetch_all(db)
        .await
        .unwrap()
        .iter()
        .map(|r| {
            let text = |packed: Vec<u8>| pos_local_db::packed::unpack(&packed).unwrap();
            let text = r.get::<Option<Vec<u8>>, _>(columns.len()).map(text);
            let value = |(i, name): (usize, &String)| match (&text, name.as_str()) {
                (Some(text), "payload_json" | "document_json") => format!("'{}'", text.replace('\'', "''")),
                _ => r.get(i),
            };
            columns
                .iter()
                .enumerate()
                .map(value)
                .collect::<Vec<String>>()
                .join(",")
        })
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
    full_export::write(&db, &zip, "0.1.0-test", 1_800_000_000_000, None)
        .await
        .unwrap();

    let export = Export::open(&zip, None).unwrap();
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
        match Export::open(&zip, None) {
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

/// Locked with a password, the names of the tables are all that can be read without it.
#[tokio::test]
async fn a_locked_export_opens_with_its_password_only() {
    let dir = tempfile::tempdir().unwrap();
    let till = dir.path().join("till");
    seed(&till, Profile::Demo20, 7).await.unwrap();
    let db = LocalDb::open(&DbOptions::in_dir(&till)).await.unwrap();
    let (open, locked) = (dir.path().join("open.zip"), dir.path().join("locked.zip"));
    let password = pos_local_db::locked_zip::suggested_password().unwrap();
    for (zip, password) in [(&open, None), (&locked, Some(password.as_str()))] {
        full_export::write(&db, zip, "0.1.0-test", 1_800_000_000_000, password)
            .await
            .unwrap();
    }
    if let Some(keep) = std::env::var_os("KEEP_LOCKED_EXPORT") {
        // To try it with 7-Zip.
        std::fs::copy(&locked, &keep).unwrap();
        std::fs::write(std::path::Path::new(&keep).with_extension("txt"), &password).unwrap();
    }
    let all = |e: &Export| -> Vec<Vec<String>> {
        e.tables().map(|(t, _)| e.json_lines(&t.name).unwrap()).collect()
    };
    let was = Export::open(&open, None).unwrap();
    assert_eq!(all(&Export::open(&locked, Some(&password)).unwrap()), all(&was));

    let told = |password| format!("{:#}", Export::open(&locked, password).unwrap_err());
    assert!(told(None).contains("locked with a password"), "{}", told(None));
    assert!(told(Some("ABCD-EFGH-2345-6789")).contains("not the right password"));
    let bytes = std::fs::read(&locked).unwrap();
    let product = was.json_lines("products").unwrap().remove(0);
    let name = product
        .split("\"name\": \"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    assert!(!bytes.windows(name.len()).any(|w| w == name.as_bytes()), "{name}");

    // One damaged byte in what is sealed.
    let mut bad = bytes.clone();
    let mid = bad.len() / 2;
    bad[mid] ^= 1;
    std::fs::write(&locked, bad).unwrap();
    assert!(
        told(Some(&password)).contains("damaged"),
        "{}",
        told(Some(&password))
    );
}
