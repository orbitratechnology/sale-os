//! `contracts/openapi/pos-cloud.v1.yaml` as something to hold an answer to.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use cloud_api::local::Cloud;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use tower::ServiceExt;
use uuid::Uuid;

pub struct Contract {
    pub spec: Value,
    /// By the pointer of the schema: making one takes far longer than using it.
    validators: RefCell<HashMap<String, Rc<jsonschema::Validator>>>,
}

/// What is sent and answered as it is, and not as JSON.
pub const BYTES: &str = "application/octet-stream";

pub struct Answer {
    pub status: StatusCode,
    content_type: Option<String>,
    pub body: String,
}

/// A JSON pointer segment (`/` and `~` escaped).
fn seg(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

/// Sends `request` from a client address of its own, so that the sign-in limits never interfere.
pub async fn send(s: &Cloud, mut request: Request<Body>) -> Answer {
    let id = Uuid::now_v7();
    let [.., a, b] = *id.as_bytes();
    let from = format!("10.99.{a}.{b}").parse().unwrap();
    request.headers_mut().insert("x-forwarded-for", from);
    let res = s.router().oneshot(request).await.unwrap();
    let status = res.status();
    let content_type = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or("").trim().to_owned());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    Answer {
        status,
        content_type,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

impl Contract {
    pub fn load() -> Self {
        let text = include_str!("../../../../contracts/openapi/pos-cloud.v1.yaml");
        Self {
            spec: serde_yaml_ng::from_str(text).expect("the contract is YAML"),
            validators: RefCell::default(),
        }
    }

    /// Every operation, as "METHOD /path".
    pub fn operations(&self) -> Vec<String> {
        let paths = self.spec["paths"].as_object().unwrap().iter();
        paths
            .flat_map(|(path, item)| item.as_object().unwrap().keys().map(move |m| (m, path)))
            .filter(|(m, _)| ["get", "post", "put", "patch", "delete"].contains(&m.as_str()))
            .map(|(m, path)| format!("{} {path}", m.to_uppercase()))
            .collect()
    }

    pub fn pointer(op: &str) -> String {
        let (method, path) = op.split_once(' ').unwrap();
        format!("/paths/{}/{}", seg(path), method.to_lowercase())
    }

    pub fn operation(&self, op: &str) -> &Value {
        self.spec
            .pointer(&Self::pointer(op))
            .unwrap_or_else(|| panic!("{op} is not in the contract"))
    }

    pub fn secured(&self, op: &str) -> bool {
        let security = self.operation(op)["security"].as_array();
        !security.is_some_and(Vec::is_empty)
    }

    /// A check of the schema at `pointer`. Its `$ref`s are looked up in the contract.
    pub fn validator(&self, pointer: &str) -> Rc<jsonschema::Validator> {
        if let Some(v) = self.validators.borrow().get(pointer) {
            return v.clone();
        }
        let schema = self.spec.pointer(pointer).cloned();
        let root = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "components": self.spec["components"],
            // Under a plain name: a path would need escaping in a `$ref`.
            "$defs": { "it": schema.unwrap_or(Value::Bool(true)) },
            "$ref": "#/$defs/it",
        });
        let v = jsonschema::options()
            .should_validate_formats(true)
            .build(&root)
            .expect("the schema compiles");
        let v = Rc::new(v);
        self.validators.borrow_mut().insert(pointer.to_owned(), v.clone());
        v
    }

    /// The kind of body the operation takes, if it takes one.
    pub fn takes(&self, op: &str) -> Option<&str> {
        let content = self.operation(op)["requestBody"]["content"].as_object()?;
        content.keys().next().map(String::as_str)
    }

    /// What the contract has against `body` in a request.
    pub fn objection(&self, op: &str, body: &Value) -> Option<String> {
        let at = Self::pointer(op) + "/requestBody/content/application~1json/schema";
        let validator = self.validator(&at);
        let e = validator.iter_errors(body).next()?;
        Some(
            format!("{e} at {}", e.instance_path())
                .chars()
                .take(300)
                .collect(),
        )
    }

    /// A check of the bodies of one declared answer.
    pub fn response(&self, op: &str, status: &str, content_type: &str) -> Rc<jsonschema::Validator> {
        let op = Self::pointer(op);
        self.validator(&format!(
            "{op}/responses/{status}/content/{}/schema",
            seg(content_type)
        ))
    }

    /// What is wrong with an answer of `op`: nothing when its status is declared (or is an error
    /// that `default` covers), with the declared content type and a body of that schema.
    pub fn faults(&self, op: &str, res: &Answer) -> Vec<String> {
        let code = res.status.as_u16().to_string();
        let responses = &self.operation(op)["responses"];
        let (key, declared) = match (responses.get(&code), responses.get("default")) {
            (Some(d), _) => (code.as_str(), d),
            // An undeclared success is a gap in the contract.
            (None, Some(d)) if !res.status.is_success() => ("default", d),
            _ => return vec![format!("status {code} is not declared")],
        };
        let Some(content) = declared.get("content").and_then(Value::as_object) else {
            let silent = res.body.is_empty();
            return if silent {
                vec![]
            } else {
                vec![format!("{key}: declares no body, got {:?}", res.body)]
            };
        };
        let Some(ct) = res.content_type.as_deref().filter(|ct| content.contains_key(*ct)) else {
            return vec![format!(
                "{key}: content type {:?} is not declared",
                res.content_type
            )];
        };
        if ct == BYTES {
            return vec![];
        }
        let Ok(body) = serde_json::from_str(&res.body) else {
            return vec![format!("{key}: the body is not JSON: {}", res.body)];
        };
        self.response(op, key, ct)
            .iter_errors(&body)
            .map(|e| format!("{key}: {e} at {}", e.instance_path()))
            .collect()
    }
}
