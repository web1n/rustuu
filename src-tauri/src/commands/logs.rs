use std::sync::Arc;

use rustuu_logging::{LogRecord, LogStore, LOG_CAPACITY};

#[tauri::command]
pub(crate) fn get_recent_logs(
    state: tauri::State<'_, Arc<LogStore>>,
    limit: Option<usize>,
) -> Vec<LogRecord> {
    state.inner().snapshot(limit.unwrap_or(LOG_CAPACITY))
}
