//! What makes this the main till: its certificate, which the tills that joined know it by, and the
//! keys of what it signs. In an encrypted file of its own, kept with the shop's data in every backup,
//! so that a main till brought back on another computer is still the same to them.

use crate::ShopError;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hmac::{Hmac, Mac};
use pos_cloud_db::local::LocalSql;
use pos_cloud_db::{Sql, Value};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub struct Identity {
    /// The certificate and its private key, in DER.
    pub certificate: Vec<u8>,
    pub private_key: Vec<u8>,
    /// Signs the tokens that last a quarter of an hour.
    pub token_seed: [u8; 32],
    /// Seals what a till shows to get one.
    seal: [u8; 32],
    /// The account every business of the cloud belongs to. Nobody signs in with it.
    pub account: Uuid,
    /// Another one each time the main till came back from a backup.
    pub epoch: Uuid,
}

fn random() -> Result<[u8; 32], ShopError> {
    let mut out = [0; 32];
    getrandom::fill(&mut out).map_err(|e| ShopError::Failed(e.to_string()))?;
    Ok(out)
}

fn read(db: &LocalSql, name: &str) -> Result<Option<Vec<u8>>, ShopError> {
    let rows = Sql::query(db, "SELECT value FROM identity WHERE name = ?", vec![name.into()])?;
    rows.first()
        .map(|r| r.blob(0))
        .transpose()
        .map_err(ShopError::from)
}

fn write(db: &LocalSql, name: &str, value: &[u8]) -> Result<(), ShopError> {
    Sql::query(
        db,
        "INSERT INTO identity (name, value) VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET value = ?2",
        vec![name.into(), Value::Blob(value.to_vec())],
    )?;
    Ok(())
}

impl Identity {
    /// Reads it, or makes it the first time. `anew`: the files come from a backup.
    pub fn of(db: &LocalSql, anew: bool) -> Result<Self, ShopError> {
        db.script(
            "CREATE TABLE IF NOT EXISTS identity (name TEXT PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID",
        )?;
        if read(db, "certificate")?.is_none() {
            let made = rcgen::generate_simple_self_signed(vec!["sale-os-main-till".to_owned()])
                .map_err(|e| ShopError::Failed(e.to_string()))?;
            write(db, "private_key", &made.signing_key.serialize_der())?;
            write(db, "seal", &random()?)?;
            write(db, "account", Uuid::now_v7().as_bytes())?;
            // Last: with it the rest is there.
            write(db, "certificate", made.cert.der())?;
        }
        if anew || read(db, "epoch")?.is_none() {
            // Tokens from before end at once, so that every till asks again and hears of it.
            write(db, "token_seed", &random()?)?;
            write(db, "epoch", Uuid::now_v7().as_bytes())?;
        }
        let get = |name: &str| -> Result<Vec<u8>, ShopError> {
            read(db, name)?.ok_or_else(|| ShopError::Failed(format!("the main till's {name} is missing")))
        };
        let of = |name: &str| -> Result<[u8; 32], ShopError> {
            let bytes = get(name)?;
            bytes
                .try_into()
                .map_err(|_| ShopError::Failed(format!("the main till's {name} is damaged")))
        };
        let id = |name: &str| -> Result<Uuid, ShopError> {
            Uuid::from_slice(&get(name)?).map_err(|e| ShopError::Failed(e.to_string()))
        };
        Ok(Self {
            certificate: get("certificate")?,
            private_key: get("private_key")?,
            token_seed: of("token_seed")?,
            seal: of("seal")?,
            account: id("account")?,
            epoch: id("epoch")?,
        })
    }

    /// The SHA-256 of the certificate.
    pub fn fingerprint(&self) -> [u8; 32] {
        Sha256::digest(&self.certificate).into()
    }

    fn mac(&self, text: &str) -> Hmac<Sha256> {
        let mut mac =
            <Hmac<Sha256> as Mac>::new_from_slice(&self.seal).unwrap_or_else(|e| unreachable!("{e}"));
        mac.update(text.as_bytes());
        mac
    }

    /// What a till shows for its next token. It says all there is to know of the till, so that a main
    /// till whose backup is from before that till joined can let it in again.
    pub fn sealed(&self, pass: &Pass) -> String {
        let text = B64.encode(serde_json::to_vec(pass).unwrap_or_default());
        let seal = B64.encode(self.mac(&text).finalize().into_bytes());
        format!("{text}.{seal}")
    }

    /// `None`: it was not sealed here.
    pub fn opened(&self, pass: &str) -> Option<Pass> {
        let (text, seal) = pass.split_once('.')?;
        self.mac(text).verify_slice(&B64.decode(seal).ok()?).ok()?;
        serde_json::from_slice(&B64.decode(text).ok()?).ok()
    }
}

/// Who a till is to the main till.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pass {
    pub business: Uuid,
    pub device: Uuid,
    pub register: Uuid,
    pub location: Uuid,
    pub name: String,
    pub code: String,
    pub installation: Uuid,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stays_the_same_and_begins_anew_after_a_backup() {
        let db = LocalSql::in_memory().unwrap();
        let first = Identity::of(&db, false).unwrap();
        let again = Identity::of(&db, false).unwrap();
        assert_eq!(first.fingerprint(), again.fingerprint());
        assert_eq!((first.epoch, first.token_seed), (again.epoch, again.token_seed));
        let anew = Identity::of(&db, true).unwrap();
        assert_eq!(first.fingerprint(), anew.fingerprint(), "the tills still know it");
        assert_ne!(first.epoch, anew.epoch);
        assert_ne!(first.token_seed, anew.token_seed);

        let pass = Pass {
            business: Uuid::now_v7(),
            device: Uuid::now_v7(),
            register: Uuid::now_v7(),
            location: Uuid::now_v7(),
            name: "Till 2".into(),
            code: "R02".into(),
            installation: Uuid::now_v7(),
        };
        let sealed = first.sealed(&pass);
        assert_eq!(anew.opened(&sealed), Some(pass.clone()));
        let other = Identity::of(&LocalSql::in_memory().unwrap(), false).unwrap();
        assert_eq!(other.opened(&sealed), None, "another shop's");
        let (text, seal) = sealed.split_once('.').unwrap();
        let mut forged: Pass = pass;
        forged.device = Uuid::now_v7();
        let forged = B64.encode(serde_json::to_vec(&forged).unwrap());
        for bad in [
            String::new(),
            text.to_owned(),
            format!("{forged}.{seal}"),
            format!("{text}."),
        ] {
            assert_eq!(first.opened(&bad), None);
        }
    }
}
