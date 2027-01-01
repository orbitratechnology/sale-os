//! What the runtime asks of the native app: a file dialog, a restart. The runtime asks from its
//! own threads; the answers come from the engine's.

use nsh_core::prelude::*;
use pos_runtime::FileDialog;
use std::path::{Path, PathBuf};
use tokio::sync::{mpsc, oneshot};

type Filter = (String, Vec<String>);

pub enum Request {
    Save {
        name: String,
        filter: Filter,
        answer: oneshot::Sender<Option<PathBuf>>,
    },
    Open {
        filter: Filter,
        answer: oneshot::Sender<Option<PathBuf>>,
    },
    Folder {
        answer: oneshot::Sender<Option<PathBuf>>,
    },
    /// A file asked for with [`Request::Save`] is written.
    Saved(PathBuf),
    Restart,
}

/// The runtime's end.
#[derive(Clone)]
pub struct Bridge(mpsc::UnboundedSender<Request>);

impl Bridge {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<Request>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self(tx), rx)
    }

    /// A closed window drops the request, and with it the answer: the same as cancelling.
    fn send(
        &self,
        make: impl FnOnce(oneshot::Sender<Option<PathBuf>>) -> Request,
    ) -> oneshot::Receiver<Option<PathBuf>> {
        let (tx, rx) = oneshot::channel();
        let _ = self.0.send(make(tx));
        rx
    }

    pub fn restart(&self) {
        let _ = self.0.send(Request::Restart);
    }
}

fn owned(filter: (&str, &[&str])) -> Filter {
    (
        filter.0.to_owned(),
        filter.1.iter().map(|e| (*e).to_owned()).collect(),
    )
}

impl FileDialog for Bridge {
    fn ask(&self, name: &str, filter: (&str, &[&str])) -> oneshot::Receiver<Option<PathBuf>> {
        let (name, filter) = (name.to_owned(), owned(filter));
        self.send(|answer| Request::Save { name, filter, answer })
    }

    fn saved(&self, path: &Path) {
        let _ = self.0.send(Request::Saved(path.to_owned()));
    }

    fn folder(&self) -> oneshot::Receiver<Option<PathBuf>> {
        self.send(|answer| Request::Folder { answer })
    }

    fn open(&self, filter: (&str, &[&str])) -> oneshot::Receiver<Option<PathBuf>> {
        let filter = owned(filter);
        self.send(|answer| Request::Open { filter, answer })
    }
}

/// Answers the runtime while the app runs, one request at a time. `again` starts the till again
/// inside the app, for phones and tablets: they do not let an app restart itself.
pub async fn serve(mut requests: mpsc::UnboundedReceiver<Request>, again: impl Fn()) {
    while let Some(request) = requests.recv().await {
        let (chosen, answer) = match request {
            // A phone has no "save as": the file is made here, then shared.
            Request::Save { name, answer, .. } if !os().is_desktop() => {
                let _ = answer.send(shared_file(&name));
                continue;
            }
            Request::Saved(path) => {
                if !os().is_desktop() {
                    share(path).await;
                }
                continue;
            }
            Request::Save { name, filter, answer } => (
                file_dialog()
                    .file_name(name)
                    .filter(FileFilter::new(filter.0, filter.1))
                    .save_file()
                    .await,
                answer,
            ),
            Request::Open { filter, answer } => (
                file_dialog()
                    .filter(FileFilter::new(filter.0, filter.1))
                    .open_file()
                    .await,
                answer,
            ),
            Request::Folder { answer } => (file_dialog().open_folder().await, answer),
            Request::Restart => {
                if os().is_desktop() {
                    nsh_core::element::desktop::restart();
                } else {
                    again();
                }
                continue;
            }
        };
        let chosen = chosen.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "file dialog");
            None
        });
        let _ = answer.send(chosen);
    }
}

/// A new, empty place for a file to share. The files of earlier shares go: they are copies the
/// other app has by now, and some hold sales.
fn shared_file(name: &str) -> Option<PathBuf> {
    let folder = data_dir()?.join("shared");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder)
        .map_err(|e| tracing::warn!(error = %e, "no folder to share from"))
        .ok()?;
    Some(folder.join(name))
}

#[cfg(any(target_os = "android", target_os = "ios"))]
async fn share(path: PathBuf) {
    use nsh_extra::share::{self, ShareRequest};
    if let Err(e) = share::show(ShareRequest::new().file(path)).await {
        tracing::warn!(error = %e, "the file could not be shared");
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn share(path: PathBuf) {
    tracing::debug!(path = %path.display(), "no share sheet here");
}
