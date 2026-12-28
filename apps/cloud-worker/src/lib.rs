//! The cloud API on Cloudflare (ADR-028). Everything it answers is `cloud-api`'s; this crate
//! only says where each part runs:
//!
//! - the Worker ([`fetch`]) is the front, near whoever calls;
//! - each business is a [`Business`] Durable Object with a SQLite database of its own, created
//!   near its shop's first request;
//! - each address and email that signs in has a [`SignInDesk`] Durable Object, which counts its
//!   attempts and hashes its passwords;
//! - the directory of owners is a D1 database.

#![cfg(target_arch = "wasm32")]
#![deny(unsafe_code)]

mod business;
mod desk;
mod directory;
mod logs;
mod storage;

pub use business::Business;
pub use desk::SignInDesk;

use axum::body::Body;
use cloud_api::{Config, Front};
use std::sync::Arc;
use worker::{Context, Env, HttpRequest, HttpResponse, event};

#[event(start)]
fn start() {
    logs::start();
}

#[event(fetch)]
async fn fetch(req: HttpRequest, env: Env, _: Context) -> worker::Result<axum::http::Response<Body>> {
    let config = Arc::new(config(&env)?);
    let front = Front::new(
        config,
        Arc::new(directory::Directory::of(&env)?),
        Arc::new(desk::Desks::of(&env)?),
        Arc::new(business::Businesses::of(&env)?),
    );
    Ok(answer(front.router(), req).await)
}

/// The router's answer. It cannot fail: a route that does not exist is an answer too.
async fn answer(router: axum::Router, req: HttpRequest) -> axum::http::Response<Body> {
    let Ok(res) = tower::ServiceExt::oneshot(router, req.map(Body::new)).await;
    res
}

/// Settings from the Worker's variables and secrets.
fn config(env: &Env) -> worker::Result<Config> {
    let get = |name: &str| {
        env.secret(name)
            .map(|v| v.to_string())
            .or_else(|_| env.var(name).map(|v| v.to_string()))
            .ok()
    };
    let mut config = Config::from_lookup(get).map_err(|e| worker::Error::from(e.to_string()))?;
    // Cloudflare sets it on every request and drops one that a caller sends.
    config.address_header = Some("cf-connecting-ip");
    Ok(config)
}

/// A Durable Object's answer as the axum response the front passes on.
fn passed_on(res: worker::Response) -> worker::Result<axum::response::Response> {
    Ok(HttpResponse::try_from(res)?.map(Body::new))
}
