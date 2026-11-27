#[derive(Debug, Clone)]
pub enum AppEvent {
    StatusChanged,
    TunFailed(String),
    ProxyFailed(String),
}
