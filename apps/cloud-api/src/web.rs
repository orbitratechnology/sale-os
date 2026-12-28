//! The owner's back office (`apps/pos`, web build), served from the API's own origin.
//!
//! Its files carry a digest of their content in their names, so they are kept for good; the page
//! and the manifest are asked for again each time. A path the app made up (`/products`) gets the
//! page, as a reload there must.

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse, Response};
use std::path::Path;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

/// Nothing but the site's own files and API: no inline code, no other origin, no framing.
/// `wasm-unsafe-eval` lets the page compile its WebAssembly and nothing else.
pub const POLICY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; \
     img-src 'self' blob: data:; font-src 'self'; connect-src 'self'; manifest-src 'self'; \
     base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

pub const HEADERS: [(HeaderName, &str); 5] = [
    (header::CONTENT_SECURITY_POLICY, POLICY),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::REFERRER_POLICY, "no-referrer"),
    (header::X_FRAME_OPTIONS, "DENY"),
    // Browsers heed it over HTTPS only, which the platform's proxy speaks.
    (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000"),
];

/// Refuses a folder that holds no site.
pub fn check(dir: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        dir.join("index.html").is_file(),
        "no index.html in {}",
        dir.display()
    );
    Ok(())
}

pub fn site(dir: &Path) -> Router {
    let files = ServeDir::new(dir).precompressed_br().precompressed_gzip();
    let page = ServeFile::new(dir.join("index.html"))
        .precompressed_br()
        .precompressed_gzip();
    Router::new()
        .fallback(move |req: Request| {
            let (files, page) = (files.clone(), page.clone());
            async move {
                // An API path that does not exist is not a page.
                if req.uri().path().starts_with("/v1/") {
                    return StatusCode::NOT_FOUND.into_response();
                }
                if is_page(&req) {
                    return page.oneshot(req).await.into_response();
                }
                files.oneshot(req).await.into_response()
            }
        })
        .layer(from_fn(headers))
}

/// Someone going to an address, rather than the page asking for a file.
fn is_page(req: &Request) -> bool {
    let last = req.uri().path().rsplit('/').next().unwrap_or_default();
    let html = req
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/html"));
    req.uri().path() == "/"
        || (matches!(*req.method(), Method::GET | Method::HEAD) && html && !last.contains('.'))
}

async fn headers(req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let named_by_content = path
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.') && !matches!(name, "index.html" | "manifest.webmanifest"));
    let mut res = next.run(req).await;
    let lasts = named_by_content && res.status().is_success();
    let headers = res.headers_mut();
    for (name, value) in HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if lasts {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        }),
    );
    res
}
