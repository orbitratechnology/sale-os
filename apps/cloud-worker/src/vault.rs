//! The tills' backups, in an R2 bucket.

use axum::body::Bytes;
use cloud_api::backups::{Vault, VaultError};
use worker::send::SendFuture;
use worker::{Env, Error};

pub struct Bucket(worker::Bucket);

impl Bucket {
    pub fn of(env: &Env) -> worker::Result<Self> {
        env.bucket("BACKUPS").map(Self)
    }
}

#[async_trait::async_trait]
impl Vault for Bucket {
    async fn put(&self, key: &str, bytes: Bytes, sha256: [u8; 32]) -> Result<(), VaultError> {
        SendFuture::new(async {
            let put = self.0.put(key, Vec::from(bytes)).sha256(sha256.to_vec());
            let Err(e) = put.execute().await else {
                return Ok(());
            };
            let text = e.to_string();
            // R2 compares the SHA-256 itself.
            if text.contains("10037") {
                return Err(VaultError::Damaged);
            }
            // The bucket keeps every file for a week, even from being written again: sent
            // twice is fine when it is the same.
            let there = self.0.head(key).await.ok().flatten();
            match there.and_then(|o| o.checksum().sha256) {
                Some(sum) if sum == sha256 => Ok(()),
                _ => Err(VaultError::Failed(text)),
            }
        })
        .await
    }

    async fn get(&self, key: &str) -> Result<Option<Bytes>, String> {
        SendFuture::new(async {
            let Some(found) = self.0.get(key).execute().await? else {
                return Ok(None);
            };
            match found.body() {
                Some(body) => body.bytes().await.map(|b| Some(b.into())),
                None => Ok(None),
            }
        })
        .await
        .map_err(|e: Error| e.to_string())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
        SendFuture::new(self.0.list().prefix(prefix).execute())
            .await
            .map(|found| found.objects().iter().map(worker::Object::key).collect())
            .map_err(|e| e.to_string())
    }

    async fn delete(&self, keys: Vec<String>) -> Result<(), String> {
        SendFuture::new(self.0.delete_multiple(keys))
            .await
            .map_err(|e| e.to_string())
    }
}
