//! What the runtime asks of the native app: a file dialog, a restart. The runtime asks from its
//! own threads; the answers come from the engine's.

use nsh_core::prelude::*;
use pos_runtime::FileDialog;
use std::path::PathBuf;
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

    fn folder(&self) -> oneshot::Receiver<Option<PathBuf>> {
        self.send(|answer| Request::Folder { answer })
    }

    fn open(&self, filter: (&str, &[&str])) -> oneshot::Receiver<Option<PathBuf>> {
        let filter = owned(filter);
        self.send(|answer| Request::Open { filter, answer })
    }
}

/// Answers the runtime while the app runs, one request at a time.
pub async fn serve(mut requests: mpsc::UnboundedReceiver<Request>) {
    while let Some(request) = requests.recv().await {
        let (chosen, answer) = match request {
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
                }
                continue;
            }
        };
        let chosen = chosen.unwrap_or_else(|e| {
            log::warn!("file dialog: {e}");
            None
        });
        let _ = answer.send(chosen);
    }
}
