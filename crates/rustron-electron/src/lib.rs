//! Electron's main-process API on `rustron-js`, with no web engine in it.
//!
//! The `electron` module (JavaScript under `js/`) talks to a UI through [`UiCommand`]s and
//! [`UiEvent`]s over a [`channel`]; a host implements the UI side. `rustron-electron-test` runs a
//! main script against [`fake::FakeUi`].

#![allow(clippy::result_large_err)]

pub mod fake;
mod ops;
mod port;
mod protocol;

use std::path::PathBuf;

use anyhow::Context;
use rustron_js::{ErrorPolicy, Extension, MainEntry, OpRegistry, Runtime, RuntimeOptions};

pub use port::{channel, UiHandle, UiPort};
pub use protocol::*;

include!(concat!(env!("OUT_DIR"), "/js_sources.rs"));

/// What a main process needs to know about the app it runs.
#[derive(Clone, Debug)]
pub struct AppSpec {
    pub app_dir: PathBuf,
    /// Arguments after the app directory.
    pub argv: Vec<String>,
    pub exec_path: PathBuf,
    pub cwd: PathBuf,
}

/// The `electron` extension for a `rustron_js::Runtime`: ops, JS sources, the `electron` built-in
/// and the setup script that starts the event pump.
pub fn extension() -> Extension {
    let mut registry = OpRegistry::new();
    ops::ui::register(&mut registry);
    Extension {
        ops: registry,
        sources: JS_SOURCES,
        builtins: &[("electron", "electron/index.js")],
        setup: Some("electron/setup.js"),
    }
}

/// Runs the app in `spec.app_dir`: the script named by its `package.json` `main`.
pub fn run_main_process(spec: AppSpec, port: UiPort) -> anyhow::Result<i32> {
    let manifest = spec.app_dir.join("package.json");
    let text = std::fs::read_to_string(&manifest)
        .with_context(|| format!("reading {}", manifest.display()))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", manifest.display()))?;
    let main = json
        .get("main")
        .and_then(|m| m.as_str())
        .unwrap_or("index.js");
    let entry = spec.app_dir.join(main);
    run_script(spec, entry, port)
}

/// Runs `entry` as the main script (what `rustron-electron-test` does with a test file). Returns
/// the exit code after the app quits.
pub fn run_script(spec: AppSpec, entry: PathBuf, port: UiPort) -> anyhow::Result<i32> {
    let options = RuntimeOptions {
        argv: spec.argv,
        exec_path: spec.exec_path,
        cwd: spec.cwd,
        errors: ErrorPolicy::Electron,
    };
    let mut runtime = Runtime::with_extensions(options, vec![extension()])?;
    ops::ui::install(&mut runtime, port);
    runtime.run_main(MainEntry::File(entry))
}
