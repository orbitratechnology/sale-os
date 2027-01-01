//! A packaged app has its toolkit's logger installed before the till starts (its own process: the
//! global logger can be set once).

use pos_observability::{LogConfig, init};

struct Toolkit;

impl log::Log for Toolkit {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, _: &log::Record<'_>) {}
    fn flush(&self) {}
}

#[test]
fn the_log_file_is_written_when_another_logger_came_first() {
    log::set_logger(&Toolkit).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let guard = init(&LogConfig {
        dir: Some(dir.path().to_path_buf()),
        file_prefix: "sale-os".into(),
        retention_days: 7,
        plain: true,
        stderr: false,
        default_filter: "info".into(),
    })
    .unwrap();
    tracing::info!(target: "sale_os", password = "hunter2", "Sale OS starting");
    // What a library says is for its developers: a shop's log has none of it.
    tracing::info!(target: "hyper::proto", "a connection was closed");
    drop(guard);
    let file = std::fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap();
    let text = std::fs::read_to_string(file.path()).unwrap();
    assert!(text.contains("Sale OS starting"), "{text:?}");
    assert!(!text.contains("hunter2"), "{text}");
    assert!(!text.contains("a connection was closed"), "{text}");
}
