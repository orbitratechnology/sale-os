//! Runs sync in the background: each cycle pushes the outbox (E17-T03), then pulls the
//! change feed, or continues an unfinished bootstrap (E17-T07). It runs after every commit
//! that adds to the outbox, every 30 seconds (which also notices connectivity coming back and
//! picks up other registers' changes), after a backoff delay, and at once on `sync_retry_now`.
//! Pushing reads the outbox and writes sync bookkeeping; a pull is one short transaction per
//! page; so a sale never waits long for it.

use pos_application::link::CredentialStore;
use pos_application::queries::QueryError;
use pos_application::replay::{ReplayService, Replayer};
use pos_application::sync::{Backoff, Next, OsRandom, SyncTransport, SyncWorker, TransportError};
use pos_domain::Clock;
use pos_local_db::SqliteStore;
use pos_sync::{PushRequest, PushResponse};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// How often a till asks for what is new, and tries again after a failure.
pub(crate) struct Pace {
    pub tick: Duration,
    pub backoff: Backoff,
}

impl Pace {
    /// The cloud's.
    pub fn far() -> Self {
        Self {
            tick: Duration::from_secs(30),
            backoff: Backoff::default(),
        }
    }

    /// The shop's main till's.
    pub fn near() -> Self {
        Self {
            tick: Duration::from_secs(5),
            backoff: Backoff::NEAR,
        }
    }
}

pub(crate) struct SyncRunner {
    worker: Arc<SyncWorker>,
    wake: Arc<Notify>,
    tasks: [tokio::task::AbortHandle; 2],
}

/// Syncing ends with the services it belongs to: a phone starts them again after a restore.
impl Drop for SyncRunner {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

impl SyncRunner {
    /// Starts the loop on the current runtime.
    pub fn start(
        store: SqliteStore,
        transport: Arc<dyn SyncTransport>,
        clock: Arc<dyn Clock>,
        credentials: Option<Arc<dyn CredentialStore>>,
        pace: Pace,
    ) -> Self {
        let mut worker = SyncWorker::new(Arc::new(store.clone()), transport, clock, Arc::new(OsRandom));
        worker.backoff = pace.backoff;
        let worker = Arc::new(worker);
        let wake = Arc::new(Notify::new());
        // Commits that append to the outbox wake the worker.
        let mut notices = store.subscribe();
        let w = wake.clone();
        let listening = tokio::spawn(async move {
            loop {
                match notices.recv().await {
                    Ok(n) if n.outbox_appended => w.notify_one(),
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => w.notify_one(),
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        let shared = Arc::new(store.clone());
        let replayer: Arc<dyn Replayer> = Arc::new(ReplayService {
            store: shared.clone(),
            setup: shared.clone(),
            receipts: shared.clone(),
            returns: shared,
            ids: Arc::new(pos_domain::UuidV7Generator),
        });
        let syncing = tokio::spawn(run(
            worker.clone(),
            wake.clone(),
            store,
            credentials,
            replayer,
            pace.tick,
        ));
        Self {
            worker,
            wake,
            tasks: [listening.abort_handle(), syncing.abort_handle()],
        }
    }

    /// The same for a task that outlives the call.
    pub fn retrying(&self) -> impl Fn() + Send + Sync + 'static {
        let (worker, wake) = (self.worker.clone(), self.wake.clone());
        move || {
            worker.reset_backoff();
            wake.notify_one();
        }
    }

    /// `sync_retry_now`: push now, with the backoff reset.
    pub fn retry_now(&self) {
        self.worker.reset_backoff();
        self.wake.notify_one();
    }
}

async fn run(
    worker: Arc<SyncWorker>,
    wake: Arc<Notify>,
    store: SqliteStore,
    credentials: Option<Arc<dyn CredentialStore>>,
    replayer: Arc<dyn Replayer>,
    tick: Duration,
) {
    loop {
        let next = match cycle(&worker, replayer.as_ref()).await {
            Ok(next) => next,
            Err(e) => {
                tracing::warn!(error = %e, "sync push could not read or record the outbox");
                Next::RetryAfter(tick)
            }
        };
        let wait = match next {
            Next::Immediately => continue,
            Next::Idle => Some(tick),
            Next::RetryAfter(d) => Some(d),
            Next::Stopped(code) => {
                tracing::warn!(code, "sync stopped until the register is relinked or updated");
                if code == "SYNC_DEVICE_REVOKED" {
                    // The owner disconnected this register: it keeps selling locally, stops
                    // syncing, and forgets its credentials (E16-T04).
                    if let Err(e) = pos_application::link::LinkStore::mark_revoked(&store).await {
                        tracing::error!(error = %e, "could not record the revocation");
                    }
                    if let Some(c) = &credentials
                        && let Err(e) = c.clear().await
                    {
                        tracing::error!(error = %e, "could not clear the device credentials");
                    }
                }
                None
            }
        };
        match wait {
            Some(d) => {
                let _ = tokio::time::timeout(d, wake.notified()).await;
            }
            None => wake.notified().await,
        }
    }
}

/// One push, then one pull (or bootstrap page); what to do next is the more urgent of the two.
/// After a restore, this register's own events come back first, before anything is pushed.
async fn cycle(worker: &SyncWorker, replayer: &dyn Replayer) -> Result<Next, QueryError> {
    if worker.store.pull_state().await?.replay_after.is_some() {
        return Ok(worker.replay_step(replayer).await?.next);
    }
    let push = worker.push_once().await?.next;
    if push == Next::Immediately {
        return Ok(Next::Immediately);
    }
    let pull = if worker.store.pull_state().await?.bootstrap_page.is_some() {
        worker.bootstrap_step().await?.next
    } else {
        worker.pull_once().await?.next
    };
    Ok(match (push, pull) {
        (Next::Stopped(code), _) | (_, Next::Stopped(code)) => Next::Stopped(code),
        (_, Next::Immediately) => Next::Immediately,
        (Next::RetryAfter(a), Next::RetryAfter(b)) => Next::RetryAfter(a.min(b)),
        (Next::RetryAfter(d), _) | (_, Next::RetryAfter(d)) => Next::RetryAfter(d),
        _ => Next::Idle,
    })
}

/// The transport until linking (E17-T08) provides the HTTP one. An unlinked register never
/// calls it.
pub(crate) struct NotLinked;

#[async_trait::async_trait]
impl SyncTransport for NotLinked {
    async fn push(&self, _request: PushRequest) -> Result<PushResponse, TransportError> {
        Err(TransportError::Offline)
    }
}
