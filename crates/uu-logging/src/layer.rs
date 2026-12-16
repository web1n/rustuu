use std::collections::BTreeMap;

use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

use crate::LogStore;

pub struct LogCaptureLayer {
    store: std::sync::Arc<LogStore>,
}

impl LogCaptureLayer {
    pub fn new(store: std::sync::Arc<LogStore>) -> Self {
        Self { store }
    }
}

impl<S> Layer<S> for LogCaptureLayer
where
    S: Subscriber,
{
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        let metadata = event.metadata();
        let mut visitor = EventFields::default();
        event.record(&mut visitor);
        let EventFields { message, fields } = visitor;
        self.store.append_event(
            crate::LogLevel::from_tracing(metadata.level()),
            metadata.target().to_string(),
            message,
            fields,
        );
    }
}

#[derive(Default)]
struct EventFields {
    message: String,
    fields: BTreeMap<String, String>,
}

impl EventFields {
    fn record_field(&mut self, field: &Field, value: String) {
        if field.name() == "message" {
            self.message = value;
        } else {
            self.fields.insert(field.name().to_string(), value);
        }
    }
}

impl Visit for EventFields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let value = format!("{value:?}");
        let value = if field.name() == "message" {
            serde_json::from_str::<String>(&value).unwrap_or(value)
        } else {
            value
        };
        self.record_field(field, value);
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        let value = if field.name() == "message" {
            value.to_string()
        } else {
            format!("{value:?}")
        };
        self.record_field(field, value);
    }
}
