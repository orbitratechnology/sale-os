//! E00-T05 / E16-T06: real responses must match `contracts/openapi/pos-cloud.v1.yaml`.
//! OpenAPI 3.1 component schemas are JSON Schema 2020-12, so they are validated directly.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use cloud_api::{AppState, Config, router};
use common::assert_matches_spec;
use common::contract::Contract;
use http_body_util::BodyExt;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tower::ServiceExt;

async fn get(state: AppState, uri: &str) -> (StatusCode, Value) {
    let res = router(state)
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn state(config: Config) -> AppState {
    AppState::new(config, None)
}

#[tokio::test]
async fn health_matches_schema_when_up_and_degraded() {
    let (status, body) = get(state(Config::for_tests()), "/v1/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_matches_spec("HealthResponse", &body);

    let mut cfg = Config::for_tests();
    cfg.database_url = Some("postgres://nobody@127.0.0.1:1/none".into());
    let db = Some(pos_cloud_db::connect_lazy(cfg.database_url.as_deref().unwrap()).unwrap());
    let (status, body) = get(AppState::new(cfg, db), "/v1/health").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_matches_spec("HealthResponse", &body);
}

#[tokio::test]
async fn version_policy_matches_schema_with_and_without_update_url() {
    let (_, body) = get(state(Config::for_tests()), "/v1/version-policy").await;
    assert_matches_spec("VersionPolicy", &body);
    let mut cfg = Config::for_tests();
    cfg.update_url = Some("https://updates.sale-os.example/stable".into());
    let (_, body) = get(state(cfg), "/v1/version-policy").await;
    assert_matches_spec("VersionPolicy", &body);
    assert_eq!(body["updateUrl"], "https://updates.sale-os.example/stable");
}

#[tokio::test]
async fn error_bodies_match_the_problem_schema() {
    let req = Request::post("/v1/_debug/money-add")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"aMinor":"1","bMinor":"1","currency":"usd"}"#))
        .unwrap();
    let res = router(state(Config::for_tests())).oneshot(req).await.unwrap();
    let body: Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_matches_spec("Problem", &body);
}

#[tokio::test]
async fn every_documented_get_path_is_served() {
    let spec = Contract::load().spec;
    let paths = spec["paths"].as_object().expect("paths");
    assert!(!paths.is_empty());
    for (path, ops) in paths {
        if ops.get("get").is_some() {
            let (status, _) = get(state(Config::for_tests()), path).await;
            assert_ne!(
                status,
                StatusCode::NOT_FOUND,
                "{path} is documented but not served"
            );
        }
    }
}

#[test]
fn error_code_enum_equals_the_domain_catalogue() {
    let spec = Contract::load().spec;
    let documented: Vec<String> = spec["components"]["schemas"]["ErrorCode"]["enum"]
        .as_array()
        .expect("enum")
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let domain: Vec<String> = pos_domain::ErrorCode::all()
        .map(|c| c.as_str().to_owned())
        .collect();
    assert_eq!(
        documented, domain,
        "update contracts/openapi ErrorCode enum to match pos_domain::ErrorCode"
    );
}

/// Everything that is said about `key`, anywhere in `v`.
fn values_of<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(o) => {
            out.extend(o.get(key));
            o.values().for_each(|v| values_of(v, key, out));
        }
        Value::Array(a) => a.iter().for_each(|v| values_of(v, key, out)),
        _ => {}
    }
}

/// What a generated client would trip over.
#[test]
fn the_contract_is_whole() {
    let contract = Contract::load();
    let spec = &contract.spec;
    let mut faults = Vec::new();

    let mut refs = Vec::new();
    values_of(spec, "$ref", &mut refs);
    let refs: BTreeSet<_> = refs.into_iter().filter_map(Value::as_str).collect();
    for r in &refs {
        if r.strip_prefix('#').and_then(|p| spec.pointer(p)).is_none() {
            faults.push(format!("{r} leads nowhere"));
        }
    }
    for (kind, parts) in spec["components"].as_object().unwrap() {
        for name in parts.as_object().unwrap().keys() {
            // Security schemes are used by name, below.
            if kind != "securitySchemes" && !refs.contains(format!("#/components/{kind}/{name}").as_str()) {
                faults.push(format!("the {kind} component {name} is never used"));
            }
        }
    }

    let names = |v: &Value| -> BTreeSet<String> {
        let all = v.as_array().into_iter().flatten();
        all.map(|t| t["name"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let tags = names(&spec["tags"]);
    let (mut ids, mut used, mut schemes) = (BTreeMap::new(), BTreeSet::new(), BTreeSet::new());
    for op in contract.operations() {
        let it = contract.operation(&op);
        match it["operationId"].as_str() {
            Some(id) => _ = ids.entry(id).and_modify(|n| *n += 1).or_insert(1),
            None => faults.push(format!("{op} has no operationId")),
        }
        let own: Vec<_> = it["tags"].as_array().into_iter().flatten().collect();
        if own.is_empty() {
            faults.push(format!("{op} has no tag"));
        }
        used.extend(own.iter().map(|t| t.as_str().unwrap().to_owned()));
        for s in it["security"].as_array().into_iter().flatten() {
            schemes.extend(s.as_object().unwrap().keys().cloned());
        }
        let parts = op.split(['{', '}']).skip(1).step_by(2);
        let in_path = |p: &&Value| p["in"] == "path";
        let mut declared: Vec<_> = it["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(in_path)
            .collect();
        for part in parts {
            let found = declared
                .iter()
                .position(|p| p["name"] == part && p["required"] == true);
            match found {
                Some(i) => _ = declared.remove(i),
                None => faults.push(format!("{op} does not declare {{{part}}}")),
            }
        }
        for extra in declared {
            faults.push(format!("{op} declares {} but has no such part", extra["name"]));
        }
    }
    for (id, n) in ids.iter().filter(|(_, n)| **n > 1) {
        faults.push(format!("{n} operations are called {id}"));
    }
    for tag in tags.symmetric_difference(&used) {
        faults.push(format!("the tag {tag} is not both declared and used"));
    }
    let known: BTreeSet<_> = spec["components"]["securitySchemes"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    for scheme in known.symmetric_difference(&schemes) {
        faults.push(format!(
            "the security scheme {scheme} is not both declared and used"
        ));
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
