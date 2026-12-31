//! OneDrive's own rules: <https://learn.microsoft.com/graph/onedrive-sharepoint-appfolder>,
//! <https://learn.microsoft.com/graph/api/driveitem-createuploadsession>,
//! <https://learn.microsoft.com/entra/identity-platform/v2-oauth2-device-code>.
//!
//! The files are in the app's own folder, `Apps/Sale OS` in the owner's drive. It is made when it
//! is first asked for.

use super::{Addresses, DriveAccount, DriveFile, Failure, PIECE_TIMEOUT, Sent, failure};
use crate::client::check_base_url;
use reqwest::header::{CONTENT_RANGE, LOCATION};
use reqwest::{Response, StatusCode};
use serde_json::{Value, json};

/// A piece is a multiple of this, and less than 60 MiB.
pub const STEP: u64 = 320 * 1024;

pub fn addresses() -> Addresses {
    Addresses {
        sign_in: "https://login.microsoftonline.com/common/oauth2/v2.0".into(),
        api: "https://graph.microsoft.com/v1.0".into(),
    }
}

pub fn sign_in(at: &Addresses) -> (String, &'static str) {
    (
        format!("{}/devicecode", at.sign_in),
        "https://graph.microsoft.com/Files.ReadWrite.AppFolder offline_access",
    )
}

pub fn token(at: &Addresses) -> String {
    format!("{}/token", at.sign_in)
}

/// `nextExpectedRanges: ["3276800-"]`: all before is there.
fn next(v: &Value) -> Option<u64> {
    let range = v["nextExpectedRanges"][0].as_str()?;
    range.split('-').next()?.parse().ok()
}

fn not_safe() -> Failure {
    Failure {
        status: Some(StatusCode::BAD_GATEWAY),
        code: String::new(),
        says: "it leads to an address that is not safe".into(),
    }
}

impl DriveAccount {
    fn app_folder(&self) -> String {
        format!("{}/me/drive/special/approot", self.app.at.api)
    }

    /// A file in it. The names are the till's own: letters, digits, dots, dashes.
    fn in_the_folder(&self, name: &str, more: &str) -> String {
        format!("{}:/{name}:{more}", self.app_folder())
    }

    pub(super) async fn microsoft_owner(&self) -> Result<Option<String>, Failure> {
        let v = self.asked_json(|http| http.get(self.app_folder())).await?;
        let user = &v["createdBy"]["user"];
        let of = ["email", "displayName"].iter().find_map(|k| user[*k].as_str());
        Ok(of.map(str::to_owned))
    }

    pub(super) async fn microsoft_files(&self) -> Result<Vec<DriveFile>, Failure> {
        let mut all = Vec::new();
        let mut page = format!(
            "{}/children?$select=id,name,size,file&$top=200",
            self.app_folder()
        );
        loop {
            let v = self.asked_json(|http| http.get(&page)).await?;
            for f in v["value"].as_array().into_iter().flatten() {
                let (Some(id), Some(name), true) =
                    (f["id"].as_str(), f["name"].as_str(), f["file"].is_object())
                else {
                    continue;
                };
                all.push(DriveFile {
                    id: id.into(),
                    name: name.into(),
                    size: f["size"].as_u64().unwrap_or(0),
                });
            }
            match v["@odata.nextLink"].as_str() {
                // The token goes to Microsoft only.
                Some(next) if next.starts_with(&self.app.at.api) => page = next.to_owned(),
                _ => return Ok(all),
            }
        }
    }

    pub(super) async fn microsoft_begin(&self, name: &str) -> Result<String, Failure> {
        let what = json!({ "item": { "@microsoft.graph.conflictBehavior": "replace" } });
        let to = self.in_the_folder(name, "/createUploadSession");
        let v = self.asked_json(|http| http.post(&to).json(&what)).await?;
        Ok(v["uploadUrl"].as_str().unwrap_or_default().to_owned())
    }

    /// What an upload's own address answers. It takes no token: it is one.
    async fn microsoft_sent(res: Response) -> Result<Sent, Failure> {
        match res.status().as_u16() {
            201 => Ok(Sent::Done),
            200 | 202 => {
                let bytes = res.bytes().await?;
                let v: Value = serde_json::from_slice(&bytes).unwrap_or_default();
                // The last piece is answered with the file itself.
                Ok(next(&v).map_or(Sent::Done, Sent::To))
            }
            404 | 410 => Ok(Sent::Forgotten),
            _ => Err(failure(res).await),
        }
    }

    pub(super) async fn microsoft_how_far(&self, address: &str, _: u64) -> Result<Sent, Failure> {
        Self::microsoft_sent(self.http.get(address).send().await?).await
    }

    pub(super) async fn microsoft_piece(
        &self,
        address: &str,
        at: u64,
        piece: Vec<u8>,
        all: u64,
    ) -> Result<Sent, Failure> {
        let last = at + piece.len() as u64 - 1;
        let res = self
            .http
            .put(address)
            .timeout(PIECE_TIMEOUT)
            .header(CONTENT_RANGE, format!("bytes {at}-{last}/{all}"))
            .body(piece)
            .send()
            .await?;
        // It has this piece already.
        if res.status() == StatusCode::RANGE_NOT_SATISFIABLE {
            return self.microsoft_how_far(address, all).await;
        }
        Self::microsoft_sent(res).await
    }

    pub(super) async fn microsoft_get(&self, name: &str) -> Result<Response, Failure> {
        let from = self.in_the_folder(name, "/content");
        let res = self.asked(|http| http.get(&from)).await?;
        // The file is somewhere else, at an address that needs no token and must not get one.
        let res = if res.status().is_redirection() {
            let to = res.headers().get(LOCATION).and_then(|v| v.to_str().ok());
            let to = to.filter(|to| check_base_url(to).is_ok()).ok_or_else(not_safe)?;
            self.http
                .get(to)
                .timeout(std::time::Duration::from_secs(3 * 3600))
                .send()
                .await?
        } else {
            res
        };
        if res.status().is_success() {
            Ok(res)
        } else {
            Err(failure(res).await)
        }
    }

    pub(super) async fn microsoft_remove(&self, name: &str) -> Result<(), Failure> {
        let what = self.in_the_folder(name, "");
        let what = what.trim_end_matches(':');
        let res = self.asked(|http| http.delete(what)).await?;
        if res.status().is_success() || res.status() == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(failure(res).await)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_wanted_next() {
        assert_eq!(
            next(&json!({ "nextExpectedRanges": ["3276800-"] })),
            Some(3_276_800)
        );
        assert_eq!(next(&json!({ "nextExpectedRanges": ["0-26", "30-"] })), Some(0));
        assert_eq!(next(&json!({ "id": "x" })), None);
    }
}
