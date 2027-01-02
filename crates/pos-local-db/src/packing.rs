//! Packs the events and receipts that were there before they were kept packed (ADR-045), a few at a
//! time while the till runs. Each step is a transaction of its own: a power cut between two of them, or
//! in one, leaves every text readable, packed or not.

use crate::{SqliteStore, StoreError, packed};

/// The table, and the column its text is in.
const TABLES: [(&str, &str); 2] = [("outbox_events", "payload_json"), ("receipts", "document_json")];

impl SqliteStore {
    /// Packs at most `rows` older ones. `false`: there are no more.
    pub async fn pack_older(&self, rows: u32) -> Result<bool, StoreError> {
        for (table, column) in TABLES {
            let (done, last): (i64, i64) =
                sqlx::query_as("SELECT done, last FROM packing WHERE table_name = ?")
                    .bind(table)
                    .fetch_one(self.db().readers())
                    .await
                    .map_err(StoreError::from_sqlx)?;
            if done >= last {
                continue;
            }
            // What is there already never changes, so it is read before the till has to wait.
            let found: Vec<(i64, String)> = sqlx::query_as(&format!(
                "SELECT rowid, {column} FROM {table} WHERE rowid > ? AND rowid <= ? AND packed IS NULL
                  ORDER BY rowid LIMIT ?"
            ))
            .bind(done)
            .bind(last)
            .bind(rows)
            .fetch_all(self.db().readers())
            .await
            .map_err(StoreError::from_sqlx)?;
            let upto = match found.last() {
                Some((at, _)) if found.len() == rows as usize => *at,
                _ => last,
            };
            let small: Vec<(i64, Vec<u8>)> = tokio::task::spawn_blocking(move || {
                found
                    .iter()
                    .filter_map(|(at, text)| Some((*at, packed::pack(text)?)))
                    .collect()
            })
            .await
            .map_err(|e| StoreError::io("packing", e))?;

            let mut tx = self
                .db()
                .writer()
                .begin_with("BEGIN IMMEDIATE")
                .await
                .map_err(StoreError::from_sqlx)?;
            let pack =
                format!("UPDATE {table} SET packed = ?, {column} = ? WHERE rowid = ? AND packed IS NULL");
            for (at, bytes) in small {
                sqlx::query(&pack)
                    .bind(bytes)
                    .bind(packed::GONE)
                    .bind(at)
                    .execute(&mut *tx)
                    .await
                    .map_err(StoreError::from_sqlx)?;
            }
            sqlx::query("UPDATE packing SET done = ? WHERE table_name = ?")
                .bind(upto)
                .bind(table)
                .execute(&mut *tx)
                .await
                .map_err(StoreError::from_sqlx)?;
            tx.commit().await.map_err(StoreError::from_sqlx)?;
            return Ok(true);
        }
        Ok(false)
    }
}
