//! The back office's files, served beside the API: which paths are the page, and with which headers.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use cloud_api::Config;
use cloud_api::local::Cloud;
use http_body_util::BodyExt;
use tower::ServiceExt;

fn state(dir: &std::path::Path) -> Cloud {
    Cloud::in_memory(Config::for_tests())
        .unwrap()
        .with_site(dir.to_owned())
}

async fn get(s: &Cloud, path: &str, headers: &[(&str, &str)]) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut req = Request::builder().uri(path);
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let res = s
        .router()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

fn site() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, body) in [
        ("index.html", "the page"),
        ("nsh.0a1b.wasm", "plain"),
        ("nsh.0a1b.wasm.br", "squeezed"),
        ("manifest.webmanifest", "{}"),
    ] {
        std::fs::write(dir.path().join(name), body).unwrap();
    }
    dir
}

const PERSON: (&str, &str) = ("accept", "text/html,application/xhtml+xml");

#[tokio::test]
async fn addresses_give_the_page_and_files_themselves() {
    let dir = site();
    let s = state(dir.path());
    for path in ["/", "/products", "/tills/anything"] {
        let (status, headers, body) = get(&s, path, &[PERSON]).await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, "the page"), "{path}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-cache", "{path}");
    }
    let (status, headers, body) = get(&s, "/nsh.0a1b.wasm", &[]).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "plain"));
    assert_eq!(headers[header::CONTENT_TYPE], "application/wasm");
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let (_, headers, body) = get(&s, "/nsh.0a1b.wasm", &[("accept-encoding", "br")]).await;
    assert_eq!(headers[header::CONTENT_ENCODING], "br");
    assert_eq!(body, "squeezed");
    let (_, headers, _) = get(&s, "/manifest.webmanifest", &[]).await;
    assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
}

#[tokio::test]
async fn what_is_not_there_is_not_found_and_never_kept() {
    let dir = site();
    let s = state(dir.path());
    // A file of an older release, asked for by a page that is still open.
    let (status, headers, _) = get(&s, "/nsh.ffff.wasm", &[PERSON]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
    for path in ["/v1/nothing", "/../Cargo.toml", "/%2e%2e/Cargo.toml"] {
        let (status, _, body) = get(&s, path, &[]).await;
        assert!(!status.is_success(), "{path}: {status} {body}");
    }
    let (status, _, body) = get(&s, "/v1/nothing", &[PERSON]).await;
    assert_eq!((status, body.as_str()), (StatusCode::NOT_FOUND, ""));
}

#[tokio::test]
async fn the_page_may_only_reach_its_own_origin() {
    let dir = site();
    let s = state(dir.path());
    let (_, headers, _) = get(&s, "/", &[PERSON]).await;
    let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    for part in [
        "default-src 'none'",
        "connect-src 'self'",
        "script-src 'self' 'wasm-unsafe-eval'",
        "frame-ancestors 'none'",
    ] {
        assert!(policy.contains(part), "{part} in {policy}");
    }
    assert!(!policy.contains("'unsafe-inline'") && !policy.contains("'unsafe-eval'"));
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    // The API's own answers are as they were.
    let (status, headers, _) = get(&s, "/v1/health", &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!headers.contains_key(header::CONTENT_SECURITY_POLICY));
}

#[tokio::test]
async fn without_a_site_there_is_only_the_api() {
    let s = Cloud::in_memory(Config::for_tests()).unwrap();
    assert_eq!(get(&s, "/", &[PERSON]).await.0, StatusCode::NOT_FOUND);
}

/// On Cloudflare the files are served without this code, by `_headers` (ADR-028).
#[test]
fn cloudflare_sends_the_same_headers_with_the_site() {
    let rules = include_str!("../../cloud-worker/_headers");
    let everywhere: Vec<(&str, &str)> = rules
        .lines()
        .skip_while(|l| *l != "/*")
        .skip(1)
        .take_while(|l| l.starts_with("  "))
        .map(|l| l.trim().split_once(": ").unwrap())
        .collect();
    let ours: Vec<(&str, &str)> = cloud_api::web::HEADERS
        .iter()
        .map(|(name, value)| (name.as_str(), *value))
        .collect();
    assert_eq!(everywhere, ours);
}
