//! One business: a Durable Object with its own SQLite database. Cloudflare creates it near the
//! first request it gets, which is the shop's own, and keeps it there.

use crate::directory::Directory;
use crate::passing;
use crate::storage::ObjectSql;
use crate::vault::Bucket;
use axum::body::Body;
use axum::extract::Request as ApiRequest;
use axum::response::Response as ApiResponse;
use cloud_api::business::{Business as Api, Host};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;
use worker::durable::Storage;
use worker::send::{SendFuture, SendWrapper};
use worker::wasm_bindgen;
use worker::{DurableObject, Env, HttpRequest, ObjectNamespace, Request, Response, State, durable_object};

/// When a deletion that failed is tried again. Cloudflare's own tries end after a few hours.
const AGAIN: Duration = Duration::from_secs(3600);

/// Reaches the businesses.
pub struct Businesses(ObjectNamespace);

impl Businesses {
    pub fn of(env: &Env) -> worker::Result<Self> {
        env.durable_object("BUSINESS").map(Self)
    }
}

#[async_trait::async_trait]
impl cloud_api::front::Businesses for Businesses {
    async fn call(&self, business_id: Uuid, req: ApiRequest) -> Result<ApiResponse, String> {
        SendFuture::new(async {
            let there = self.0.get_by_name(&business_id.to_string())?;
            passing::received(there.fetch_with_request(passing::request(req)?).await?)
        })
        .await
        .map_err(|e: worker::Error| e.to_string())
    }
}

/// What the business asks of the platform.
struct Object(SendWrapper<Storage>);

#[async_trait::async_trait]
impl Host for Object {
    async fn wake_at(&self, ms: i64) -> Result<(), String> {
        let wait = u64::try_from(ms - pos_cloud_db::now_ms()).unwrap_or(0);
        SendFuture::new(self.0.set_alarm(Duration::from_millis(wait)))
            .await
            .map_err(|e| e.to_string())
    }

    async fn wipe(&self) -> Result<(), String> {
        SendFuture::new(self.0.delete_all())
            .await
            .map_err(|e| e.to_string())
    }
}

#[durable_object(alarm)]
pub struct Business {
    state: State,
    db: Arc<ObjectSql>,
    api: Api,
}

impl DurableObject for Business {
    fn new(state: State, env: Env) -> Self {
        // Without its settings the front refuses every request, so none comes here.
        let config = crate::config(&env).expect("the front checks the settings first");
        let directory = Directory::of(&env).expect("the front opens the directory first");
        let db = Arc::new(ObjectSql::new(state.storage()));
        let api = Api::new(
            Arc::new(config),
            db.clone(),
            Arc::new(directory),
            Arc::new(Object(SendWrapper(state.storage()))),
            Arc::new(Bucket::of(&env).expect("the front opens the bucket first")),
        );
        Self { state, db, api }
    }

    async fn fetch(&self, req: Request) -> worker::Result<Response> {
        let path = req.path();
        let res = crate::answer(self.api.router(), HttpRequest::try_from(req)?.map(Body::new)).await;
        // The day's allowance is counted in these.
        let rows = self.db.written();
        if rows > 0 {
            tracing::info!(path, status = res.status().as_u16(), rows, "rows written");
        }
        Response::try_from(res)
    }

    async fn alarm(&self) -> worker::Result<Response> {
        if let Err(e) = self.api.woken().await {
            tracing::error!(error = %e, "a business could not be deleted; trying again in an hour");
            self.state.storage().set_alarm(AGAIN).await?;
        }
        Response::empty()
    }
}
