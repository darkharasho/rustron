//! File dialogs (decision D12): `rfd` (the XDG portal on Linux, `IFileDialog` on Windows). A
//! dialog is a future the UI thread polls from its event loop, so it never blocks.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

use rfd::AsyncFileDialog;
use rustron_electron::{DialogKind, UiEvent};
use serde_json::Value;
use winit::window::Window;

pub struct DialogTask {
    pub request_id: u32,
    future: Pin<Box<dyn Future<Output = UiEvent>>>,
}

impl DialogTask {
    /// `Some(result)` once the user has answered.
    pub fn poll(&mut self, waker: &Waker) -> Option<UiEvent> {
        match self.future.as_mut().poll(&mut Context::from_waker(waker)) {
            Poll::Ready(event) => Some(event),
            Poll::Pending => None,
        }
    }
}

/// The answer from `RUSTRON_FAKE_DIALOG` (JSON `{canceled, filePaths, filePath}`), when it is set.
pub fn fake_result(request_id: u32) -> Option<UiEvent> {
    let text = std::env::var("RUSTRON_FAKE_DIALOG").ok()?;
    let answer: Value = serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({ "canceled": true }));
    Some(UiEvent::DialogResult {
        request_id,
        canceled: answer.get("canceled").and_then(Value::as_bool).unwrap_or(false),
        file_paths: answer
            .get("filePaths")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default(),
        file_path: answer.get("filePath").and_then(Value::as_str).map(str::to_owned),
    })
}

pub fn cancelled(request_id: u32) -> UiEvent {
    UiEvent::DialogResult { request_id, canceled: true, file_paths: Vec::new(), file_path: None }
}

fn paths(paths: Vec<PathBuf>) -> Vec<String> {
    paths.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// Starts a dialog with Electron's options: `title`, `defaultPath`, `filters` (`{name,
/// extensions}`) and `properties` (`openFile`, `openDirectory`, `multiSelections`).
pub fn start(request_id: u32, kind: DialogKind, options: &Value, parent: Option<&Window>) -> DialogTask {
    let mut dialog = AsyncFileDialog::new();
    if let Some(title) = options.get("title").and_then(Value::as_str) {
        dialog = dialog.set_title(title);
    }
    if let Some(default) = options.get("defaultPath").and_then(Value::as_str) {
        let path = Path::new(default);
        match kind {
            DialogKind::Save if !default.ends_with(['/', '\\']) && !path.is_dir() => {
                if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    dialog = dialog.set_file_name(name);
                }
            }
            _ => dialog = dialog.set_directory(path),
        }
    }
    if let Some(filters) = options.get("filters").and_then(Value::as_array) {
        for filter in filters {
            let name = filter.get("name").and_then(Value::as_str).unwrap_or("");
            let extensions: Vec<&str> = filter
                .get("extensions")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).filter(|e| *e != "*").collect())
                .unwrap_or_default();
            if !extensions.is_empty() {
                dialog = dialog.add_filter(name, &extensions);
            }
        }
    }
    if let Some(window) = parent {
        dialog = dialog.set_parent(window);
    }
    let has = |p: &str| {
        options
            .get("properties")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(p)))
    };
    let (directory, multiple) = (has("openDirectory"), has("multiSelections"));
    let future: Pin<Box<dyn Future<Output = UiEvent>>> = Box::pin(async move {
        match kind {
            DialogKind::Save => {
                let picked = dialog.save_file().await;
                UiEvent::DialogResult {
                    request_id,
                    canceled: picked.is_none(),
                    file_paths: Vec::new(),
                    file_path: picked.map(|f| f.path().to_string_lossy().into_owned()),
                }
            }
            DialogKind::Open => {
                let picked: Option<Vec<PathBuf>> = match (directory, multiple) {
                    (true, true) => dialog
                        .pick_folders()
                        .await
                        .map(|v| v.into_iter().map(|f| f.path().to_path_buf()).collect()),
                    (true, false) => dialog.pick_folder().await.map(|f| vec![f.path().to_path_buf()]),
                    (false, true) => dialog
                        .pick_files()
                        .await
                        .map(|v| v.into_iter().map(|f| f.path().to_path_buf()).collect()),
                    (false, false) => dialog.pick_file().await.map(|f| vec![f.path().to_path_buf()]),
                };
                UiEvent::DialogResult {
                    request_id,
                    canceled: picked.is_none(),
                    file_paths: picked.map(paths).unwrap_or_default(),
                    file_path: None,
                }
            }
        }
    });
    DialogTask { request_id, future }
}
