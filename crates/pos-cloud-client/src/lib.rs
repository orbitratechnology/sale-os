//! What an owner asks of the cloud (`contracts/openapi/pos-cloud.v1.yaml`): each function gives a
//! [`Call`], which whoever has a network sends, and which then reads the answer. Nothing here
//! opens a connection, so it is the same in a browser and on a desktop.
//!
//! Nothing here logs, and a password or a token is never in a `Debug` text.

mod answers;

pub use answers::{
    Account, BelowZero, BelowZeroItem, Business, Device, Product, ProductPage, SignedIn, Status, Variant,
};
pub use pos_sync::reports::{GroupBy, RegisterCompleteness, SalesReport, SalesReportRow};

use pos_domain::Secret;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::marker::PhantomData;
use uuid::Uuid;

/// The most products one page holds.
pub const PAGE_SIZE: u32 = 50;

/// One request, and how to read its answer.
#[must_use = "a call does nothing until it is sent"]
pub struct Call<T> {
    pub method: &'static str,
    /// From the cloud's root, with its query: `/v1/devices`.
    pub path: String,
    /// JSON.
    pub body: Option<Secret<String>>,
    answer: PhantomData<fn() -> T>,
}

/// Why the cloud did not do it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The email or the password is wrong.
    Credentials,
    EmailTaken,
    /// The token ran out: sign in again.
    SignedOut,
    /// Too many attempts; try again after this many seconds.
    TooMany(Option<u64>),
    /// Something typed is not right; the cloud's own words, in English.
    Invalid(String),
    /// Not there, or not this owner's.
    NotFound,
    /// The cloud failed, or said something this version does not know.
    Other(u16),
}

impl<T: DeserializeOwned> Call<T> {
    fn new(method: &'static str, path: String, body: Option<Value>) -> Self {
        Self {
            method,
            path,
            body: body.map(|b| Secret::new(b.to_string())),
            answer: PhantomData,
        }
    }

    /// What `status` and `body` say. `retry_after` is the header of that name.
    pub fn read(&self, status: u16, retry_after: Option<&str>, body: &[u8]) -> Result<T, Refusal> {
        if (200..300).contains(&status) {
            let body = if body.is_empty() { b"null" } else { body };
            return serde_json::from_slice(body).map_err(|_| Refusal::Other(status));
        }
        let problem: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let code = problem["code"].as_str().unwrap_or_default();
        Err(match (status, code) {
            (401, "AUTH_CREDENTIALS_INVALID") => Refusal::Credentials,
            (401, _) => Refusal::SignedOut,
            (404, _) => Refusal::NotFound,
            (409, "AUTH_EMAIL_TAKEN") => Refusal::EmailTaken,
            (422, _) => Refusal::Invalid(problem["detail"].as_str().unwrap_or_default().to_owned()),
            (429, _) => Refusal::TooMany(retry_after.and_then(|s| s.trim().parse().ok())),
            _ => Refusal::Other(status),
        })
    }
}

fn credentials(email: &str, password: &Secret<String>) -> Option<Value> {
    Some(json!({ "email": email.trim(), "password": password.expose() }))
}

/// Makes an account. It does not sign in.
pub fn sign_up(email: &str, password: &Secret<String>) -> Call<Account> {
    Call::new("POST", "/v1/auth/signup".into(), credentials(email, password))
}

pub fn sign_in(email: &str, password: &Secret<String>) -> Call<SignedIn> {
    Call::new("POST", "/v1/auth/login".into(), credentials(email, password))
}

/// The owner's businesses, those waiting to be deleted too.
pub fn businesses() -> Call<Vec<Business>> {
    Call::new("GET", "/v1/businesses".into(), None)
}

/// Every device ever linked to one of the owner's businesses.
pub fn devices() -> Call<Vec<Device>> {
    Call::new("GET", "/v1/devices".into(), None)
}

/// Cuts a device off at once.
pub fn disconnect(device: Uuid) -> Call<()> {
    Call::new("POST", format!("/v1/devices/{device}/revoke"), None)
}

/// Live sales of every register from one day to another, both included (`YYYY-MM-DD`).
pub fn sales(business: Uuid, from: &str, to: &str, by: GroupBy) -> Call<SalesReport> {
    let by = match by {
        GroupBy::Day => "day",
        GroupBy::Register => "register",
        GroupBy::Tender => "tender",
    };
    let (from, to) = (escaped(from), escaped(to));
    Call::new(
        "GET",
        format!("/v1/reports/sales?businessId={business}&from={from}&to={to}&groupBy={by}"),
        None,
    )
}

/// A page of products by name, from 1. `query`: part of a name or SKU, or a whole barcode.
pub fn products(business: Uuid, query: &str, page: u32) -> Call<ProductPage> {
    let query = escaped(query.trim());
    Call::new(
        "GET",
        format!("/v1/catalog/products?businessId={business}&query={query}&page={page}&pageSize={PAGE_SIZE}"),
        None,
    )
}

/// What the shop has less than nothing of.
pub fn below_zero(business: Uuid) -> Call<BelowZero> {
    Call::new("GET", format!("/v1/stock/below-zero?businessId={business}"), None)
}

/// Stops a business and asks for its data to be removed. `name` is its name, typed again.
pub fn delete_business(business: Uuid, name: &str) -> Call<Value> {
    Call::new(
        "POST",
        format!("/v1/businesses/{business}/deletion"),
        Some(json!({ "confirmName": name.trim() })),
    )
}

pub fn keep_business(business: Uuid) -> Call<()> {
    Call::new("DELETE", format!("/v1/businesses/{business}/deletion"), None)
}

/// As a value in a query (RFC 3986): everything but the unreserved characters is escaped.
fn escaped(text: &str) -> String {
    use std::fmt::Write;
    text.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            // Writing to a string does not fail.
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contract() -> Value {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../contracts/openapi/pos-cloud.v1.yaml"
        );
        serde_yaml_ng::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
    }

    fn secret() -> Secret<String> {
        Secret::new("correct horse battery".into())
    }

    /// The contract's own example of an answer, read by the call it answers.
    fn example<T: DeserializeOwned>(call: &Call<T>, path: &str, status: &str) -> T {
        let spec = contract();
        let method = call.method.to_lowercase();
        let example =
            &spec["paths"][path][&method]["responses"][status]["content"]["application/json"]["example"];
        assert!(!example.is_null(), "{method} {path} has an example");
        match call.read(status.parse().unwrap(), None, example.to_string().as_bytes()) {
            Ok(answer) => answer,
            Err(e) => panic!("{method} {path}: {e:?}"),
        }
    }

    #[test]
    fn answers_read_as_the_contract_writes_them() {
        let id = Uuid::nil();
        let signed_in = example(&sign_in("a@example.com", &secret()), "/v1/auth/login", "200");
        assert!(signed_in.user_access_token.expose().starts_with("eyJ") && signed_in.expires_in == 900);
        let shops = example(&businesses(), "/v1/businesses", "200");
        assert_eq!(
            (shops[0].name.as_str(), shops[0].status),
            ("Harbour Café", Status::Active)
        );
        let report = example(
            &sales(id, "2026-11-01", "2026-11-30", GroupBy::Day),
            "/v1/reports/sales",
            "200",
        );
        assert!(!report.rows.is_empty());
        let below = example(&below_zero(id), "/v1/stock/below-zero", "200");
        assert_eq!(
            (below.items[0].name().as_str(), below.items[0].on_hand_milli),
            ("T-shirt Red / M", -2_000)
        );
        example(
            &delete_business(id, "Harbour Café"),
            "/v1/businesses/{businessId}/deletion",
            "202",
        );
    }

    #[test]
    fn every_call_is_in_the_contract() {
        let (id, spec) = (Uuid::from_u128(7), contract());
        let asks: Vec<(&str, String)> = vec![
            {
                let c = sign_up("a@example.com", &secret());
                (c.method, c.path)
            },
            {
                let c = sign_in("a@example.com", &secret());
                (c.method, c.path)
            },
            {
                let c = businesses();
                (c.method, c.path)
            },
            {
                let c = devices();
                (c.method, c.path)
            },
            {
                let c = disconnect(id);
                (c.method, c.path)
            },
            {
                let c = sales(id, "2026-11-01", "2026-11-30", GroupBy::Tender);
                (c.method, c.path)
            },
            {
                let c = products(id, "tea", 1);
                (c.method, c.path)
            },
            {
                let c = below_zero(id);
                (c.method, c.path)
            },
            {
                let c = delete_business(id, "Shop");
                (c.method, c.path)
            },
            {
                let c = keep_business(id);
                (c.method, c.path)
            },
        ];
        for (method, path) in asks {
            let (route, query) = path.split_once('?').unwrap_or((&path, ""));
            let named = ["{businessId}", "{deviceId}"]
                .into_iter()
                .map(|n| route.replace(&id.to_string(), n))
                .find(|r| spec["paths"][r.as_str()].is_object())
                .unwrap_or_else(|| panic!("{route} is not in the contract"));
            let operation = &spec["paths"][&named][method.to_lowercase()];
            assert!(operation.is_object(), "{method} {named}");
            for part in query.split('&').filter(|q| !q.is_empty()) {
                let name = part.split('=').next().unwrap();
                let known = operation["parameters"]
                    .as_array()
                    .is_some_and(|all| all.iter().any(|p| p["name"] == name));
                assert!(known, "{method} {named} takes no {name}");
            }
        }
    }

    #[test]
    fn refusals_say_what_to_do_next() {
        let call = businesses();
        let read = |status, after, body: &str| call.read(status, after, body.as_bytes()).err().unwrap();
        assert_eq!(
            read(401, None, r#"{"code":"AUTH_CREDENTIALS_INVALID"}"#),
            Refusal::Credentials
        );
        assert_eq!(read(401, None, r#"{"code":"AUTH_REQUIRED"}"#), Refusal::SignedOut);
        assert_eq!(
            read(409, None, r#"{"code":"AUTH_EMAIL_TAKEN"}"#),
            Refusal::EmailTaken
        );
        assert_eq!(read(429, Some("60"), "{}"), Refusal::TooMany(Some(60)));
        assert_eq!(
            read(422, None, r#"{"detail":"name: required"}"#),
            Refusal::Invalid("name: required".into())
        );
        // A proxy's own page.
        assert_eq!(read(502, None, "<html>"), Refusal::Other(502));
        assert_eq!(read(200, None, "<html>"), Refusal::Other(200));
    }

    #[test]
    fn what_is_typed_cannot_change_the_request() {
        let path = products(Uuid::nil(), " tea & milk?page=9#ශ්‍රී ", 2).path;
        assert!(path.contains("query=tea%20%26%20milk%3Fpage%3D9%23%E0"), "{path}");
        assert_eq!(path.matches('&').count(), 3);
    }

    #[test]
    fn a_password_is_in_no_debug_text() {
        let call = sign_in("a@example.com", &secret());
        assert!(!format!("{:?}", call.body).contains("correct horse"));
    }
}
