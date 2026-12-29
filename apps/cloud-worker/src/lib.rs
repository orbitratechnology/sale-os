//! The cloud API on Cloudflare (ADR-028). Everything it answers is `cloud-api`'s; this crate
//! only says where each part runs:
//!
//! - the Worker ([`fetch`]) is the front, near whoever calls;
//! - each business is a [`Business`] Durable Object with a SQLite database of its own, created
//!   near its shop's first request;
//! - each address and email that signs in has a [`SignInDesk`] Durable Object, which counts its
//!   attempts and hashes its passwords;
//! - the directory of owners is a D1 database;
//! - the tills' backups are in an R2 bucket.

#![cfg(target_arch = "wasm32")]
#![deny(unsafe_code)]

mod business;
mod desk;
mod directory;
mod logs;
mod passing;
mod storage;
mod vault;

pub use business::Business;
pub use desk::SignInDesk;

use cloud_api::{Config, Front};
use std::sync::Arc;
use worker::{Context, Env, Request, Response, event};

#[event(start)]
fn start() {
    logs::start();
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _: Context) -> worker::Result<Response> {
    let config = Arc::new(config(&env)?);
    // Here rather than in a business, so that a missing bucket is found by the first request.
    vault::Bucket::of(&env)?;
    let front = Front::new(
        config,
        Arc::new(directory::Directory::of(&env)?),
        Arc::new(desk::Desks::of(&env)?),
        Arc::new(business::Businesses::of(&env)?),
    );
    passing::response(answer(front.router(), passing::arrived(&req)?).await)
}

/// The router's answer. It cannot fail: a route that does not exist is an answer too.
async fn answer(router: axum::Router, req: axum::extract::Request) -> axum::response::Response {
    let Ok(res) = tower::ServiceExt::oneshot(router, req).await;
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
