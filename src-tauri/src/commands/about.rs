use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(crate) struct AboutOpenRequest(AtomicBool);

impl AboutOpenRequest {
    #[cfg(target_os = "macos")]
    pub(crate) fn request(&self) {
        self.0.store(true, Ordering::Release);
    }
}

#[tauri::command]
pub(crate) fn consume_about_open_request(state: tauri::State<'_, AboutOpenRequest>) -> bool {
    state.inner().0.swap(false, Ordering::AcqRel)
}

#[tauri::command]
pub(crate) fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
