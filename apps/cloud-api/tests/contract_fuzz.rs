//! E16-T06: requests nobody thought of. For every operation of the contract, requests are made up
//! from its schemas, some of them allowed and some broken in one place, and each answer must be
//! one the contract declares: never a server error, and never a success for a broken request.
//!
//! The same seed makes the same requests, apart from the new shop each operation works on.
//! `CONTRACT_CASES` and `CONTRACT_SEED` ask for more, or others; `--nocapture` shows what came
//! back.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use cloud_api::local::Cloud;
use common::contract::{BYTES, Contract, send};
use common::{Tenant, end_of_day, fact_appliers, new_backup, product_payload, sha256, state_with, tenant};
use futures_util::future::join_all;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

/// SplitMix64.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From 0 up to `n`, which is never reached.
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).unwrap()).unwrap()
    }

    fn percent(&mut self, chance: usize) -> bool {
        self.below(100) < chance
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }
}

const TEXTS: [&str; 12] = [
    "",
    " ",
    "\0",
    "Harbour Café",
    "ශ්‍රී ලංකා 🏪",
    "'; DROP TABLE accounts; --",
    "%_\\",
    "\r\n\t",
    "\u{202e}\u{feff}\u{ffff}",
    "null",
    "-0",
    "../../etc/passwd",
];

const NUMBERS: [i64; 8] = [0, 1, -1, 7, 1 << 31, 1 << 53, i64::MAX, i64::MIN];

fn text(d: &mut Dice) -> String {
    match d.below(10) {
        0 => "x".repeat(d.below(5_000)),
        1..=5 => (*d.pick(&TEXTS)).to_owned(),
        _ => (0..d.below(20))
            .map(|_| *d.pick(&['a', 'Z', '0', ' ', '-', 'é', '漢']))
            .collect(),
    }
}

fn anything(d: &mut Dice, depth: usize) -> Value {
    match d.below(if depth == 0 { 5 } else { 7 }) {
        0 => Value::Null,
        1 => d.percent(50).into(),
        2 => (*d.pick(&NUMBERS)).into(),
        3 => 0.5.into(),
        4 => text(d).into(),
        5 => (0..d.below(4)).map(|_| anything(d, depth - 1)).collect(),
        _ => Value::Object(
            (0..d.below(4))
                .map(|_| (text(d), anything(d, depth - 1)))
                .collect(),
        ),
    }
}

struct Maker<'a> {
    contract: &'a Contract,
    shop: &'a Tenant,
    d: Dice,
}

impl Maker<'_> {
    /// A value the schema allows, or nearly always: `Contract::allows` has the last word.
    fn made(&mut self, schema: &Value, name: &str) -> Value {
        if let Some(at) = schema["$ref"].as_str() {
            let contract = self.contract;
            return self.made(contract.spec.pointer(&at[1..]).unwrap(), name);
        }
        if let Some(all) = schema["enum"].as_array() {
            return self.d.pick(all).clone();
        }
        let kinds = match &schema["type"] {
            Value::Array(kinds) => kinds.clone(),
            kind => vec![kind.clone()],
        };
        let d = &mut self.d;
        let kind = d.pick(&kinds).as_str().map(str::to_owned);
        match kind.as_deref() {
            Some("object") => {
                let mut out = Map::new();
                let required = schema["required"].as_array().cloned().unwrap_or_default();
                for (key, part) in schema["properties"].as_object().into_iter().flatten() {
                    if required.iter().any(|r| r == key) || self.d.percent(60) {
                        out.insert(key.clone(), self.made(part, key));
                    }
                }
                // An object that says nothing about its inside takes anything.
                if schema.get("properties").is_none() {
                    out.insert("any".into(), anything(&mut self.d, 3));
                }
                out.into()
            }
            Some("array") => (0..self.d.below(4))
                .map(|_| self.made(&schema["items"], name))
                .collect(),
            Some("integer") => {
                let least = schema["minimum"].as_i64().unwrap_or(i64::MIN);
                let most = schema["maximum"].as_i64().unwrap_or(i64::MAX);
                (*d.pick(&NUMBERS)).clamp(least, most).into()
            }
            Some("number") => 0.5.into(),
            Some("boolean") => d.percent(50).into(),
            Some("null") => Value::Null,
            Some("string") => self.string(schema, name).into(),
            other => panic!("{name}: a schema of type {other:?}"),
        }
    }

    fn string(&mut self, schema: &Value, name: &str) -> String {
        let d = &mut self.d;
        // What is there makes a request go further than what is not.
        let known = match name {
            "businessId" => Some(self.shop.business),
            "registerId" => Some(self.shop.register),
            "locationId" => Some(self.shop.location),
            _ => None,
        };
        if let Some(id) = known.filter(|_| d.percent(80)) {
            return id.to_string();
        }
        match (schema["format"].as_str(), schema["pattern"].as_str()) {
            (Some("uuid"), _) => Uuid::now_v7().to_string(),
            (Some("date"), _) => format!("2026-0{}-{}", 1 + d.below(9), 10 + d.below(18)),
            (Some("date-time"), _) => format!("2026-02-0{}T10:00:00Z", 1 + d.below(9)),
            (Some("email"), _) => format!("fuzz-{}@example.com", Uuid::now_v7().simple()),
            (Some(other), _) => panic!("{name}: say how to make a {other}"),
            (_, Some("^[A-Z]{2}$")) => (*d.pick(&["LK", "GB", "ZZ"])).into(),
            (_, Some("^[A-Z]{3}$")) => (*d.pick(&["LKR", "GBP", "ZZZ"])).into(),
            (_, Some("^[A-Z0-9]{1,6}$")) => format!("R{}", d.below(100_000)),
            (_, Some("^[0-9a-f]{64}$")) => sha256(text(d).as_bytes()),
            (_, Some("^v1:[0-9]+$")) => format!("v1:{}", d.pick(&["0", "7", "99999999999999999999999"])),
            (_, Some(other)) => panic!("{name}: say how to make {other}"),
            _ => {
                let bound = |of: &str, or| schema[of].as_u64().map_or(or, |n| usize::try_from(n).unwrap());
                let (least, most) = (bound("minLength", 0), bound("maxLength", usize::MAX));
                let mut made: String = text(d).chars().take(most).collect();
                while made.chars().count() < least {
                    made.push('p');
                }
                made
            }
        }
    }

    /// A whole request body that the server takes, where chance alone would never make one.
    fn sound(&mut self, op: &str) -> Option<Value> {
        let shop = self.shop;
        match op {
            "POST /v1/businesses" => Some(json!({
                "businessId": Uuid::now_v7(), "name": text(&mut self.d), "countryCode": "LK",
                "timezone": "Asia/Colombo", "currencyCode": "LKR", "currencyExponent": 2,
                "pricesIncludeTax": true,
            })),
            "POST /v1/sync/events" => Some(json!({"registerId": shop.register, "events": end_of_day(shop)})),
            "POST /v1/catalog/products" => Some(json!({
                "businessId": shop.business, "expectedVersion": 0,
                "product": product_payload(Uuid::now_v7(), Uuid::now_v7(), 0, &text(&mut self.d), None, None, false),
            })),
            "POST /v1/backups" => {
                let file = "a till ".repeat(1 + self.d.below(2_000));
                Some(new_backup(file.as_bytes(), "2026-02-01T10:00:00Z"))
            }
            _ => None,
        }
    }

    /// Changes one place somewhere inside `v`.
    fn damage(&mut self, v: &mut Value) {
        let deeper = self.d.percent(75);
        match v {
            Value::Object(o) if deeper && !o.is_empty() => {
                let key = o.keys().nth(self.d.below(o.len())).unwrap().clone();
                match self.d.below(6) {
                    0 => _ = o.remove(&key),
                    1 => _ = o.insert(text(&mut self.d), anything(&mut self.d, 1)),
                    _ => self.damage(&mut o[&key]),
                }
            }
            Value::Array(a) if deeper && !a.is_empty() => {
                let i = self.d.below(a.len());
                if self.d.percent(15) {
                    a.push(a[i].clone());
                } else {
                    self.damage(&mut a[i]);
                }
            }
            Value::String(s) if deeper => *s += &text(&mut self.d),
            _ => *v = anything(&mut self.d, 2),
        }
    }

    fn body(&mut self, op: &str) -> Value {
        let schema =
            self.contract.operation(op)["requestBody"]["content"]["application/json"]["schema"].clone();
        let sound = if self.d.percent(60) { self.sound(op) } else { None };
        let mut body = sound.unwrap_or_else(|| self.made(&schema, ""));
        if self.d.percent(60) {
            self.damage(&mut body);
        }
        body
    }

    /// The address with its parameters, and what the contract has against them.
    fn address(&mut self, op: &str) -> (String, Option<String>) {
        let contract = self.contract;
        let mut path = op.split_once(' ').unwrap().1.to_owned();
        let (mut query, mut objection) = (Vec::new(), None);
        for (i, p) in contract.operation(op)["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let (name, schema) = (p["name"].as_str().unwrap(), &p["schema"]);
            let in_path = p["in"] == "path";
            let required = p["required"] == true;
            if !in_path && self.d.percent(if required { 5 } else { 50 }) {
                if required {
                    objection = Some(format!("{name} is missing"));
                }
                continue;
            }
            let value = if self.d.percent(25) {
                text(&mut self.d)
            } else {
                match self.made(schema, name) {
                    Value::String(s) => s,
                    other => other.to_string(),
                }
            };
            // Read as the type asks for, a parameter is a number or a text.
            let read = match value.parse::<i64>() {
                Ok(n) if schema["type"] == "integer" => n.into(),
                _ => Value::from(value.clone()),
            };
            let at = format!("{}/parameters/{i}/schema", Contract::pointer(op));
            if !contract.validator(&at).is_valid(&read) {
                objection = Some(format!("{name} is {value:?}"));
            }
            let value: String = value.bytes().map(|b| format!("%{b:02X}")).collect();
            if in_path {
                // An empty part is another address.
                let value = if value.is_empty() { "%20".to_owned() } else { value };
                path = path.replace(&format!("{{{name}}}"), &value);
            } else {
                query.push(format!("{name}={value}"));
            }
        }
        if self.d.percent(5) {
            query.push("%FF%00=%C3%28".into());
        }
        let query = query.join("&");
        (
            if query.is_empty() {
                path
            } else {
                format!("{path}?{query}")
            },
            objection,
        )
    }
}

fn number(name: &str, or: u64) -> u64 {
    std::env::var(name).map_or(or, |v| v.parse().unwrap_or_else(|_| panic!("{name} is a number")))
}

fn token<'a>(contract: &Contract, op: &str, shop: &'a Tenant) -> Option<&'a str> {
    let asks = |who: &str| {
        let all = contract.operation(op)["security"].as_array();
        all.is_some_and(|s| s.iter().any(|x| x.get(who).is_some()))
    };
    match (asks("userToken"), asks("deviceToken")) {
        (true, _) => Some(&shop.user_token),
        (_, true) => Some(&shop.device_token),
        _ => None,
    }
}

/// What came of one operation: its faults, and how often it gave each status.
async fn fuzz(s: &Cloud, contract: &Contract, op: &str, seed: u64) -> (Vec<String>, BTreeMap<u16, usize>) {
    let shop = tenant(s, "Fuzz").await;
    let (method, _) = op.split_once(' ').unwrap();
    let mut maker = Maker {
        contract,
        shop: &shop,
        d: Dice(seed),
    };
    let takes = contract.takes(op);
    let (mut faults, mut seen) = (Vec::new(), BTreeMap::new());
    for case in 0..number("CONTRACT_CASES", 150) {
        let (uri, objection) = maker.address(op);
        let body = takes.map(|kind| match kind {
            BYTES => text(&mut maker.d).into(),
            _ => maker.body(op),
        });
        let objection = objection.or_else(|| contract.objection(op, body.as_ref()?));
        let mut request = Request::builder().method(method).uri(&uri);
        if let Some(token) = token(contract, op, &shop) {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(kind) = takes {
            request = request.header(header::CONTENT_TYPE, kind);
        }
        let sent = body.map(|b| b.to_string()).unwrap_or_default();
        let answer = send(s, request.body(sent.clone().into()).unwrap()).await;
        *seen.entry(answer.status.as_u16()).or_default() += 1;
        let mut wrong = contract.faults(op, &answer);
        if answer.status.is_server_error() {
            wrong.push(format!("a server error: {}", answer.body));
        }
        // The till sends an event again until it is taken or refused.
        if answer.body.contains("\"status\":\"transient\"") {
            wrong.push(format!("an event that is never settled: {}", answer.body));
        }
        // A push settles each of its events by itself.
        let settled = |how: &str| answer.body.contains(&format!("\"status\":\"{how}\""));
        let refused = answer.status.is_client_error() || settled("rejected") || settled("out_of_order");
        if let Some(why) = objection.filter(|_| !refused) {
            wrong.push(format!("{} though the contract objects: {why}", answer.status));
        }
        let what: String = sent.chars().take(600).collect();
        faults.extend(
            wrong
                .iter()
                .map(|w| format!("{op} #{case}: {w}\n    {uri} {what}")),
        );
    }
    (faults, seen)
}

#[tokio::test]
async fn made_up_requests_get_declared_answers() {
    let s = state_with(fact_appliers());
    let contract = Contract::load();
    let seed = number("CONTRACT_SEED", 16);
    let mut faults = Vec::new();
    let ops = contract.operations();
    let runs = join_all(ops.iter().map(|op| fuzz(&s, &contract, op, seed))).await;
    for (op, (wrong, seen)) in ops.iter().zip(runs) {
        println!("{op}: {seen:?}");
        faults.extend(wrong);
        // Not just the front door: some of what is made up has to be good enough to be done.
        let done = seen.keys().any(|code| (200..300).contains(code));
        let by_chance = [
            "/v1/auth/login",
            "/v1/auth/device/refresh",
            "/deletion",
            "/revoke",
            "/pieces/{n}",
        ];
        if !done && !by_chance.iter().any(|p| op.ends_with(p)) {
            faults.push(format!("{op} never succeeded"));
        }
    }
    let shown = faults.iter().take(20).cloned().collect::<Vec<_>>().join("\n");
    assert!(faults.is_empty(), "{} faults, the first:\n{shown}", faults.len());
}

/// Bodies that are not JSON, or not what they say; and tokens that are none.
#[tokio::test]
async fn what_is_not_a_request_is_refused_as_a_problem() {
    let s = state_with(fact_appliers());
    let contract = Contract::load();
    let shop = tenant(&s, "Fuzz").await;
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let json = "application/json";
    let bodies: [(&str, &[u8]); 9] = [
        (json, b""),
        (json, b"{"),
        (json, b"[]"),
        (json, b"null"),
        (json, b"\xff\xfe\x00"),
        (json, b"{\"email\": \"\xc3\x28\"}"),
        (json, deep.as_bytes()),
        ("text/plain", b"{}"),
        ("application/json; charset=utf-7", b"+AHsAfQ-"),
    ];
    let mut faults = Vec::new();
    let mut check = |op: &str, what: &str, answer: common::contract::Answer, right: bool| {
        if !right {
            faults.push(format!("{op} with {what}: {} {}", answer.status, answer.body));
        }
        faults.extend(
            contract
                .faults(op, &answer)
                .iter()
                .map(|f| format!("{op} with {what}: {f}")),
        );
    };
    for op in contract.operations() {
        let (method, path) = op.split_once(' ').unwrap();
        let id = Uuid::now_v7().to_string();
        let uri = path
            .replace("{deviceId}", &id)
            .replace("{businessId}", &id)
            .replace("{backupId}", &sha256(b""))
            .replace("{n}", "0");
        let request = || Request::builder().method(method).uri(&uri);
        if contract.operation(&op).get("requestBody").is_some() {
            for (kind, bytes) in bodies {
                let mut r = request().header(header::CONTENT_TYPE, kind);
                if let Some(token) = token(&contract, &op, &shop) {
                    r = r.header(header::AUTHORIZATION, format!("Bearer {token}"));
                }
                let answer = send(&s, r.body(Body::from(bytes.to_vec())).unwrap()).await;
                let what = String::from_utf8_lossy(&bytes[..bytes.len().min(20)]).into_owned();
                let right = answer.status.is_client_error();
                check(&op, &format!("{kind} {what:?}"), answer, right);
            }
        }
        if contract.secured(&op) {
            let forged = format!("Bearer {}x", shop.user_token);
            for token in [
                "Bearer",
                "Bearer ",
                "Basic YTpi",
                "Bearer a.b.c",
                "Bearer \u{e9}",
                &forged,
            ] {
                let token = header::HeaderValue::from_bytes(token.as_bytes()).unwrap();
                let r = request().header(header::AUTHORIZATION, token);
                let answer = send(&s, r.body(Body::empty()).unwrap()).await;
                let right = answer.status == StatusCode::UNAUTHORIZED;
                check(&op, "a token that is none", answer, right);
            }
        }
    }
    // A method an address does not have.
    for path in contract.spec["paths"].as_object().unwrap().keys() {
        let r = Request::builder()
            .method("PATCH")
            .uri(path.replace(['{', '}'], ""));
        let answer = send(&s, r.body(Body::empty()).unwrap()).await;
        assert_eq!(answer.status, StatusCode::METHOD_NOT_ALLOWED, "PATCH {path}");
    }
    assert!(
        faults.is_empty(),
        "{} faults:\n{}",
        faults.len(),
        faults.join("\n")
    );
}
