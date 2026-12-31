//! Reads a full data export (E19-T04, `docs/export-format.md`). Nothing here comes from the code
//! that writes one: that way it shows that the format's description is enough to read it.

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{ConnectOptions, Connection};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

/// `None` is NULL.
pub type Row = Vec<Option<String>>;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    format: String,
    format_version: u32,
    pub app_version: String,
    pub schema_version: i64,
    pub tables: Vec<Table>,
    excluded_columns: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Table {
    pub name: String,
    file: String,
    rows: usize,
    pub columns: Vec<Column>,
}

#[derive(Debug, Deserialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    kind: String,
}

/// An export that is whole: every file is undamaged and holds what the manifest says.
#[derive(Debug)]
pub struct Export {
    pub manifest: Manifest,
    /// In the order of the manifest's tables.
    rows: Vec<Vec<Row>>,
}

impl Export {
    /// `password`: for an export that was locked.
    pub fn open(path: &Path, password: Option<&str>) -> Result<Self> {
        let zip = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::read(&zip, password).with_context(|| path.display().to_string())
    }

    fn read(zip: &[u8], password: Option<&str>) -> Result<Self> {
        let files = unzip(zip, password).context("not a whole ZIP file")?;
        let file = |name: &str| files.get(name).with_context(|| format!("{name} is missing"));
        let manifest: Manifest = serde_json::from_slice(file("manifest.json")?).context("manifest.json")?;
        ensure!(manifest.format == "sale-os-export", "not a Sale OS export");
        ensure!(
            manifest.format_version == 1,
            "format version {} is not supported",
            manifest.format_version
        );
        let rows = manifest
            .tables
            .iter()
            .map(|t| check(t, &manifest.excluded_columns, file(&t.file)?).with_context(|| t.file.clone()))
            .collect::<Result<_>>()?;
        Ok(Self { manifest, rows })
    }

    pub fn tables(&self) -> impl Iterator<Item = (&Table, &[Row])> {
        self.manifest
            .tables
            .iter()
            .zip(self.rows.iter().map(Vec::as_slice))
    }

    pub fn row_count(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }

    /// Loads every table into a new database.
    pub async fn to_sqlite(&self, path: &Path) -> Result<()> {
        ensure!(!path.exists(), "{} is there already", path.display());
        let mut db = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .connect()
            .await?;
        let mut tx = db.begin().await?;
        for (t, rows) in self.tables() {
            load(&mut tx, t, rows).await.with_context(|| t.name.clone())?;
        }
        tx.commit().await?;
        db.close().await?;
        Ok(())
    }

    /// One JSON object per row, its columns in the table's order.
    pub fn json_lines(&self, table: &str) -> Result<Vec<String>> {
        let Some((t, rows)) = self.tables().find(|(t, _)| t.name == table) else {
            bail!("there is no table {table}");
        };
        rows.iter()
            .map(|row| {
                let fields: Vec<_> = t
                    .columns
                    .iter()
                    .zip(row)
                    .map(|(c, v)| {
                        Ok(format!(
                            "{}: {}",
                            serde_json::to_string(&c.name)?,
                            serde_json::to_string(v)?
                        ))
                    })
                    .collect::<Result<_>>()?;
                Ok(format!("{{{}}}", fields.join(", ")))
            })
            .collect()
    }
}

fn check(t: &Table, excluded: &[String], csv: &[u8]) -> Result<Vec<Row>> {
    let mut records = records(std::str::from_utf8(csv)?)?.into_iter();
    let header: Row = records.next().context("empty")?;
    let names = t.columns.iter().map(|c| Some(c.name.clone()));
    ensure!(
        header.into_iter().eq(names),
        "the header is not the manifest's columns"
    );
    for c in &t.columns {
        let column = format!("{}.{}", t.name, c.name);
        ensure!(!excluded.contains(&column), "{column} must not be exported");
    }
    let rows: Vec<Row> = records.collect();
    ensure!(
        rows.len() == t.rows,
        "{} rows, the manifest says {}",
        rows.len(),
        t.rows
    );
    let width = t.columns.len();
    ensure!(
        rows.iter().all(|r| r.len() == width),
        "a row has not {width} fields"
    );
    Ok(rows)
}

async fn load(db: &mut SqliteConnection, t: &Table, rows: &[Row]) -> Result<()> {
    let quoted = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
    // A type is a word such as TEXT; anything else has no place in a statement.
    let columns: Vec<_> = t
        .columns
        .iter()
        .map(|c| {
            ensure!(
                c.kind.chars().all(|x| x.is_ascii_alphanumeric()),
                "type {:?}",
                c.kind
            );
            Ok(format!("{} {}", quoted(&c.name), c.kind))
        })
        .collect::<Result<_>>()?;
    let name = quoted(&t.name);
    sqlx::query(&format!("CREATE TABLE {name} ({})", columns.join(", ")))
        .execute(&mut *db)
        .await?;
    let insert = format!(
        "INSERT INTO {name} VALUES ({})",
        vec!["?"; columns.len()].join(", ")
    );
    for row in rows {
        // SQLite turns text into a number where the column's type asks for one.
        let mut query = sqlx::query(&insert);
        for value in row {
            query = query.bind(value);
        }
        query.execute(&mut *db).await?;
    }
    Ok(())
}

/// Opens an entry locked with a password: AES-256 in counter mode under HMAC-SHA1 (WinZip's "AE-2").
fn unlock(entry: &[u8], extra: &[u8], password: &str) -> Result<Vec<u8>> {
    use aes::cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray};
    use hmac::{Hmac, Mac};
    type Seal = Hmac<sha1::Sha1>;
    ensure!(
        extra == [0x01, 0x99, 7, 0, 2, 0, b'A', b'E', 3, 8, 0],
        "locked in a way that is not supported"
    );
    ensure!(entry.len() >= 28, "cut short");
    let (head, rest) = entry.split_at(18);
    let (sealed, seal) = rest.split_at(rest.len() - 10);
    let mac = |key: &[u8]| <Seal as Mac>::new_from_slice(key).context("a key of the wrong length");
    // PBKDF2 with 1,000 rounds: 32 bytes for the cipher, 32 for the seal, 2 to tell a wrong password.
    let mut keys = Vec::new();
    for block in 1_u32..=4 {
        let mut u = mac(password.as_bytes())?
            .chain_update(&head[..16])
            .chain_update(block.to_be_bytes())
            .finalize()
            .into_bytes();
        let mut t = u;
        for _ in 1..1000 {
            u = mac(password.as_bytes())?.chain_update(u).finalize().into_bytes();
            t.iter_mut().zip(u).for_each(|(t, u)| *t ^= u);
        }
        keys.extend_from_slice(&t);
    }
    ensure!(keys[64..66] == head[16..], "not the right password");
    let whole = mac(&keys[32..64])?.chain_update(sealed).finalize().into_bytes();
    ensure!(whole[..10] == *seal, "damaged");
    let cipher = aes::Aes256::new(GenericArray::from_slice(&keys[..32]));
    let mut out = sealed.to_vec();
    for (block, counter) in out.chunks_mut(16).zip(1_u128..) {
        let mut pad = GenericArray::from(counter.to_le_bytes());
        cipher.encrypt_block(&mut pad);
        block.iter_mut().zip(pad).for_each(|(b, p)| *b ^= p);
    }
    Ok(out)
}

/// The files of a ZIP, found through its central directory, each checked against its CRC or, when
/// it is locked, its seal.
fn unzip(zip: &[u8], password: Option<&str>) -> Result<BTreeMap<String, Vec<u8>>> {
    let bytes = |at: usize, n: usize| zip.get(at..at + n).context("cut short");
    let u16_at = |at| Ok::<_, anyhow::Error>(usize::from(u16::from_le_bytes(bytes(at, 2)?.try_into()?)));
    let u32_at = |at| Ok::<_, anyhow::Error>(u32::from_le_bytes(bytes(at, 4)?.try_into()?));
    let size_at = |at| Ok::<_, anyhow::Error>(usize::try_from(u32_at(at)?)?);

    let end = zip
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .context("no end record")?;
    let (count, mut at) = (u16_at(end + 10)?, size_at(end + 16)?);
    let mut files = BTreeMap::new();
    for _ in 0..count {
        ensure!(bytes(at, 4)? == b"PK\x01\x02", "a damaged directory");
        let (method, crc) = (u16_at(at + 10)?, u32_at(at + 16)?);
        let (packed, size) = (size_at(at + 20)?, size_at(at + 24)?);
        let (name, extra, comment) = (u16_at(at + 28)?, u16_at(at + 30)?, u16_at(at + 32)?);
        let local = size_at(at + 42)?;
        let label = std::str::from_utf8(bytes(at + 46, name)?)?.to_owned();
        let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
        let data = bytes(start, packed)?;
        let locked = method == 99;
        let data = if locked {
            let password = password.context("it is locked with a password")?;
            let extra = bytes(at + 46 + name, extra)?;
            &unlock(data, extra, password).with_context(|| format!("{label}: could not be unlocked"))?
        } else {
            data
        };
        let data = match method {
            0 => data.to_vec(),
            8 | 99 => {
                let mut out = Vec::new();
                flate2::read::DeflateDecoder::new(data)
                    .take(size as u64 + 1)
                    .read_to_end(&mut out)
                    .with_context(|| format!("{label} is damaged"))?;
                out
            }
            _ => bail!("{label}: compression {method} is not supported"),
        };
        ensure!(
            data.len() == size && (locked || crc32fast::hash(&data) == crc),
            "{label} is damaged"
        );
        files.insert(label, data);
        at += 46 + name + extra + comment;
    }
    Ok(files)
}

/// RFC 4180 records. An empty field is NULL, a quoted empty one is empty text; a leading `'` is
/// the guard that keeps a spreadsheet from running the text.
fn records(text: &str) -> Result<Vec<Row>> {
    let mut rest = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = Vec::new();
    while !rest.is_empty() {
        let mut row = Vec::new();
        loop {
            let (field, after) = field(rest)?;
            row.push(field.map(|f| f.strip_prefix('\'').map(str::to_owned).unwrap_or(f)));
            if let Some(next) = after.strip_prefix(',') {
                rest = next;
                continue;
            }
            rest = match after.strip_prefix("\r\n") {
                Some(next) => next,
                None if after.is_empty() => after,
                None => bail!("something follows a field in record {}", out.len() + 1),
            };
            break;
        }
        out.push(row);
    }
    Ok(out)
}

fn field(text: &str) -> Result<(Option<String>, &str)> {
    let Some(mut rest) = text.strip_prefix('"') else {
        let end = text.find([',', '\r', '\n']).unwrap_or(text.len());
        let (field, after) = text.split_at(end);
        return Ok(((end > 0).then(|| field.to_owned()), after));
    };
    let mut value = String::new();
    loop {
        let (part, after) = rest.split_once('"').context("a quote is not closed")?;
        value.push_str(part);
        match after.strip_prefix('"') {
            Some(next) => {
                value.push('"');
                rest = next;
            }
            None => return Ok((Some(value), after)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_read_as_the_format_says() {
        let some = |s: &str| Some(s.to_owned());
        let text = "\u{feff}a,b\r\n,\"\"\r\n\"x, \"\"y\"\"\r\nz\",'=1+1\r\n12,\"'-3\"\r\n";
        assert_eq!(
            records(text).unwrap(),
            [
                [some("a"), some("b")],
                [None, some("")],
                [some("x, \"y\"\r\nz"), some("=1+1")],
                [some("12"), some("-3")],
            ]
        );
        assert!(records("\"open").is_err());
        assert!(records("\"a\"b,c\r\n").is_err());
    }

    #[test]
    fn what_is_no_export_is_refused() {
        for bytes in [&b""[..], b"PK\x05\x06", b"not a zip at all"] {
            assert!(Export::read(bytes, None).is_err());
        }
    }
}
