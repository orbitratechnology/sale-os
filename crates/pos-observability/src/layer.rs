use crate::redact::{REDACTED, is_secret_field, mask_card_numbers};
use serde_json::{Map, Value};
use std::fmt;
use std::io::Write;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Subscriber};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::LookupSpan;

/// Writes one redacted JSON object per event.
pub struct JsonLayer<W> {
    make_writer: W,
    plain: bool,
}

impl<W> JsonLayer<W> {
    pub fn new(make_writer: W) -> Self {
        Self {
            make_writer,
            plain: false,
        }
    }

    /// For a computer in a shop: when, how bad and what happened, in the fixed words of the
    /// program, with the code of an error. No path, address, name, number or message of the
    /// system gets in, whatever the event carries; and nothing at all from libraries.
    pub fn plain(make_writer: W) -> Self {
        Self {
            make_writer,
            plain: true,
        }
    }
}

/// The only fields a plain line keeps: counts and codes that the program chose itself.
const PLAIN: [&str; 3] = ["message", "code", "kind"];

/// Whether an event is the program's own.
fn is_ours(target: &str) -> bool {
    target.starts_with("pos_") || target.starts_with("sale_os")
}

struct SpanFields(Map<String, Value>);

#[derive(Default)]
struct Fields(Map<String, Value>);

impl Fields {
    fn put(&mut self, field: &Field, value: Value) {
        let value = if is_secret_field(field.name()) {
            Value::String(REDACTED.to_owned())
        } else {
            value
        };
        self.0.insert(field.name().to_owned(), value);
    }
    fn put_text(&mut self, field: &Field, text: &str) {
        let masked = mask_card_numbers(text).into_owned();
        self.put(field, Value::String(masked));
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put_text(field, value);
    }
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.put_text(field, &format!("{value:?}"));
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, Value::from(value));
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, Value::from(value));
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, Value::from(value));
    }
    #[allow(clippy::disallowed_types)] // required by the `Visit` trait; never used for money
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(
            field,
            serde_json::Number::from_f64(value)
                .map(Value::Number)
                .unwrap_or(Value::Null),
        );
    }
    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.put_text(field, &value.to_string());
    }
}

impl<S, W> Layer<S> for JsonLayer<W>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    W: for<'a> MakeWriter<'a> + 'static,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        if let Some(span) = ctx.span(id) {
            // Another of these layers (the file and stderr) may have kept the same fields first.
            span.extensions_mut().replace(SpanFields(fields.0));
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        if let Some(span) = ctx.span(id) {
            let mut ext = span.extensions_mut();
            if let Some(existing) = ext.get_mut::<SpanFields>() {
                existing.0.extend(fields.0);
            } else {
                ext.insert(SpanFields(fields.0));
            }
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let meta = event.metadata();
        if self.plain && !is_ours(meta.target()) {
            return;
        }
        let mut obj = Map::new();
        obj.insert(
            "ts".into(),
            chrono::Utc::now()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                .into(),
        );
        obj.insert("level".into(), meta.level().as_str().into());
        if self.plain {
            let mut fields = Fields::default();
            event.record(&mut fields);
            fields.0.retain(|name, _| PLAIN.contains(&name.as_str()));
            obj.extend(fields.0);
            self.write(meta, obj);
            return;
        }
        obj.insert("target".into(), meta.target().into());
        for (k, v) in crate::context_snapshot() {
            obj.insert(k.to_owned(), Value::String(v));
        }
        if let Some(scope) = ctx.event_scope(event) {
            let mut names = Vec::new();
            for span in scope.from_root() {
                names.push(span.name());
                if let Some(f) = span.extensions().get::<SpanFields>() {
                    obj.extend(f.0.clone());
                }
            }
            obj.insert("spans".into(), Value::from(names.join(":")));
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        obj.extend(fields.0);
        self.write(meta, obj);
    }
}

impl<W> JsonLayer<W>
where
    W: for<'a> MakeWriter<'a> + 'static,
{
    fn write(&self, meta: &tracing::Metadata<'_>, obj: Map<String, Value>) {
        let mut line = Value::Object(obj).to_string();
        line.push('\n');
        let mut writer = self.make_writer.make_writer_for(meta);
        let _ = writer.write_all(line.as_bytes());
    }
}

/// Test utility: runs `f` with a subscriber that captures JSON lines, and returns them.
#[doc(hidden)]
pub fn capture_json_lines(f: impl FnOnce()) -> Vec<Value> {
    tests_support::capture(f)
}

mod tests_support {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::layer::SubscriberExt;

    #[derive(Clone, Default)]
    pub(crate) struct Capture(Arc<Mutex<Vec<u8>>>);

    impl Write for Capture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .map_err(|_| std::io::Error::other("poisoned"))?
                .extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Capture {
        type Writer = Capture;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    pub(crate) fn capture(f: impl FnOnce()) -> Vec<Value> {
        capture_as(JsonLayer::new, f)
    }

    pub(crate) fn capture_as(
        layer: impl FnOnce(Capture) -> JsonLayer<Capture>,
        f: impl FnOnce(),
    ) -> Vec<Value> {
        let cap = Capture::default();
        let subscriber = tracing_subscriber::registry().with(layer(cap.clone()));
        tracing::subscriber::with_default(subscriber, f);
        let bytes = cap.0.lock().map(|b| b.clone()).unwrap_or_default();
        String::from_utf8_lossy(&bytes)
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::{capture, capture_as};
    use super::*;

    #[test]
    fn a_shops_log_says_what_happened_and_nothing_technical() {
        let lines = capture_as(JsonLayer::plain, || {
            let span = tracing::info_span!("operation", file = "/home/kamal/sale-os.db");
            let _in = span.enter();
            tracing::warn!(
                error = "No such file or directory (os error 2)",
                path = "/media/stick",
                printer = "192.168.1.50:9100",
                code = "STORE_IO",
                "a backup was not copied"
            );
            tracing::error!(target: "hyper::proto", "connection reset by 10.0.0.7");
        });
        assert_eq!(lines.len(), 1, "what a library writes is left out");
        let names: Vec<_> = lines[0].as_object().unwrap().keys().cloned().collect();
        assert_eq!(names, ["code", "level", "message", "ts"]);
        assert_eq!(lines[0]["message"], "a backup was not copied");
    }

    #[test]
    fn lines_have_standard_fields_span_context_and_redaction() {
        crate::set_context("register_id", "reg-1");
        let lines = capture(|| {
            let span = tracing::info_span!("operation", command = "auth_login", correlation_id = "corr-1");
            let _e = span.enter();
            tracing::warn!(pin = "4821", refresh_token = %"tok-secret", user = "alice", note = "paid with 4111 1111 1111 1111", "login {}", "failed");
        });
        assert_eq!(lines.len(), 1);
        let l = &lines[0];
        for key in [
            "ts",
            "level",
            "target",
            "message",
            "correlation_id",
            "register_id",
        ] {
            assert!(l.get(key).is_some(), "missing {key}: {l}");
        }
        assert_eq!(l["level"], "WARN");
        assert_eq!(l["message"], "login failed");
        assert_eq!(l["correlation_id"], "corr-1");
        assert_eq!(l["register_id"], "reg-1");
        assert_eq!(l["pin"], REDACTED);
        assert_eq!(l["refresh_token"], REDACTED);
        assert_eq!(l["user"], "alice");
        assert_eq!(l["note"], "paid with [CARD …1111]");
        let raw = l.to_string();
        assert!(
            !raw.contains("4821") && !raw.contains("tok-secret") && !raw.contains("4111 1111"),
            "{raw}"
        );
    }

    #[test]
    fn a_file_and_stderr_layer_work_side_by_side() {
        use tracing_subscriber::layer::SubscriberExt;
        let two = tracing_subscriber::registry()
            .with(JsonLayer::new(std::io::sink))
            .with(JsonLayer::new(std::io::sink));
        tracing::subscriber::with_default(two, || {
            let _in = tracing::info_span!("request", id = 1).entered();
            tracing::info!("handled");
        });
    }

    #[test]
    fn span_fields_named_like_secrets_are_redacted_too() {
        let lines = capture(|| {
            let span = tracing::info_span!("request", authorization = "Bearer abc.def");
            let _e = span.enter();
            tracing::info!("handled");
        });
        assert_eq!(lines[0]["authorization"], REDACTED);
    }
}
