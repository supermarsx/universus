//! Logs: one JSON object per line on the standard output.
//!
//! ```json
//! {"time":"…","level":"WARN","service":"app-api-gateway","message":"…",
//!  "request_id":"…","universe_id":7,"target":"…","error":"…"}
//! ```
//!
//! The fields of the spans around an event are part of its line, so everything a
//! request does carries its `request_id`. Texts pass through [`crate::redact`].

use std::fmt::{self, Write as _};
use std::sync::OnceLock;

use serde_json::Value;
use tracing::field::{Field, Visit};
use tracing::span::Record;
use tracing::{Event, Subscriber};
use tracing_subscriber::field::RecordFields;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::{FormatTime, SystemTime};
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields, FormattedFields};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::EnvFilter;

use crate::redact::{redact, secrets_of};

/// Longer texts are cut, so that no line grows with what somebody sends.
const MAX_TEXT: usize = 2_000;

static SERVICE: OnceLock<&'static str> = OnceLock::new();
static SECRETS: OnceLock<Vec<String>> = OnceLock::new();

/// The name of this service, once [`init`] has run.
pub(crate) fn service() -> &'static str {
    SERVICE.get().copied().unwrap_or("unknown")
}

/// Starts the logs of a service. `RUST_LOG` chooses what is written, `info`
/// without it.
pub fn init(service_name: &'static str) {
    let _ = SERVICE.set(service_name);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let filter = without_query_values(filter);
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .fmt_fields(JsonFields)
        .event_format(JsonLine)
        .try_init();
    std::panic::set_hook(Box::new(log_panic));
    tracing::info!("logs started");
}

/// On debug the library writes the values of every query, e-mail addresses
/// included.
fn without_query_values(filter: EnvFilter) -> EnvFilter {
    filter.add_directive("tokio_postgres=info".parse().expect("a valid directive"))
}

/// Otherwise the text of a panic would be written as it is, with what it holds.
fn log_panic(panic: &std::panic::PanicHookInfo<'_>) {
    let payload = panic.payload();
    let text = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("no text");
    let place = panic
        .location()
        .map(ToString::to_string)
        .unwrap_or_default();
    tracing::error!(error = text, place, "panic");
}

fn secrets() -> &'static [String] {
    SECRETS.get_or_init(|| {
        secrets_of(std::env::vars_os().filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        }))
    })
}

/// Writes `,"name":value` for each field.
pub struct JsonFields;

impl<'writer> FormatFields<'writer> for JsonFields {
    fn format_fields<R: RecordFields>(
        &self,
        mut writer: Writer<'writer>,
        fields: R,
    ) -> fmt::Result {
        let mut visitor = FieldWriter::default();
        fields.record(&mut visitor);
        writer.write_str(&visitor.text)
    }

    fn add_fields(
        &self,
        current: &'writer mut FormattedFields<Self>,
        fields: &Record<'_>,
    ) -> fmt::Result {
        self.format_fields(current.as_writer(), fields)
    }
}

#[derive(Default)]
struct FieldWriter {
    text: String,
    message: Option<String>,
}

impl FieldWriter {
    fn put(&mut self, field: &Field, value: Value) {
        // `log` records of other crates bring their origin in such fields.
        let name = field.name();
        if name == "message" {
            self.message = value.as_str().map(str::to_string);
        } else if !name.starts_with("log.") && name != "service" {
            let _ = write!(self.text, ",{}:{value}", Value::from(name));
        }
    }

    fn put_text(&mut self, field: &Field, text: &str) {
        let text = match text.char_indices().nth(MAX_TEXT) {
            Some((end, _)) => &text[..end],
            None => text,
        };
        self.put(field, Value::from(redact(text, secrets())));
    }
}

impl Visit for FieldWriter {
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, Value::from(value));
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

    fn record_str(&mut self, field: &Field, value: &str) {
        self.put_text(field, value);
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.put_text(field, &value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.put_text(field, &format!("{value:?}"));
    }
}

pub struct JsonLine;

impl<S, N> FormatEvent<S, N> for JsonLine
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    N: for<'writer> FormatFields<'writer> + 'static,
{
    fn format_event(
        &self,
        context: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let mut fields = FieldWriter::default();
        event.record(&mut fields);
        let mut time = String::new();
        SystemTime.format_time(&mut Writer::new(&mut time))?;
        let metadata = event.metadata();
        write!(
            writer,
            "{{\"time\":\"{time}\",\"level\":\"{}\",\"service\":\"{}\",\"message\":{}",
            metadata.level(),
            service(),
            Value::from(fields.message.unwrap_or_default()),
        )?;
        if let Some(scope) = context.event_scope() {
            for span in scope.from_root() {
                if let Some(of_span) = span.extensions().get::<FormattedFields<N>>() {
                    writer.write_str(&of_span.fields)?;
                }
            }
        }
        writer.write_str(&fields.text)?;
        writeln!(writer, ",\"target\":{}}}", Value::from(metadata.target()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Memory(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Memory {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn debug_does_not_write_the_values_of_queries() {
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(without_query_values(EnvFilter::new("debug")))
            .with_writer(io::sink)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            assert!(!tracing::enabled!(target: "tokio_postgres::query", tracing::Level::DEBUG));
            assert!(tracing::enabled!(target: "tokio_postgres::query", tracing::Level::INFO));
            assert!(tracing::enabled!(target: "platform_db", tracing::Level::DEBUG));
        });
    }

    #[tokio::test]
    async fn concurrent_turns_share_an_id_but_never_a_universe() {
        use crate::http::{branch, note_universe, request_id};
        let memory = Memory::default();
        let target = memory.clone();
        let subscriber = tracing_subscriber::fmt()
            .fmt_fields(JsonFields)
            .event_format(JsonLine)
            .with_writer(move || target.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let id = branch(async {
            let turn = |id: i64| {
                branch(async move {
                    note_universe(id);
                    tokio::task::yield_now().await;
                    tracing::warn!(turn = id, "turn");
                })
            };
            let one = tokio::spawn(turn(1));
            let two = tokio::spawn(turn(2));
            one.await.unwrap();
            two.await.unwrap();
            tracing::warn!("batch");
            request_id().unwrap()
        })
        .await;
        let text = String::from_utf8(memory.0.lock().unwrap().clone()).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|line| line["request_id"] == id));
        for turn in [1, 2] {
            assert!(lines
                .iter()
                .any(|line| line["turn"] == turn && line["universe_id"] == turn));
        }
        assert!(lines[2].get("universe_id").is_none());
        assert!(request_id().is_none());
    }

    #[test]
    fn a_line_is_json_with_the_request_and_without_secrets() {
        let memory = Memory::default();
        let target = memory.clone();
        let subscriber = tracing_subscriber::fmt()
            .fmt_fields(JsonFields)
            .event_format(JsonLine)
            .with_writer(move || target.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!(
                "request",
                request_id = "abc",
                universe_id = tracing::field::Empty
            );
            let _inside = span.enter();
            span.record("universe_id", 7);
            tracing::warn!(
                fleet_id = 12,
                late = true,
                error = %"no answer from \"http://api/x?token=secret\"\nfor anna@example.com",
                "a fleet waits for {}",
                "anna@example.com"
            );
        });
        let text = String::from_utf8(memory.0.lock().unwrap().clone()).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        let line: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(line["level"], "WARN");
        assert_eq!(line["message"], "a fleet waits for [address]");
        assert_eq!(line["request_id"], "abc");
        assert_eq!(line["universe_id"], 7);
        assert_eq!(line["fleet_id"], 12);
        assert_eq!(line["late"], true);
        assert_eq!(
            line["error"],
            "no answer from \"http://api/x?[query]\"\nfor [address]"
        );
        assert!(line["time"].as_str().unwrap().ends_with('Z'));
    }

    #[test]
    fn a_panic_is_a_line_like_any_other() {
        let memory = Memory::default();
        let target = memory.clone();
        let subscriber = tracing_subscriber::fmt()
            .fmt_fields(JsonFields)
            .event_format(JsonLine)
            .with_writer(move || target.clone())
            .finish();
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(log_panic));
        let result = tracing::subscriber::with_default(subscriber, || {
            std::panic::catch_unwind(|| panic!("no account anna@example.com"))
        });
        std::panic::set_hook(usual);
        assert!(result.is_err());
        let text = String::from_utf8(memory.0.lock().unwrap().clone()).unwrap();
        let line: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(line["level"], "ERROR");
        assert_eq!(line["message"], "panic");
        assert_eq!(line["error"], "no account [address]");
        assert!(line["place"].as_str().unwrap().contains("logs.rs"));
    }
}
