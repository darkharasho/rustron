//! `rustron-host <app-dir> [app args...]`: runs an Electron app. Main-process JS runs on its own
//! thread (decision D1); this thread runs the UI (winit and Servo, or a plain loop with
//! `--headless`) and never waits on it.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use rustron_electron::{channel, run_main_process, AppSpec};
use serde_json::Value;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::WindowId;

use crate::ui::{Mode, Ui, UiOptions, Wake};

pub const USAGE: &str = "usage: rustron-host [--headless] <app-dir> [app args...]";

pub struct Args {
    pub headless: bool,
    pub app_dir: PathBuf,
    pub app_args: Vec<String>,
    pub test_input: Option<Value>,
}

/// `[--headless] [--test-input <json>] <app-dir> [app args...]`; everything after the app
/// directory belongs to the app.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = args.into_iter();
    let (mut headless, mut test_input) = (false, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--headless" => headless = true,
            "--test-input" => {
                let text = args.next().ok_or("--test-input needs a value")?;
                test_input = Some(serde_json::from_str(&text).map_err(|e| format!("bad --test-input: {e}"))?);
            }
            flag if flag.starts_with("--") => return Err(format!("unknown argument {flag:?}")),
            _ => {
                return Ok(Args { headless, app_dir: PathBuf::from(arg), app_args: args.collect(), test_input });
            }
        }
    }
    Err("an app directory is required".into())
}

/// The app's data directory: `<config home>/<productName or name>`, as `app.getPath('userData')`.
fn user_data_dir(app_dir: &Path) -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }
    .unwrap_or_else(std::env::temp_dir);
    let manifest: Option<Value> = std::fs::read_to_string(app_dir.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let name = manifest
        .as_ref()
        .and_then(|m| m.get("productName").or_else(|| m.get("name")))
        .and_then(Value::as_str)
        .unwrap_or("Electron")
        .to_owned();
    base.join(name)
}

/// Runs the app to its exit code.
pub fn run(args: Args) -> anyhow::Result<i32> {
    let app_dir = dunce::canonicalize(&args.app_dir).with_context(|| format!("app dir {}", args.app_dir.display()))?;
    let ui_options = UiOptions {
        mode: if args.headless { Mode::Headless } else { Mode::Headed },
        user_data: user_data_dir(&app_dir),
        app_dir: app_dir.clone(),
        test_input: args.test_input,
    };
    let spec = AppSpec {
        app_dir,
        argv: args.app_args,
        exec_path: std::env::current_exe().unwrap_or_default(),
        cwd: std::env::current_dir().unwrap_or_default(),
    };
    if args.headless {
        run_headless(ui_options, spec)
    } else {
        run_headed(ui_options, spec)
    }
}

/// Starts main-process JS on its own thread. `wake` is called after every command and when the
/// thread ends.
fn spawn_js(spec: AppSpec, wake: Wake) -> (std::thread::JoinHandle<anyhow::Result<i32>>, rustron_electron::UiHandle) {
    let wake_cmd = wake.clone();
    let (port, handle) = channel(Box::new(move || wake_cmd()));
    let thread = std::thread::Builder::new()
        .name("main-js".into())
        .spawn(move || {
            let result = run_main_process(spec, port);
            wake();
            result
        })
        .expect("spawning the main-process JS thread");
    (thread, handle)
}

fn finish(ui_quit: Option<i32>, js: std::thread::JoinHandle<anyhow::Result<i32>>) -> anyhow::Result<i32> {
    match js.join() {
        Ok(Ok(code)) => Ok(code),
        Ok(Err(err)) => Err(err),
        Err(_) => Ok(ui_quit.unwrap_or(1)),
    }
}

fn run_headless(options: UiOptions, spec: AppSpec) -> anyhow::Result<i32> {
    let (tx, rx) = mpsc::channel::<()>();
    let tx = Mutex::new(tx);
    let wake: Wake = Arc::new(move || {
        let _ = tx.lock().map(|tx| tx.send(()));
    });
    let (js, handle) = spawn_js(spec, wake.clone());
    let mut ui = Ui::new(options, handle, wake);
    let code = loop {
        let _ = rx.recv_timeout(Duration::from_millis(10));
        ui.pump(None);
        if let Some(code) = ui.quit_code() {
            break code;
        }
    };
    ui.shutdown();
    let result = finish(Some(code), js);
    end(ui, result)
}

/// Shuts the engine down once the exit code is settled (see `ipc_shutdown_guard`).
fn end(mut ui: Ui, result: anyhow::Result<i32>) -> anyhow::Result<i32> {
    let code = match &result {
        Ok(code) => (*code).clamp(0, 255),
        Err(_) => 1,
    };
    crate::ipc_shutdown_guard::arm(code);
    ui.drop_engine();
    drop(ui);
    result
}

#[derive(Debug)]
struct UserWake;

struct HeadedApp {
    ui: Option<Ui>,
    quit: Option<i32>,
}

impl HeadedApp {
    fn after(&mut self, event_loop: &ActiveEventLoop) {
        if self.quit.is_some() {
            return;
        }
        if let Some(code) = self.ui.as_ref().and_then(Ui::quit_code) {
            self.quit = Some(code);
            if let Some(ui) = self.ui.as_mut() {
                ui.shutdown();
            }
            event_loop.exit();
        }
    }
}

impl ApplicationHandler<UserWake> for HeadedApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn user_event(&mut self, event_loop: &ActiveEventLoop, _event: UserWake) {
        if self.quit.is_none() {
            if let Some(ui) = self.ui.as_mut() {
                ui.pump(Some(event_loop));
            }
        }
        self.after(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, window: WindowId, event: WindowEvent) {
        if self.quit.is_none() {
            if let Some(ui) = self.ui.as_mut() {
                ui.window_event(event_loop, window, event);
            }
        }
        self.after(event_loop);
    }
}

fn run_headed(options: UiOptions, spec: AppSpec) -> anyhow::Result<i32> {
    let event_loop = EventLoop::<UserWake>::with_user_event().build().context("creating the event loop failed")?;
    let proxy = event_loop.create_proxy();
    let wake: Wake = Arc::new(move || {
        let _ = proxy.send_event(UserWake);
    });
    let (js, handle) = spawn_js(spec, wake.clone());
    let mut app = HeadedApp { ui: Some(Ui::new(options, handle, wake)), quit: None };
    event_loop.run_app(&mut app).context("event loop failed")?;
    let result = finish(app.quit, js);
    match app.ui.take() {
        Some(ui) => end(ui, result),
        None => result,
    }
}
