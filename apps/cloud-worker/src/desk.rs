//! Where one address or one email signs in: a Durable Object that counts its attempts and
//! does its slow hashing. It keeps nothing once its attempts no longer matter.

use crate::storage::ObjectSql;
use cloud_api::auth::password::Hasher;
use cloud_api::auth::sign_in::{Answer, Ask, Desk, SignIn};
use pos_cloud_db::{limits, now_ms};
use std::sync::Arc;
use std::time::Duration;
use worker::send::SendFuture;
use worker::wasm_bindgen;
use worker::{
    DurableObject, Env, Method, ObjectNamespace, Request, RequestInit, Response, State, durable_object,
};

/// How long attempts are kept at least; much longer than any block.
const KEPT: Duration = Duration::from_secs(24 * 3600);

/// Reaches the desks.
pub struct Desks(ObjectNamespace);

impl Desks {
    pub fn of(env: &Env) -> worker::Result<Self> {
        env.durable_object("SIGN_IN").map(Self)
    }

    async fn ask(&self, desk: &str, ask: &Ask) -> worker::Result<Answer> {
        let mut init = RequestInit::new();
        init.with_method(Method::Post)
            .with_body(Some(serde_json::to_string(ask)?.into()));
        // The object is named by the stub; the address only has to be one.
        let req = Request::new_with_init("https://desk/", &init)?;
        self.0
            .get_by_name(desk)?
            .fetch_with_request(req)
            .await?
            .json()
            .await
    }
}

#[async_trait::async_trait]
impl SignIn for Desks {
    async fn ask(&self, desk: &str, ask: Ask) -> Result<Answer, String> {
        SendFuture::new(async { self.ask(desk, &ask).await.map_err(|e| e.to_string()) }).await
    }
}

#[durable_object(alarm)]
pub struct SignInDesk {
    state: State,
    db: Arc<ObjectSql>,
    desk: Desk,
}

impl DurableObject for SignInDesk {
    fn new(state: State, env: Env) -> Self {
        let db = Arc::new(ObjectSql::new(state.storage()));
        // Without its settings the front refuses every request, so none comes here.
        let config = crate::config(&env).expect("the front checks the settings first");
        let hasher = Arc::new(Hasher::new(config.argon2_memory_kib, config.argon2_passes));
        Self {
            desk: Desk::new(db.clone(), hasher),
            db,
            state,
        }
    }

    async fn fetch(&self, mut req: Request) -> worker::Result<Response> {
        let ask: Ask = req.json().await?;
        let answer = self
            .desk
            .answer(&ask, now_ms())
            .map_err(|e| worker::Error::from(e.to_string()))?;
        let storage = self.state.storage();
        if matches!(ask, Ask::Attempt { .. }) && storage.get_alarm().await?.is_none() {
            storage.set_alarm(KEPT).await?;
        }
        Response::from_json(&answer)
    }

    async fn alarm(&self) -> worker::Result<Response> {
        let storage = self.state.storage();
        if limits::forgettable(&*self.db, now_ms()).unwrap_or(false) {
            storage.delete_all().await?;
        } else {
            storage.set_alarm(KEPT).await?;
        }
        Response::empty()
    }
}
