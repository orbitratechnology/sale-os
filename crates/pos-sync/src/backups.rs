//! A till's backups in the cloud: `/v1/backups` (ADR-028).
//!
//! A backup goes up encrypted, as it is on the till, in pieces of [`PIECE_BYTES`], one after the
//! other. It is known by its file's SHA-256, so sending it again changes nothing, and it is
//! listed only once every piece is there.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Every piece but the last is this long.
pub const PIECE_BYTES: u64 = 4 * 1024 * 1024;
/// The largest backup the cloud takes.
pub const MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// How many finished backups of each till are kept.
pub const KEPT: usize = 7;

/// The pieces a file of `size` bytes has.
pub const fn pieces(size: u64) -> u64 {
    size.div_ceil(PIECE_BYTES)
}

/// The length of piece `n` of a file of `size` bytes, if it has one.
pub fn piece_bytes(size: u64, n: u64) -> Option<u64> {
    let start = n.checked_mul(PIECE_BYTES).filter(|s| *s < size)?;
    Some(PIECE_BYTES.min(size - start))
}

/// What is in a backup, as the till wrote it beside the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupAbout {
    /// The file's name on the till.
    pub file_name: String,
    /// Why it was made: `daily`, `hourly`, `shutdown`, `manual`.
    pub kind: String,
    /// RFC 3339, on the till's clock.
    pub created_at: String,
    pub schema_version: i64,
    /// The till's last event in it.
    pub outbox_sequence: i64,
    pub sales: i64,
    pub app_version: String,
}

/// `POST /v1/backups`: a till is about to send this one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewBackup {
    /// The SHA-256 of the whole file, in hex.
    pub backup_id: String,
    pub size_bytes: u64,
    /// The SHA-256 of each piece, in hex.
    pub pieces: Vec<String>,
    pub about: BackupAbout,
}

/// How far an upload has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupProgress {
    /// The pieces the cloud has, from the first on; so also the next one to send.
    pub have: u64,
    /// Every piece is there: the backup is listed and can be restored.
    pub complete: bool,
}

/// One finished backup in `GET /v1/backups`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudBackup {
    pub backup_id: String,
    pub register_id: Uuid,
    pub register_code: String,
    pub register_name: String,
    pub size_bytes: u64,
    pub about: BackupAbout,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_cut_into_whole_pieces_and_a_rest() {
        assert_eq!((pieces(1), piece_bytes(1, 0)), (1, Some(1)));
        assert_eq!(pieces(PIECE_BYTES), 1);
        let size = PIECE_BYTES * 2 + 5;
        assert_eq!(pieces(size), 3);
        assert_eq!(piece_bytes(size, 1), Some(PIECE_BYTES));
        assert_eq!(piece_bytes(size, 2), Some(5));
        assert_eq!(piece_bytes(size, 3), None);
        assert_eq!(piece_bytes(size, u64::MAX), None);
    }
}
