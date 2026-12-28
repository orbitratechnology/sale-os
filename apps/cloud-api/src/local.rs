//! The whole cloud in one process, on ordinary SQLite: what the tests and the development
//! server run. It keeps what matters about Cloudflare's version: a database of its own for each
//! business, and one request at a time in each.

use crate::auth::password::Hasher;
use crate::auth::sign_in::{Answer, Ask, Desk, SignIn};
use crate::business::{Business, Host};
use crate::front::{Businesses, Front};
use crate::sync::Appliers;
use crate::{Config, web};
use axum::Router;
use axum::extract::Request;
use axum::response::Response;
use pos_cloud_db::local::LocalSql;
use pos_cloud_db::{DbError, now_ms};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use tower::ServiceExt;
use uuid::Uuid;

/// One business as this process holds it.
struct Room {
    business: Business,
    router: Router,
    host: Arc<LocalHost>,
    /// Held for a whole request, as a Durable Object's own turn is.
    turn: tokio::sync::Mutex<()>,
}

struct LocalHost {
    db: Arc<LocalSql>,
    wake: Mutex<Option<i64>>,
}

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[async_trait::async_trait]
impl Host for LocalHost {
    async fn wake_at(&self, ms: i64) -> Result<(), String> {
        *held(&self.wake) = Some(ms);
        Ok(())
    }

    async fn wipe(&self) -> Result<(), String> {
        self.db.clear().map_err(|e| e.to_string())
    }
}

struct Inner {
    config: Arc<Config>,
    directory: Arc<LocalSql>,
    appliers: Arc<Appliers>,
    /// Where the databases are kept; in memory without one.
    files: Option<PathBuf>,
    rooms: Mutex<HashMap<Uuid, Arc<Room>>>,
    desks: Mutex<HashMap<String, Desk>>,
    hasher: Arc<Hasher>,
}

/// Every business this process serves, and the front that reaches them.
#[derive(Clone)]
pub struct Cloud {
    inner: Arc<Inner>,
    pub front: Front,
    site: Option<PathBuf>,
}

impl Cloud {
    /// Everything in memory.
    pub fn in_memory(config: Config) -> Result<Self, DbError> {
        Self::with(config, Appliers::standard(), None)
    }

    /// With another applier set, or with the databases in the folder `files`.
    pub fn with(config: Config, appliers: Appliers, files: Option<PathBuf>) -> Result<Self, DbError> {
        let config = Arc::new(config);
        let directory = match &files {
            None => LocalSql::in_memory()?,
            Some(dir) => LocalSql::at(&dir.join("directory.sqlite"))?,
        };
        let directory = Arc::new(directory.with_directory()?);
        let inner = Arc::new(Inner {
            hasher: Arc::new(Hasher::new(config.argon2_memory_kib, config.argon2_passes)),
            config: config.clone(),
            directory: directory.clone(),
            appliers: Arc::new(appliers),
            files,
            rooms: Mutex::default(),
            desks: Mutex::default(),
        });
        Ok(Self {
            front: Front::new(config, directory, inner.clone(), inner.clone()),
            inner,
            site: None,
        })
    }

    /// The same businesses behind a front of its own settings.
    pub fn with_config(&self, config: Config) -> Self {
        let i = &self.inner;
        Self {
            front: Front::new(Arc::new(config), i.directory.clone(), i.clone(), i.clone()),
            ..self.clone()
        }
    }

    /// Serves the back office from this folder beside the API.
    pub fn with_site(mut self, dir: PathBuf) -> Self {
        self.site = Some(dir);
        self
    }

    pub fn router(&self) -> Router {
        let api = self.front.router();
        match &self.site {
            Some(dir) => api.fallback_service(web::site(dir)),
            None => api,
        }
    }

    pub fn directory(&self) -> &LocalSql {
        &self.inner.directory
    }

    /// The database of a business (an empty one when there is none).
    pub fn business(&self, id: Uuid) -> Result<Business, DbError> {
        self.inner.room(id).map(|r| r.business.clone())
    }

    /// Runs what businesses asked to be woken for by now.
    pub async fn wake_due(&self) -> Result<(), String> {
        let rooms: Vec<Arc<Room>> = held(&self.inner.rooms).values().cloned().collect();
        for room in rooms {
            let _turn = room.turn.lock().await;
            let due = held(&room.host.wake).take_if(|at| *at <= now_ms());
            if due.is_some() {
                room.business.woken().await?;
            }
        }
        Ok(())
    }
}

impl Inner {
    fn room(&self, id: Uuid) -> Result<Arc<Room>, DbError> {
        let mut rooms = held(&self.rooms);
        if let Some(room) = rooms.get(&id) {
            return Ok(room.clone());
        }
        let db = Arc::new(match &self.files {
            None => LocalSql::in_memory()?,
            Some(dir) => LocalSql::at(&dir.join(format!("{id}.sqlite")))?,
        });
        let host = Arc::new(LocalHost {
            db: db.clone(),
            wake: Mutex::new(None),
        });
        let mut business = Business::new(self.config.clone(), db, self.directory.clone(), host.clone());
        business.appliers = self.appliers.clone();
        // A deletion asked for before a restart is still due.
        *held(&host.wake) = business.record()?.and_then(|b| b.deletion_due_at);
        let room = Arc::new(Room {
            router: business.router(),
            business,
            host,
            turn: tokio::sync::Mutex::new(()),
        });
        rooms.insert(id, room.clone());
        Ok(room)
    }

    fn desk(&self, name: &str) -> Result<Desk, DbError> {
        let mut desks = held(&self.desks);
        if let Some(desk) = desks.get(name) {
            return Ok(desk.clone());
        }
        let desk = Desk::new(Arc::new(LocalSql::in_memory()?), self.hasher.clone());
        desks.insert(name.to_owned(), desk.clone());
        Ok(desk)
    }
}

#[async_trait::async_trait]
impl Businesses for Inner {
    async fn call(&self, business_id: Uuid, req: Request) -> Result<Response, String> {
        let room = self.room(business_id).map_err(|e| e.to_string())?;
        let _turn = room.turn.lock().await;
        let (parts, body) = room
            .router
            .clone()
            .oneshot(req)
            .await
            .map_err(|e| e.to_string())?
            .into_parts();
        Ok(Response::from_parts(parts, body))
    }
}

#[async_trait::async_trait]
impl SignIn for Inner {
    async fn ask(&self, desk: &str, ask: Ask) -> Result<Answer, String> {
        let desk = self.desk(desk).map_err(|e| e.to_string())?;
        // Hashing is slow on purpose: not on a thread that serves requests.
        tokio::task::spawn_blocking(move || desk.answer(&ask, now_ms()))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }
}
