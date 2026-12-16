use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::broadcast;

use crate::{LogLevel, LogRecord, LogSource};

pub const LOG_CAPACITY: usize = 200;
const EVENT_CAPACITY: usize = 512;

pub struct LogStore {
    source: LogSource,
    next_id: AtomicU64,
    records: Mutex<VecDeque<LogRecord>>,
    updates: broadcast::Sender<LogRecord>,
}

impl LogStore {
    pub fn new(source: LogSource) -> Self {
        let (updates, _) = broadcast::channel(EVENT_CAPACITY);
        Self {
            source,
            next_id: AtomicU64::new(1),
            records: Mutex::new(VecDeque::with_capacity(LOG_CAPACITY)),
            updates,
        }
    }

    pub fn source(&self) -> LogSource {
        self.source
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LogRecord> {
        self.updates.subscribe()
    }

    pub fn snapshot(&self, limit: usize) -> Vec<LogRecord> {
        let records = self
            .records
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let limit = limit.min(LOG_CAPACITY);
        records
            .iter()
            .skip(records.len().saturating_sub(limit))
            .cloned()
            .collect()
    }

    pub fn append_external(&self, record: LogRecord) -> bool {
        self.append(record)
    }

    pub(crate) fn append_event(
        &self,
        level: LogLevel,
        target: String,
        message: String,
        fields: BTreeMap<String, String>,
    ) -> LogRecord {
        let sequence = self.next_id.fetch_add(1, Ordering::Relaxed);
        let record = LogRecord {
            id: format!("{}-{}-{sequence}", self.source.as_str(), std::process::id()),
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .min(u128::from(u64::MAX)) as u64,
            level,
            source: self.source,
            target,
            message,
            fields,
        };
        self.append(record.clone());
        record
    }

    fn append(&self, record: LogRecord) -> bool {
        let mut records = self
            .records
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if records.iter().any(|existing| existing.id == record.id) {
            return false;
        }
        if records.len() == LOG_CAPACITY {
            records.pop_front();
        }
        records.push_back(record.clone());
        drop(records);
        let _ = self.updates.send(record);
        true
    }
}

static GLOBAL_LOG_STORE: OnceLock<Arc<LogStore>> = OnceLock::new();

pub fn initialize_global_log_store(source: LogSource) -> Arc<LogStore> {
    GLOBAL_LOG_STORE
        .get_or_init(|| Arc::new(LogStore::new(source)))
        .clone()
}

pub fn global_log_store() -> Arc<LogStore> {
    initialize_global_log_store(LogSource::Desktop)
}
