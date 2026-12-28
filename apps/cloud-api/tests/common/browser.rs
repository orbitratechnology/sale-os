//! Chromium, driven over its DevTools protocol (<https://chromedevtools.github.io/devtools-protocol>).

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const PATIENCE: Duration = Duration::from_secs(15);

pub struct Browser {
    process: Child,
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    last_id: u64,
    /// What went wrong on any page so far.
    pub problems: Vec<String>,
    _profile: tempfile::TempDir,
}

/// One page in a context of its own: nothing is remembered from another.
pub struct Page {
    name: String,
    session: String,
}

fn program() -> PathBuf {
    if let Some(named) = std::env::var_os("CHROMIUM") {
        return named.into();
    }
    let names = ["google-chrome", "chromium", "chromium-browser"];
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .flat_map(|dir| names.map(|n| dir.join(n)))
        .find(|p| p.is_file())
        .expect("no Chromium on the PATH: name one in CHROMIUM")
}

impl Browser {
    pub async fn launch() -> Self {
        let profile = tempfile::tempdir().unwrap();
        let mut process = Command::new(program())
            // The page is our own, and a container has no user namespaces for the sandbox.
            .args([
                "--headless=new",
                "--no-sandbox",
                "--no-first-run",
                "--accept-lang=en-US",
            ])
            .arg("--remote-debugging-port=0")
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = BufReader::new(process.stderr.take().unwrap()).lines();
        let address = said
            .by_ref()
            .map_while(Result::ok)
            .find_map(|l| l.strip_prefix("DevTools listening on ").map(str::to_owned))
            .expect("Chromium ended before it listened");
        // Read on, so that it never waits for someone to.
        std::thread::spawn(move || said.for_each(drop));
        let (socket, _) = connect_async(address).await.unwrap();
        Self {
            process,
            socket,
            last_id: 0,
            problems: Vec::new(),
            _profile: profile,
        }
    }

    async fn call(&mut self, page: Option<&Page>, method: &str, params: Value) -> Value {
        self.last_id += 1;
        let id = self.last_id;
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(page) = page {
            message["sessionId"] = page.session.clone().into();
        }
        self.socket
            .send(Message::text(message.to_string()))
            .await
            .unwrap();
        loop {
            let next = tokio::time::timeout(PATIENCE, self.socket.next());
            let text = next.await.unwrap_or_else(|_| panic!("{method}: no answer"));
            let Message::Text(text) = text.expect("Chromium is gone").unwrap() else {
                continue;
            };
            let mut said: Value = serde_json::from_str(&text).unwrap();
            if said["id"] == id {
                assert!(said.get("error").is_none(), "{method}: {}", said["error"]);
                return said["result"].take();
            }
            self.problems.extend(problem(&said));
        }
    }

    pub async fn open(&mut self, name: &str, width: u32, height: u32) -> Page {
        let context = self.call(None, "Target.createBrowserContext", json!({})).await;
        let target = json!({"url": "about:blank", "browserContextId": context["browserContextId"]});
        let target = self.call(None, "Target.createTarget", target).await;
        let attach = json!({"targetId": target["targetId"], "flatten": true});
        let attached = self.call(None, "Target.attachToTarget", attach).await;
        let page = Page {
            name: name.to_owned(),
            session: attached["sessionId"].as_str().unwrap().to_owned(),
        };
        for domain in ["Page", "Runtime", "Log", "Network", "DOM", "Accessibility"] {
            self.call(Some(&page), &format!("{domain}.enable"), json!({}))
                .await;
        }
        let size = json!({"width": width, "height": height, "deviceScaleFactor": 2, "mobile": false});
        self.call(Some(&page), "Emulation.setDeviceMetricsOverride", size)
            .await;
        page
    }

    pub async fn go(&mut self, page: &Page, url: &str) {
        let gone = self.call(Some(page), "Page.navigate", json!({"url": url})).await;
        assert!(gone.get("errorText").is_none(), "{url}: {}", gone["errorText"]);
    }

    /// The value of a JavaScript expression in the page.
    pub async fn value(&mut self, page: &Page, expression: &str) -> Value {
        let ask = json!({"expression": expression, "returnByValue": true});
        let mut answer = self.call(Some(page), "Runtime.evaluate", ask).await;
        assert!(answer.get("exceptionDetails").is_none(), "{expression}: {answer}");
        answer["result"]["value"].take()
    }

    pub async fn wait_for(&mut self, page: &Page, condition: &str) {
        let start = Instant::now();
        while self.value(page, condition).await != true {
            assert!(
                start.elapsed() < PATIENCE,
                "{}: still not {condition}\n{}",
                page.name,
                self.problems.join("\n")
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Types into the field at `index` of the page.
    pub async fn fill(&mut self, page: &Page, index: usize, text: &str) {
        let field = format!("document.querySelectorAll('input')[{index}]");
        self.wait_for(page, &format!("({field})?.checkVisibility() === true"))
            .await;
        self.value(page, &format!("{field}.focus()")).await;
        self.call(Some(page), "Input.insertText", json!({"text": text}))
            .await;
    }

    pub async fn enter(&mut self, page: &Page) {
        for (kind, text) in [("keyDown", "\r"), ("keyUp", "")] {
            let key = json!({"type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "text": text});
            self.call(Some(page), "Input.dispatchKeyEvent", key).await;
        }
    }

    /// Clicks the middle of what a screen reader calls `name`: a button or a tab.
    pub async fn click(&mut self, page: &Page, name: &str) {
        let start = Instant::now();
        let node = loop {
            if let Some(node) = self.find(page, name).await {
                break node;
            }
            assert!(start.elapsed() < PATIENCE, "{}: no button {name}", page.name);
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let node = json!({"backendNodeId": node});
        self.call(Some(page), "DOM.scrollIntoViewIfNeeded", node.clone())
            .await;
        let place = self.call(Some(page), "DOM.getBoxModel", node).await;
        let corner = |i: usize| place["model"]["content"][i].as_f64().unwrap();
        let (x, y) = ((corner(0) + corner(4)) / 2.0, (corner(1) + corner(5)) / 2.0);
        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            let mouse = json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1});
            self.call(Some(page), "Input.dispatchMouseEvent", mouse).await;
        }
    }

    async fn find(&mut self, page: &Page, name: &str) -> Option<Value> {
        let document = self
            .call(Some(page), "DOM.getDocument", json!({"depth": 0}))
            .await;
        for role in ["button", "tab"] {
            let ask = json!({"nodeId": document["root"]["nodeId"], "accessibleName": name, "role": role});
            let found = self.call(Some(page), "Accessibility.queryAXTree", ask).await;
            let nodes = found["nodes"].as_array().unwrap();
            if let Some(node) = nodes.iter().find(|n| n["ignored"] != true) {
                return Some(node["backendDOMNodeId"].clone());
            }
        }
        None
    }

    pub async fn shot(&mut self, page: &Page, folder: &Path, what: &str) {
        let picture = self.call(Some(page), "Page.captureScreenshot", json!({})).await;
        let bytes = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            picture["data"].as_str().unwrap(),
        );
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(format!("{}-{what}.png", page.name)), bytes.unwrap()).unwrap();
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// An error or warning in the console, one nobody caught, or an answer that is an error.
fn problem(event: &Value) -> Option<String> {
    let p = &event["params"];
    let bad = |level: &Value| level == "error" || level == "warning";
    match event["method"].as_str()? {
        "Runtime.consoleAPICalled" if bad(&p["type"]) => Some(p["args"].to_string()),
        "Runtime.exceptionThrown" => Some(p["exceptionDetails"].to_string()),
        "Log.entryAdded" if bad(&p["entry"]["level"]) => Some(p["entry"].to_string()),
        "Network.responseReceived" => {
            let r = &p["response"];
            (r["status"].as_i64()? >= 400).then(|| format!("{} {}", r["status"], r["url"]))
        }
        _ => None,
    }
}
