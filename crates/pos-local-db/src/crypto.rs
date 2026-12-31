//! Database encryption at rest (ADR-023): SQLCipher 4 (AES-256, per-page HMAC), built into
//! `libsqlite3-sys` in place of plain SQLite. The app holds a random 256-bit key in the
//! operating system's keychain and passes it as a raw key (no passphrase stretching), so
//! opening costs nothing extra.
//!
//! Backups are made with `VACUUM INTO` on a keyed connection, so they are encrypted with the
//! same key, on this computer and in the second folder. The owner keeps a written *recovery
//! key* (this key, in groups): without it, a backup cannot be read on another computer.
//!
//! A database written before encryption (plain SQLite) is converted on the first open with a
//! key, and so are the backups beside it. The owner can have a new key made ([`change_key`]):
//! the app keeps both in the keychain until the file has the new one.

use crate::StoreError;
use sqlx::{ConnectOptions, Connection};
use std::path::{Path, PathBuf};

/// A 256-bit SQLCipher key. Never logged or shown, except as the recovery key to the owner.
#[derive(Clone, PartialEq, Eq)]
pub struct DbKey([u8; 32]);

impl std::fmt::Debug for DbKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DbKey([REDACTED])")
    }
}

/// Why a recovery key was not accepted.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadRecoveryKey {
    #[error("group {0} of the recovery key was typed wrong")]
    Group(u8),
    #[error("a recovery key is 8 groups of letters and digits (0–9, A–F)")]
    Incomplete,
}

/// How far a recovery key was typed, group by group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyTyped {
    /// Groups that are right.
    pub right: u8,
    /// The first that is not: a letter in it is wrong, missing or one too many.
    pub wrong: Option<u8>,
    /// All of it is there. Whether it opens anything is another matter.
    pub whole: bool,
    /// It looks like a key from before the groups had a ninth character: nothing in it tells a slip.
    pub old: bool,
}

/// What a scanner types before the key, from the code on the printed sheet.
const SCANNED: &str = "SALEOS:KEY:";
/// The key's own characters in a group; one more tells a slip.
const GROUP: usize = 8;
const GROUPS: usize = 8;

/// The ninth character of group `n` (1 to 8): Luhn's sum in base 16 over the group's number and its
/// characters, so one wrong character, two that changed places, or two whole groups that did are
/// noticed.
fn check_character(n: usize, group: &[u8]) -> char {
    let digit = |b: &u8| char::from(*b).to_digit(16).unwrap_or(0);
    let number = u32::try_from(n).unwrap_or(0);
    let mut twice = true;
    let mut sum = 0;
    for d in group.iter().rev().map(digit).chain([number]) {
        let d = if twice { d * 2 } else { d };
        sum += d / 16 + d % 16;
        twice = !twice;
    }
    char::from_digit((16 - sum % 16) % 16, 16)
        .unwrap_or('0')
        .to_ascii_uppercase()
}

fn between(c: char) -> bool {
    c.is_whitespace() || c == '-'
}

/// What was typed, without what does not matter: capitals or not, spaces, dashes, line ends.
fn typed_characters(text: &str) -> String {
    let text = text.trim().to_uppercase();
    text.strip_prefix(SCANNED)
        .unwrap_or(&text)
        .chars()
        .filter(|c| !between(*c))
        .collect()
}

/// Whether the groups are typed as they were written before they had a ninth character: eight, and
/// then a gap and the next group.
fn in_eights(text: &str) -> bool {
    let mut parts = text.split(between).filter(|p| !p.is_empty());
    let (first, second, third) = (parts.next(), parts.next(), parts.next());
    let good = |group: &str, last: &str| {
        let of = check_character(1, group.to_uppercase().as_bytes()).to_string();
        last.eq_ignore_ascii_case(&of)
    };
    match (first, second) {
        (Some(first), Some(second)) if first.len() == GROUP => {
            second.len() > 1 || third.is_none() && !good(first, second)
        }
        _ => false,
    }
}

impl KeyTyped {
    pub fn of(text: &str) -> Self {
        let all = typed_characters(text);
        let mut groups = all.as_bytes().chunks(GROUP + 1).zip(1..);
        let good = |g: &[u8], n: usize| {
            g.len() == GROUP + 1
                && g.iter().all(u8::is_ascii_hexdigit)
                && char::from(g[GROUP]) == check_character(n, &g[..GROUP])
        };
        let right = groups.clone().take_while(|(g, n)| good(g, *n)).count();
        let next = groups.nth(right);
        // One from before is that long; so is a new one whose last characters are still to come, and
        // then the seven groups before them are right.
        let old =
            right < GROUPS - 1 && all.len() == GROUPS * GROUP && all.bytes().all(|b| b.is_ascii_hexdigit());
        let wrong = match next {
            // Not all of it is there yet.
            Some((g, _)) if g.len() < GROUP + 1 && right < GROUPS => {
                (!g.iter().all(u8::is_ascii_hexdigit)).then_some(right + 1)
            }
            Some(_) => Some(right + 1),
            None => None,
        };
        let small = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
        if old || in_eights(text) {
            let slip = all.bytes().position(|b| !b.is_ascii_hexdigit());
            return Self {
                right: 0,
                wrong: slip.map(|at| small((at / GROUP + 1).min(GROUPS))),
                whole: old,
                old: true,
            };
        }
        Self {
            right: small(right.min(GROUPS)),
            wrong: wrong.map(|n| small(n.min(GROUPS))),
            whole: right == GROUPS && wrong.is_none(),
            old: false,
        }
    }
}

impl DbKey {
    /// A new random key from the operating system.
    pub fn generate() -> Result<Self, StoreError> {
        let mut k = [0u8; 32];
        getrandom::fill(&mut k).map_err(|e| StoreError::io("generate database key", e))?;
        Ok(Self(k))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02X}")).collect()
    }

    /// How the owner writes it down: 8 groups of 8 characters, "3F2A 90BC 7", each with a ninth
    /// that tells a slip of the pen.
    pub fn recovery_groups(&self) -> Vec<String> {
        self.hex()
            .as_bytes()
            .chunks(GROUP)
            .zip(1..)
            .map(|(g, n)| {
                let text = String::from_utf8_lossy(g);
                format!("{} {} {}", &text[..4], &text[4..], check_character(n, g))
            })
            .collect()
    }

    /// The groups as one text.
    pub fn recovery_key(&self) -> String {
        self.recovery_groups().join(" - ")
    }

    /// The key as the code on the printed sheet holds it, and a scanner types it.
    pub fn recovery_code(&self) -> String {
        format!("{SCANNED}{}", typed_characters(&self.recovery_key()))
    }

    /// As it is kept in the keychain, where nobody types it: as it always was, so that an earlier
    /// version of the app can still read it.
    pub fn stored(&self) -> String {
        self.hex()
            .as_bytes()
            .chunks(GROUP)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect::<Vec<_>>()
            .join("-")
    }

    /// Four characters that name the key without telling it: they stand on the sheet and beside
    /// each backup, for who has more than one sheet.
    pub fn number(&self) -> String {
        use sha2::{Digest, Sha256};
        let sum = Sha256::digest(self.0);
        format!("{:02X}{:02X}", sum[0], sum[1])
    }

    /// Reads a recovery key as written down: spaces, dashes and case do not matter. One from
    /// before the groups had a ninth character is read too.
    pub fn from_recovery_key(text: &str) -> Result<Self, BadRecoveryKey> {
        let typed = KeyTyped::of(text);
        if let Some(n) = typed.wrong {
            return Err(BadRecoveryKey::Group(n));
        }
        if !typed.whole {
            return Err(BadRecoveryKey::Incomplete);
        }
        let all = typed_characters(text);
        let own = if all.len() == GROUPS * GROUP {
            GROUP
        } else {
            GROUP + 1
        };
        let hex: Vec<u8> = all
            .as_bytes()
            .chunks(own)
            .flat_map(|g| g.iter().take(GROUP).copied())
            .collect();
        let mut k = [0u8; 32];
        for (b, pair) in k.iter_mut().zip(hex.chunks(2)) {
            let pair = std::str::from_utf8(pair).map_err(|_| BadRecoveryKey::Incomplete)?;
            *b = u8::from_str_radix(pair, 16).map_err(|_| BadRecoveryKey::Incomplete)?;
        }
        Ok(Self(k))
    }

    /// The key as SQLCipher takes it, for the shop's main till: its files have the till's key.
    pub fn for_sqlcipher(&self) -> String {
        self.pragma()
    }

    /// The `PRAGMA key` value: a raw key, `"x'…'"`.
    pub(crate) fn pragma(&self) -> String {
        format!("\"x'{}'\"", self.hex())
    }
}

/// What a database file is, from its first bytes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FileKind {
    Missing,
    /// Plain SQLite (written before encryption, or in tests).
    Plain,
    /// Anything else: SQLCipher (or not a database at all).
    Encrypted,
}

pub fn file_kind(path: &Path) -> FileKind {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return FileKind::Missing;
    };
    let mut head = [0u8; 16];
    match f.read_exact(&mut head) {
        // An empty file is a database SQLite has not written yet: key it like a new one.
        Err(_) => FileKind::Missing,
        Ok(()) if &head == b"SQLite format 3\0" => FileKind::Plain,
        // Room was made for the file and nothing written yet. An encrypted one begins with a salt.
        Ok(()) if head == [0; 16] => FileKind::Missing,
        Ok(()) => FileKind::Encrypted,
    }
}

/// Connect options for a file, keyed if it is encrypted (or new) and a key is given.
pub fn keyed(
    options: sqlx::sqlite::SqliteConnectOptions,
    path: &Path,
    key: Option<&DbKey>,
) -> sqlx::sqlite::SqliteConnectOptions {
    match key {
        Some(k) if file_kind(path) != FileKind::Plain => options
            .pragma("key", k.pragma())
            // Wiping every freed allocation costs several times the query time and protects
            // only against reading this process's memory, which the key in memory does not
            // resist anyway (ADR-023).
            .pragma("cipher_memory_security", "OFF")
            // Every page read from disk is decrypted and authenticated; a page already in a
            // connection's cache is not. 32 MiB per connection (SQLite's default is 2 MiB)
            // keeps the working set decrypted.
            .pragma("cache_size", "-32768"),
        _ => options,
    }
}

/// Whether `key` opens the encrypted database at `path`. The file is only read, unless the power went
/// in the middle of a write: SQLite has to take that write back before anyone can read it. It does so
/// with the pages as they are in the journal, so another key changes nothing about the result.
pub async fn key_opens(path: &Path, key: &DbKey) -> bool {
    let cut_off = std::fs::metadata(sibling(path, "-journal")).is_ok_and(|m| m.len() > 0);
    opens(path, key, true).await || (cut_off && opens(path, key, false).await)
}

async fn opens(path: &Path, key: &DbKey, only_read: bool) -> bool {
    let opened = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .read_only(only_read)
        .pragma("key", key.pragma())
        .connect()
        .await;
    match opened {
        Ok(mut c) => {
            let ok = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sqlite_master")
                .fetch_one(&mut c)
                .await
                .is_ok();
            let _ = c.close().await;
            ok
        }
        Err(_) => false,
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Converts a plain SQLite file to SQLCipher with `key`, in place. The plain original is
/// overwritten, not kept.
pub async fn encrypt_in_place(path: &Path, key: &DbKey) -> Result<(), StoreError> {
    if file_kind(path) != FileKind::Plain {
        return Ok(());
    }
    rewrite(path, None, key).await
}

/// Encrypts a file that `old` opens with `new` instead, in place. **It must be closed.** A crash
/// leaves it whole, with one key or the other.
pub async fn change_key(path: &Path, old: &DbKey, new: &DbKey) -> Result<(), StoreError> {
    if key_opens(path, new).await {
        return Ok(());
    }
    rewrite(path, Some(old), new).await
}

/// Removes what a change of the key left half done.
pub fn clear_half_done(path: &Path) {
    let _ = std::fs::remove_file(sibling(path, REWRITING));
}

const REWRITING: &str = ".encrypting";

/// Writes a database anew with another key: exported to a temporary file, synced, then renamed over
/// the original (a crash leaves one whole file or the other).
async fn rewrite(path: &Path, from: Option<&DbKey>, key: &DbKey) -> Result<(), StoreError> {
    let target = sibling(path, REWRITING);
    let _ = std::fs::remove_file(&target);
    // `create_if_missing`: ATTACH takes this connection's open flags, and must create the target.
    let mut c = keyed(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true),
        path,
        from,
    )
    .connect()
    .await
    .map_err(StoreError::from_sqlx)?;
    // Fold any WAL into the file first, so the export sees every commit.
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut c)
        .await
        .map_err(StoreError::from_sqlx)?;
    let target_str = target
        .to_str()
        .ok_or_else(|| StoreError::io("encrypt database", std::io::Error::other("path is not UTF-8")))?;
    sqlx::query(&format!("ATTACH DATABASE ? AS encrypted KEY {}", key.pragma()))
        .bind(target_str)
        .execute(&mut c)
        .await
        .map_err(StoreError::from_sqlx)?;
    let exported = sqlx::query("SELECT sqlcipher_export('encrypted')")
        .execute(&mut c)
        .await;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut c)
        .await
        .unwrap_or(0);
    if exported.is_ok() {
        sqlx::query(&format!("PRAGMA encrypted.user_version = {version}"))
            .execute(&mut c)
            .await
            .map_err(StoreError::from_sqlx)?;
    }
    sqlx::query("DETACH DATABASE encrypted")
        .execute(&mut c)
        .await
        .map_err(StoreError::from_sqlx)?;
    c.close().await.map_err(StoreError::from_sqlx)?;
    if let Err(e) = exported {
        let _ = std::fs::remove_file(&target);
        return Err(StoreError::from_sqlx(e));
    }
    crate::sync_file(&target).map_err(|e| StoreError::io("sync encrypted database", e))?;
    if !key_opens(&target, key).await {
        let _ = std::fs::remove_file(&target);
        return Err(StoreError::Corrupt(
            "the encrypted copy did not open with its key".into(),
        ));
    }
    // The old file's journal must not outlive it next to the new one (it was checkpointed empty
    // above, but a stale journal beside a new file is never kept): if it cannot be deleted, stop
    // here with the old file untouched.
    for suffix in ["-wal", "-shm"] {
        if let Err(e) = crate::remove_file_patient(&sibling(path, suffix)) {
            let _ = std::fs::remove_file(&target);
            return Err(StoreError::io("remove the old database's journal", e));
        }
    }
    crate::replace_file_patient(&target, path)
        .map_err(|e| StoreError::io("put encrypted database in place", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_keys_round_trip() {
        let k = DbKey::from_bytes([0xAB; 32]);
        let groups = k.recovery_groups();
        assert_eq!((groups.len(), groups[0].len()), (8, 11));
        for text in [
            k.recovery_key(),
            k.recovery_key().to_lowercase().replace('-', "\n"),
            k.recovery_code(),
            // As it was written down before, and as the keychain holds it.
            k.stored(),
            k.stored().to_lowercase().replace('-', " "),
        ] {
            assert_eq!(DbKey::from_recovery_key(&text).unwrap(), k, "{text}");
            assert!(KeyTyped::of(&text).whole);
        }
        assert_eq!(k.stored().len(), 64 + 7);
        assert_eq!(format!("{k:?}"), "DbKey([REDACTED])");
        let (a, b) = (DbKey::generate().unwrap(), DbKey::generate().unwrap());
        assert_ne!(a, b);
        assert_eq!(a.number(), a.number());
        assert_eq!(a.number().len(), 4);
    }

    #[test]
    fn a_slip_is_found_in_its_group() {
        let k = DbKey::from_bytes(std::array::from_fn(|n| (n * 37 + 11) as u8));
        let whole = typed_characters(&k.recovery_key());
        let hex = b"0123456789ABCDEF";
        for at in 0..whole.len() {
            let group = u8::try_from(at / 9 + 1).unwrap();
            // Any one character wrong.
            for other in hex.iter().filter(|h| **h != whole.as_bytes()[at]) {
                let mut slip = whole.clone().into_bytes();
                slip[at] = *other;
                let slip = String::from_utf8(slip).unwrap();
                assert_eq!(DbKey::from_recovery_key(&slip), Err(BadRecoveryKey::Group(group)));
            }
            // One left out, or typed twice: the slip is there or right after.
            for slip in [
                format!("{}{}", &whole[..at], &whole[at + 1..]),
                format!("{}{}", &whole[..=at], &whole[at..]),
            ] {
                let found = KeyTyped::of(&slip);
                assert!(!found.whole, "{slip}");
                if let Some(wrong) = found.wrong {
                    assert!(wrong >= group, "{slip}: {found:?}");
                }
            }
        }
        // Groups typed in the wrong order.
        let mut groups = k.recovery_groups();
        groups.swap(2, 5);
        assert_eq!(
            DbKey::from_recovery_key(&groups.join(" ")),
            Err(BadRecoveryKey::Group(3))
        );
    }

    #[test]
    fn typing_is_followed_as_it_goes() {
        let k = DbKey::from_bytes([7; 32]);
        let groups = k.recovery_groups();
        assert_eq!(KeyTyped::of(""), KeyTyped::default());
        for n in 0..8 {
            let so_far = groups[..n].join(" ");
            let typed = KeyTyped::of(&format!("{so_far} {}", &groups[n][..6]));
            assert_eq!(
                (usize::from(typed.right), typed.wrong, typed.whole),
                (n, None, false)
            );
        }
        assert_eq!(KeyTyped::of("0707 07x").wrong, Some(1), "no such character");
        // One written down before is not called wrong for having no ninth character.
        let before = k.stored();
        for n in 0..before.len() {
            let typed = KeyTyped::of(&before[..n]);
            assert_eq!((typed.wrong, typed.whole), (None, false), "{}", &before[..n]);
        }
        assert!(KeyTyped::of(&before).old);
        assert_eq!(KeyTyped::of("07070707-0707x").wrong, Some(2));
        assert_eq!(
            DbKey::from_recovery_key(&groups[..7].join(" ")),
            Err(BadRecoveryKey::Incomplete)
        );
        assert!(DbKey::from_recovery_key(&k.stored()[..70]).is_err());
        assert!(DbKey::from_recovery_key(&format!("{} 1", k.recovery_key())).is_err());
    }
}
