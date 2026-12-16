use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppNotificationKind {
    Success,
    Error,
    Info,
    Warning,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppNotification {
    pub kind: AppNotificationKind,
    pub message: String,
}

#[derive(Debug, Clone)]
pub enum AppEvent {
    StatusChanged,
    Notification(AppNotification),
}
