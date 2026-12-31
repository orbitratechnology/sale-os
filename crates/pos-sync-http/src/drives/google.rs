//! Google Drive's own rules: <https://developers.google.com/drive/api/guides/manage-uploads>,
//! <https://developers.google.com/identity/protocols/oauth2/limited-input-device>.
//!
//! The files are in a folder "Sale OS" that the owner sees. With `drive.file` Google shows an app
//! nothing but what it made itself, so the folder is not looked for among the owner's.

use super::{Addresses, DriveAccount, DriveFile, Failure, PIECE_TIMEOUT, Sent, failure};
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, HeaderMap, LOCATION, RANGE};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde_json::json;

/// A piece is a multiple of this.
pub const STEP: u64 = 256 * 1024;
const FOLDER: &str = "Sale OS";
const IS_FOLDER: &str = "application/vnd.google-apps.folder";

pub fn addresses() -> Addresses {
    Addresses {
        sign_in: "https://oauth2.googleapis.com".into(),
        api: "https://www.googleapis.com".into(),
    }
}

/// Where a code comes from, and what is asked for: files the app makes itself, no others.
pub fn sign_in(at: &Addresses) -> (String, &'static str) {
    (
        format!("{}/device/code", at.sign_in),
        "https://www.googleapis.com/auth/drive.file",
    )
}

pub fn token(at: &Addresses) -> String {
    format!("{}/token", at.sign_in)
}

/// Text in a search, between single quotes.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Google's `Range: bytes=0-262143`: all before 262,144 is there. Without one nothing is.
fn there(headers: &HeaderMap) -> u64 {
    headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok()?.rsplit('-').next()?.parse::<u64>().ok())
        .map_or(0, |last| last + 1)
}

impl DriveAccount {
    fn files_at(&self, more: &str) -> String {
        format!("{}/drive/v3/files{more}", self.app.at.api)
    }

    /// What Sale OS has there that `query` names, the newest first.
    async fn search(&self, query: &str) -> Result<Vec<DriveFile>, Failure> {
        let mut all = Vec::new();
        let mut page = String::new();
        loop {
            let make = |http: &Client| -> RequestBuilder {
                let mut ask = vec![
                    ("q", format!("trashed = false and {query}")),
                    ("orderBy", "createdTime desc".into()),
                    ("pageSize", "1000".into()),
                    ("fields", "nextPageToken,files(id,name,size)".into()),
                ];
                if !page.is_empty() {
                    ask.push(("pageToken", page.clone()));
                }
                http.get(self.files_at("")).query(&ask)
            };
            let v = self.asked_json(make).await?;
            for f in v["files"].as_array().into_iter().flatten() {
                let (Some(id), Some(name)) = (f["id"].as_str(), f["name"].as_str()) else {
                    continue;
                };
                // Google writes it as text.
                let size = f["size"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
                all.push(DriveFile {
                    id: id.into(),
                    name: name.into(),
                    size,
                });
            }
            match v["nextPageToken"].as_str() {
                Some(next) => page = next.to_owned(),
                None => return Ok(all),
            }
        }
    }

    async fn named(&self, name: &str) -> Result<Vec<DriveFile>, Failure> {
        self.search(&format!("name = {} and mimeType != '{IS_FOLDER}'", quoted(name)))
            .await
    }

    pub(super) async fn google_files(&self) -> Result<Vec<DriveFile>, Failure> {
        let mut all = self.search(&format!("mimeType != '{IS_FOLDER}'")).await?;
        // Two of one name: an upload was done, and the one before it is not removed yet.
        let mut seen = std::collections::HashSet::new();
        all.retain(|f| seen.insert(f.name.clone()));
        Ok(all)
    }

    pub(super) async fn google_owner(&self) -> Result<Option<String>, Failure> {
        let v = self
            .asked_json(|http| {
                http.get(format!("{}/drive/v3/about", self.app.at.api))
                    .query(&[("fields", "user(displayName,emailAddress)")])
            })
            .await?;
        let of = ["emailAddress", "displayName"]
            .iter()
            .find_map(|k| v["user"][*k].as_str());
        Ok(of.map(str::to_owned))
    }

    /// The folder for the files, made when it is not there.
    async fn google_folder(&self) -> Result<String, Failure> {
        let mut folder = self.folder.lock().await;
        if let Some(id) = &*folder {
            return Ok(id.clone());
        }
        let query = format!("name = {} and mimeType = '{IS_FOLDER}'", quoted(FOLDER));
        let id = match self.search(&query).await?.into_iter().next() {
            Some(there) => there.id,
            None => {
                let about = json!({ "name": FOLDER, "mimeType": IS_FOLDER });
                let v = self
                    .asked_json(|http| {
                        http.post(self.files_at(""))
                            .query(&[("fields", "id")])
                            .json(&about)
                    })
                    .await?;
                v["id"].as_str().unwrap_or_default().to_owned()
            }
        };
        *folder = Some(id.clone());
        Ok(id)
    }

    pub(super) async fn google_begin(&self, name: &str, all: u64) -> Result<String, Failure> {
        let mut again = true;
        loop {
            let folder = self.google_folder().await?;
            let about = json!({ "name": name, "parents": [folder] });
            let res = self
                .asked(|http| {
                    http.post(format!("{}/upload/drive/v3/files", self.app.at.api))
                        .query(&[("uploadType", "resumable"), ("fields", "id")])
                        .header("X-Upload-Content-Type", "application/octet-stream")
                        .header("X-Upload-Content-Length", all)
                        .json(&about)
                })
                .await?;
            // The owner threw the folder away since.
            if res.status() == StatusCode::NOT_FOUND && std::mem::take(&mut again) {
                *self.folder.lock().await = None;
                continue;
            }
            if !res.status().is_success() {
                return Err(failure(res).await);
            }
            let address = res.headers().get(LOCATION).and_then(|v| v.to_str().ok());
            return Ok(address.unwrap_or_default().to_owned());
        }
    }

    /// Sends one piece, or with none asks how much is there.
    pub(super) async fn google_piece(
        &self,
        address: &str,
        piece: Option<(u64, Vec<u8>)>,
        all: u64,
    ) -> Result<Sent, Failure> {
        let ask = self.http.put(address).timeout(PIECE_TIMEOUT);
        let ask = match piece {
            None => ask
                .header(CONTENT_RANGE, format!("bytes */{all}"))
                .header(CONTENT_LENGTH, 0),
            Some((at, piece)) => {
                let last = at + piece.len() as u64 - 1;
                ask.header(CONTENT_RANGE, format!("bytes {at}-{last}/{all}"))
                    .body(piece)
            }
        };
        let res = ask.send().await?;
        match res.status().as_u16() {
            200 | 201 => Ok(Sent::Done),
            308 => Ok(Sent::To(there(res.headers()))),
            404 | 410 => Ok(Sent::Forgotten),
            _ => Err(failure(res).await),
        }
    }

    pub(super) async fn google_get(&self, name: &str) -> Result<Response, Failure> {
        let Some(newest) = self.named(name).await?.into_iter().next() else {
            return Err(Failure {
                status: Some(StatusCode::NOT_FOUND),
                code: String::new(),
                says: "the file is not there any more".into(),
            });
        };
        let res = self
            .asked(|http| {
                http.get(self.files_at(&format!("/{}", newest.id)))
                    .query(&[("alt", "media")])
                    // As long as the line needs.
                    .timeout(std::time::Duration::from_secs(3 * 3600))
            })
            .await?;
        if res.status().is_success() {
            Ok(res)
        } else {
            Err(failure(res).await)
        }
    }

    pub(super) async fn google_remove(&self, name: &str, keep: Option<&str>) -> Result<(), Failure> {
        for f in self.named(name).await? {
            if Some(f.id.as_str()) == keep {
                continue;
            }
            let res = self
                .asked(|http| http.delete(self.files_at(&format!("/{}", f.id))))
                .await?;
            if !res.status().is_success() && res.status() != StatusCode::NOT_FOUND {
                return Err(failure(res).await);
            }
        }
        Ok(())
    }

    /// Takes away what the file that just arrived replaces.
    pub(super) async fn google_only_newest(&self, name: &str) -> Result<(), Failure> {
        let newest = self.named(name).await?.into_iter().next();
        match newest {
            Some(f) => self.google_remove(name, Some(&f.id)).await,
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_there_already() {
        let mut h = HeaderMap::new();
        assert_eq!(there(&h), 0);
        h.insert(RANGE, "bytes=0-262143".parse().unwrap());
        assert_eq!(there(&h), 262_144);
    }

    #[test]
    fn a_name_cannot_end_the_search() {
        assert_eq!(quoted("Nuwan's \\ shop"), "'Nuwan\\'s \\\\ shop'");
    }
}
