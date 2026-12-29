//! JSON lines on Cloudflare's console, with secrets taken out as everywhere else.

use pos_observability::JsonLayer;
use std::io::Write;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;

/// One line, written when it ends.
#[derive(Default)]
struct Line(Vec<u8>);

impl Write for Line {
    fn write(&mut self, some: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(some);
        Ok(some.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        worker::console_log!("{}", String::from_utf8_lossy(&self.0).trim_end());
    }
}

/// Once per isolate.
pub fn start() {
    let subscriber = tracing_subscriber::registry()
        .with(LevelFilter::INFO)
        .with(JsonLayer::new(Line::default));
    let _ = tracing::subscriber::set_global_default(subscriber);
}
