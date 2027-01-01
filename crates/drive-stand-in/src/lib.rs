//! Google Drive and OneDrive as a till meets them, on this computer, for tests: signing in with a
//! code, tokens that end, files, uploads in pieces, and everything that goes wrong on the way. It
//! follows the companies' published rules and refuses what they refuse, such as a piece that is not
//! a multiple of 256 KiB (Google) or 320 KiB (Microsoft), or a token sent to an upload's address.

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const GOOGLE_FOLDER: &str = "application/vnd.google-apps.folder";
pub const CLIENT_ID: &str = "sale-os-test";
pub const CLIENT_SECRET: &str = "not-really-a-secret";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    Google,
    Microsoft,
}

#[derive(Clone, Copy, PartialEq)]
enum CodeIs {
    Waiting,
    Approved,
    Declined,
    Expired,
}

struct Upload {
    name: String,
    /// Google is told at the start; Microsoft with each piece.
    all: Option<u64>,
    there: Vec<u8>,
    done: bool,
}

struct File {
    id: String,
    name: String,
    bytes: Vec<u8>,
}

struct World {
    of: Of,
    url: String,
    next: u64,
    codes: HashMap<String, CodeIs>,
    last_code: String,
    refresh: HashSet<String>,
    access: HashSet<String>,
    files: Vec<File>,
    folders: Vec<(String, String)>,
    uploads: HashMap<String, Upload>,
    room: Option<usize>,
    cut_after: Option<u64>,
    offline_after: Option<u64>,
    offline: bool,
    busy: u32,
    asked: Vec<String>,
    /// Everything that was sent: addresses, headers and bodies.
    heard: Vec<u8>,
}

/// One company's drive of one person.
#[derive(Clone)]
pub struct StandIn {
    world: Arc<Mutex<World>>,
    url: String,
    of: Of,
}

fn held(world: &Mutex<World>) -> MutexGuard<'_, World> {
    world.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The line is cut: the connection ends without an answer.
fn cut() -> ! {
    std::panic::resume_unwind(Box::new("the line was cut"))
}

impl StandIn {
    /// Starts it on the current runtime.
    ///
    /// # Panics
    /// This computer gives no port.
    pub async fn start(of: Of) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let world = Arc::new(Mutex::new(World {
            of,
            url: url.clone(),
            next: 0,
            codes: HashMap::new(),
            last_code: String::new(),
            refresh: HashSet::new(),
            access: HashSet::new(),
            files: Vec::new(),
            folders: Vec::new(),
            uploads: HashMap::new(),
            room: None,
            cut_after: None,
            offline_after: None,
            offline: false,
            busy: 0,
            asked: Vec::new(),
            heard: Vec::new(),
        }));
        let app = axum::Router::new()
            .fallback(answer)
            .layer(axum::extract::DefaultBodyLimit::disable())
            .with_state(world.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { world, url, of }
    }

    /// Where it signs people in, and where it answers.
    pub fn addresses(&self) -> (String, String) {
        (format!("{}/sign-in", self.url), format!("{}/api", self.url))
    }

    /// Its address, for a program of its own.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn of(&self) -> Of {
        self.of
    }

    fn code_is(&self, what: CodeIs) {
        let mut w = held(&self.world);
        let last = w.last_code.clone();
        w.codes.insert(last, what);
    }

    /// The owner typed the last code in and agreed.
    pub fn approve(&self) {
        self.code_is(CodeIs::Approved);
    }
    pub fn decline(&self) {
        self.code_is(CodeIs::Declined);
    }
    pub fn let_the_code_run_out(&self) {
        self.code_is(CodeIs::Expired);
    }

    /// The owner took the permission back.
    pub fn revoke(&self) {
        let mut w = held(&self.world);
        w.refresh.clear();
        w.access.clear();
    }

    /// The hour of every token is over.
    pub fn an_hour_later(&self) {
        held(&self.world).access.clear();
    }

    /// The line is cut once, when so many more bytes of files have arrived.
    pub fn cut_after(&self, bytes: u64) {
        held(&self.world).cut_after = Some(bytes);
    }

    pub fn offline(&self, off: bool) {
        held(&self.world).offline = off;
    }

    /// Nobody can reach it any more once so many bytes of files have arrived; it still answers to the
    /// last of them.
    pub fn offline_after(&self, bytes: u64) {
        held(&self.world).offline_after = Some(bytes);
    }

    pub fn is_offline(&self) -> bool {
        held(&self.world).offline
    }

    /// It holds no more than this.
    pub fn room(&self, bytes: Option<usize>) {
        held(&self.world).room = bytes;
    }

    /// Asks for patience this many times.
    pub fn busy(&self, times: u32) {
        held(&self.world).busy = times;
    }

    /// Uploads that were not finished are not known any more, as after a week.
    pub fn forget_uploads(&self) {
        held(&self.world).uploads.retain(|_, u| u.done);
    }

    /// The owner emptied the drive.
    pub fn empty(&self) {
        let mut w = held(&self.world);
        w.files.clear();
        w.folders.clear();
    }

    pub fn files(&self) -> Vec<(String, Vec<u8>)> {
        let w = held(&self.world);
        w.files
            .iter()
            .map(|f| (f.name.clone(), f.bytes.clone()))
            .collect()
    }

    /// Changes one byte in the middle of a file.
    pub fn damage(&self, name: &str) {
        let mut w = held(&self.world);
        for f in w.files.iter_mut().filter(|f| f.name == name) {
            let mid = f.bytes.len() / 2;
            f.bytes[mid] ^= 0xff;
        }
    }

    /// The requests so far, as "PUT /upload/3".
    pub fn asked(&self) -> Vec<String> {
        held(&self.world).asked.clone()
    }

    /// How much it was sent so far.
    pub fn heard_bytes(&self) -> usize {
        held(&self.world).heard.len()
    }

    /// Everything it was ever sent.
    pub fn heard(&self) -> Vec<u8> {
        held(&self.world).heard.clone()
    }
}

fn say(status: u16, body: &Value) -> Response {
    let mut r = Response::new(Body::from(body.to_string()));
    *r.status_mut() = StatusCode::from_u16(status).unwrap();
    r
}

fn form(body: &[u8]) -> HashMap<String, String> {
    fields(&String::from_utf8_lossy(body))
}

/// `a=b&c=d`, with what the web writes as `%20` or `+`.
fn fields(text: &str) -> HashMap<String, String> {
    let plain = |t: &str| {
        let t = t.replace('+', " ");
        let (mut out, mut bytes) = (Vec::new(), t.bytes());
        while let Some(b) = bytes.next() {
            if b == b'%' {
                let hex: String = bytes.by_ref().take(2).map(char::from).collect();
                out.push(u8::from_str_radix(&hex, 16).unwrap_or(b'?'));
            } else {
                out.push(b);
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    text.split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (plain(k), plain(v)))
        .collect()
}

async fn answer(State(world): State<Arc<Mutex<World>>>, request: Request) -> Response {
    let (head, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap_or_default();
    let mut w = held(&world);
    if w.offline {
        drop(w);
        cut();
    }
    let path = head.uri.path().to_owned();
    w.asked.push(format!("{} {path}", head.method));
    w.heard
        .extend_from_slice(format!("{} {} {:?}\n", head.method, head.uri, head.headers).as_bytes());
    w.heard.extend_from_slice(&body);
    if let Some(what) = path.strip_prefix("/sign-in/") {
        return w.sign_in(what, &form(&body));
    }
    if let Some(id) = path.strip_prefix("/upload/") {
        let answer = w.upload(id, &head.method, &head.headers, &body);
        drop(w);
        return answer.unwrap_or_else(|| cut());
    }
    if let Some(id) = path.strip_prefix("/download/") {
        assert!(!head.headers.contains_key("authorization"), "a token went astray");
        let found = w.files.iter().find(|f| f.id == id);
        return found.map_or_else(
            || say(404, &json!({})),
            |f| Response::new(Body::from(f.bytes.clone())),
        );
    }
    let Some(path) = path.strip_prefix("/api/") else {
        return say(404, &json!({}));
    };
    if w.busy > 0 {
        w.busy -= 1;
        return say(
            429,
            &json!({ "error": { "code": "activityLimitReached", "message": "Slow down" } }),
        );
    }
    let token = head
        .headers
        .get("authorization")
        .and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    if !token.is_some_and(|t| w.access.contains(t)) {
        return say(
            401,
            &json!({ "error": { "code": 401, "message": "Invalid Credentials" } }),
        );
    }
    let query = fields(head.uri.query().unwrap_or_default());
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    match w.of {
        Of::Google => w.google(&head.method, path, &query, &body),
        Of::Microsoft => w.microsoft(&head.method, path, &body),
    }
}

impl World {
    fn id(&mut self) -> String {
        self.next += 1;
        format!("{}", self.next)
    }

    fn sign_in(&mut self, what: &str, form: &HashMap<String, String>) -> Response {
        let get = |k: &str| form.get(k).map(String::as_str).unwrap_or_default();
        let wrong = |status: u16, error: &str| {
            say(
                status,
                &json!({ "error": error, "error_description": format!("{error} happened") }),
            )
        };
        if get("client_id") != CLIENT_ID {
            return wrong(401, "invalid_client");
        }
        let google = self.of == Of::Google;
        match what {
            "device/code" | "devicecode" => {
                let scope = if google {
                    "https://www.googleapis.com/auth/drive.file"
                } else {
                    "https://graph.microsoft.com/Files.ReadWrite.AppFolder offline_access"
                };
                if get("scope") != scope {
                    return wrong(400, "invalid_scope");
                }
                let code = format!("device-code-{}", self.id());
                self.codes.insert(code.clone(), CodeIs::Waiting);
                self.last_code.clone_from(&code);
                let page = if google {
                    "verification_url"
                } else {
                    "verification_uri"
                };
                let mut v = json!({ "device_code": code, "user_code": "GQVQ-JKEC", "expires_in": 900, "interval": 0 });
                v[page] = json!(if google {
                    "https://www.google.com/device"
                } else {
                    "https://microsoft.com/devicelogin"
                });
                say(200, &v)
            }
            "token" => {
                if google && get("client_secret") != CLIENT_SECRET {
                    return wrong(401, "invalid_client");
                }
                let old = get("refresh_token").to_owned();
                match get("grant_type") {
                    "refresh_token" if self.refresh.contains(&old) => {
                        // Microsoft gives another each time, and the one before ends.
                        let new = if google {
                            None
                        } else {
                            Some(self.lasting(Some(&old)))
                        };
                        self.tokens(new)
                    }
                    "refresh_token" => wrong(400, "invalid_grant"),
                    "urn:ietf:params:oauth:grant-type:device_code" => {
                        match self.codes.get(get("device_code")) {
                            Some(CodeIs::Approved) => {
                                self.codes.remove(get("device_code"));
                                let new = self.lasting(None);
                                self.tokens(Some(new))
                            }
                            Some(CodeIs::Waiting) => {
                                wrong(if google { 428 } else { 400 }, "authorization_pending")
                            }
                            Some(CodeIs::Declined) if google => wrong(403, "access_denied"),
                            Some(CodeIs::Declined) => wrong(400, "authorization_declined"),
                            _ => wrong(400, "expired_token"),
                        }
                    }
                    _ => wrong(400, "unsupported_grant_type"),
                }
            }
            _ => wrong(404, "not_found"),
        }
    }

    fn lasting(&mut self, old: Option<&str>) -> String {
        if let Some(old) = old {
            self.refresh.remove(old);
        }
        let new = format!("lasting-token-{}", self.id());
        self.refresh.insert(new.clone());
        new
    }

    fn tokens(&mut self, lasting: Option<String>) -> Response {
        let access = format!("access-token-{}", self.id());
        self.access.insert(access.clone());
        let mut v = json!({ "access_token": access, "expires_in": 3600, "token_type": "Bearer" });
        if let Some(lasting) = lasting {
            v["refresh_token"] = json!(lasting);
        }
        say(200, &v)
    }

    fn full(&self, more: usize) -> bool {
        let used: usize = self.files.iter().map(|f| f.bytes.len()).sum();
        self.room.is_some_and(|room| used + more > room)
    }

    fn begin(&mut self, name: &str, all: Option<u64>) -> String {
        let id = self.id();
        self.uploads.insert(
            id.clone(),
            Upload {
                name: name.to_owned(),
                all,
                there: Vec::new(),
                done: false,
            },
        );
        format!("{}/upload/{id}", self.url)
    }

    fn google(
        &mut self,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        body: &Value,
    ) -> Response {
        let folder = |v: &Value| v["mimeType"] == GOOGLE_FOLDER;
        match (method.as_str(), path) {
            ("GET", "drive/v3/about") => say(
                200,
                &json!({ "user": { "displayName": "Nuwan", "emailAddress": "nuwan@example.com" } }),
            ),
            ("GET", "drive/v3/files") => {
                let q = query.get("q").cloned().unwrap_or_default();
                assert!(q.starts_with("trashed = false and "), "{q}");
                // The text between the first single quotes; `\'` is one inside it.
                let name = q.split_once("name = '").map(|(_, rest)| {
                    let (mut out, mut chars) = (String::new(), rest.chars());
                    while let Some(c) = chars.next().filter(|c| *c != '\'') {
                        out.extend(if c == '\\' { chars.next() } else { Some(c) });
                    }
                    out
                });
                let folders = q.contains(&format!("mimeType = '{GOOGLE_FOLDER}'"));
                let all: Vec<Value> = if folders {
                    let these = self.folders.iter().rev();
                    these
                        .filter(|(_, n)| name.as_ref().is_none_or(|w| w == n))
                        .map(|(id, n)| json!({ "id": id, "name": n }))
                        .collect()
                } else {
                    let these = self.files.iter().rev();
                    these
                        .filter(|f| name.as_ref().is_none_or(|w| *w == f.name))
                        .map(|f| json!({ "id": f.id, "name": f.name, "size": f.bytes.len().to_string() }))
                        .collect()
                };
                // Three to a page, so that there is more than one.
                let from: usize = query.get("pageToken").and_then(|t| t.parse().ok()).unwrap_or(0);
                let mut v = json!({ "files": all.iter().skip(from).take(3).collect::<Vec<_>>() });
                if from + 3 < all.len() {
                    v["nextPageToken"] = json!((from + 3).to_string());
                }
                say(200, &v)
            }
            ("POST", "drive/v3/files") if folder(body) => {
                let id = self.id();
                let name = body["name"].as_str().unwrap_or_default().to_owned();
                self.folders.push((id.clone(), name));
                say(200, &json!({ "id": id }))
            }
            ("POST", "upload/drive/v3/files") => {
                let into = body["parents"][0].as_str().unwrap_or_default();
                if !self.folders.iter().any(|(id, _)| id == into) {
                    return say(
                        404,
                        &json!({ "error": { "code": 404, "message": "File not found", "errors": [{ "reason": "notFound" }] } }),
                    );
                }
                assert_eq!(query["uploadType"], "resumable");
                let address = self.begin(body["name"].as_str().unwrap_or_default(), None);
                let mut r = say(200, &json!({}));
                r.headers_mut().insert("location", address.parse().unwrap());
                r
            }
            ("GET", one) if query.get("alt").is_some_and(|a| a == "media") => {
                let id = one.rsplit('/').next().unwrap_or_default();
                match self.files.iter().find(|f| f.id == id) {
                    Some(f) => Response::new(Body::from(f.bytes.clone())),
                    None => say(404, &json!({})),
                }
            }
            ("DELETE", one) => {
                let id = one.rsplit('/').next().unwrap_or_default().to_owned();
                self.files.retain(|f| f.id != id);
                say(204, &json!({}))
            }
            _ => say(
                404,
                &json!({ "error": { "message": format!("{method} {path}?") } }),
            ),
        }
    }

    fn microsoft(&mut self, method: &Method, path: &str, body: &Value) -> Response {
        const FOLDER: &str = "me/drive/special/approot";
        let Some(rest) = path.strip_prefix(FOLDER) else {
            // More than the app was allowed.
            return say(
                403,
                &json!({ "error": { "code": "accessDenied", "message": "Access denied" } }),
            );
        };
        let named = rest.strip_prefix(":/").map(|r| {
            let (name, what) = r.split_once(':').unwrap_or((r, ""));
            (name.to_owned(), what.to_owned())
        });
        match (method.as_str(), named) {
            ("GET", None) if rest.is_empty() => say(
                200,
                &json!({ "createdBy": { "user": { "displayName": "Nuwan Perera" } } }),
            ),
            ("GET", None) if rest == "/children" => {
                let files = self.files.iter();
                let all: Vec<Value> = files
                    .map(|f| json!({ "id": f.id, "name": f.name, "size": f.bytes.len(), "file": {} }))
                    .collect();
                say(200, &json!({ "value": all }))
            }
            ("POST", Some((name, what))) if what == "/createUploadSession" => {
                assert_eq!(body["item"]["@microsoft.graph.conflictBehavior"], "replace");
                let address = self.begin(&name, None);
                say(
                    200,
                    &json!({ "uploadUrl": address, "nextExpectedRanges": ["0-"] }),
                )
            }
            ("GET", Some((name, what))) if what == "/content" => {
                match self.files.iter().find(|f| f.name == name) {
                    Some(f) => {
                        let mut r = say(302, &json!({}));
                        let to = format!("{}/download/{}", self.url, f.id);
                        r.headers_mut().insert("location", to.parse().unwrap());
                        r
                    }
                    None => say(
                        404,
                        &json!({ "error": { "code": "itemNotFound", "message": "Item not found" } }),
                    ),
                }
            }
            ("DELETE", Some((name, _))) => {
                let before = self.files.len();
                self.files.retain(|f| f.name != name);
                say(if self.files.len() < before { 204 } else { 404 }, &json!({}))
            }
            _ => say(
                404,
                &json!({ "error": { "code": "itemNotFound", "message": path } }),
            ),
        }
    }

    /// `None`: the line is cut.
    fn upload(&mut self, id: &str, method: &Method, headers: &HeaderMap, body: &Bytes) -> Option<Response> {
        let google = self.of == Of::Google;
        assert!(
            !headers.contains_key("authorization"),
            "an upload's address takes no token"
        );
        let (step, of) = if google {
            (256 * 1024, "google")
        } else {
            (320 * 1024, "microsoft")
        };
        let Some(up) = self.uploads.get(id) else {
            return Some(say(
                404,
                &json!({ "error": { "code": "itemNotFound", "message": "gone" } }),
            ));
        };
        let so_far = up.there.len() as u64;
        let done = up.done;
        let range = headers
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        let asks = method == Method::GET || range.starts_with("bytes */");
        if asks {
            return Some(match (google, done) {
                (true, true) => say(200, &json!({ "id": id })),
                (false, true) => say(404, &json!({})),
                _ => Self::go_on(google, so_far),
            });
        }
        // "bytes 0-262143/2000000"
        let (part, all) = range.strip_prefix("bytes ")?.split_once('/')?;
        let (from, to) = part.split_once('-')?;
        let (from, to, all): (u64, u64, u64) = (from.parse().ok()?, to.parse().ok()?, all.parse().ok()?);
        assert_eq!(
            to + 1 - from,
            body.len() as u64,
            "{of}: the range is not what came"
        );
        let last = to + 1 == all;
        if !last && !(to + 1 - from).is_multiple_of(step) {
            return Some(say(
                400,
                &json!({ "error": { "code": "invalidRange", "message": "not a multiple" } }),
            ));
        }
        if from != so_far {
            return Some(say(
                416,
                &json!({ "error": { "code": "invalidRange", "message": "optimistic concurrency failure" } }),
            ));
        }
        if self.full(all as usize) {
            return Some(if google {
                say(
                    403,
                    &json!({ "error": { "code": 403, "message": "The user's Drive storage quota has been exceeded.", "errors": [{ "reason": "storageQuotaExceeded" }] } }),
                )
            } else {
                say(
                    507,
                    &json!({ "error": { "code": "quotaLimitReached", "message": "Insufficient space" } }),
                )
            });
        }
        let mut arrives = body.len() as u64;
        let mut is_cut = false;
        if let Some(left) = self.cut_after {
            if left < arrives {
                is_cut = true;
                self.cut_after = None;
                // Google keeps whole steps of a piece that was cut; Microsoft takes it whole or not.
                arrives = if google { left - left % step } else { 0 };
            } else {
                self.cut_after = Some(left - arrives);
            }
        }
        if let Some(left) = self.offline_after {
            self.offline_after = left.checked_sub(arrives).filter(|left| *left > 0);
            self.offline = self.offline_after.is_none();
        }
        let up = self.uploads.get_mut(id)?;
        up.all = Some(all);
        up.there
            .extend_from_slice(&body[..usize::try_from(arrives).ok()?]);
        if is_cut {
            return None;
        }
        if !last {
            let so_far = up.there.len() as u64;
            return Some(Self::go_on(google, so_far));
        }
        up.done = true;
        let (name, bytes) = (up.name.clone(), std::mem::take(&mut up.there));
        if !google {
            self.files.retain(|f| f.name != name);
        }
        let file = self.id();
        self.files.push(File {
            id: file.clone(),
            name,
            bytes,
        });
        Some(say(201, &json!({ "id": file })))
    }

    fn go_on(google: bool, so_far: u64) -> Response {
        if google {
            let mut r = say(308, &json!({}));
            if so_far > 0 {
                let range = format!("bytes=0-{}", so_far - 1);
                r.headers_mut().insert("range", range.parse().unwrap());
            }
            r
        } else {
            say(202, &json!({ "nextExpectedRanges": [format!("{so_far}-")] }))
        }
    }
}
