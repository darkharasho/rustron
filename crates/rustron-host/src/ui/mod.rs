//! The UI thread's side of the command/event protocol: windows, webviews, input, dialogs. It
//! never waits on the JS thread: commands are drained with `try_recv`, events are sent without
//! blocking. Two drivers run it: winit (`launcher::run_headed`) and a plain loop (`--headless`).

pub mod dialog;
pub mod frame;
pub mod input;
pub mod window;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;
use std::task::Waker;
use std::time::{Duration, Instant};

use rustron_electron::{
    Bounds, DialogKind, EditCommand, RendererConfig, Scheme, UiCommand, UiEvent, UiHandle, WindowOp,
};
use serde_json::Value;
use servo::EventLoopWaker;
use url::Url;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
use winit::event::{ElementState, Ime, KeyEvent, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{CursorIcon, Fullscreen, WindowId};

use crate::engine::{
    EngineEvent, EngineOptions, ImeInput, Input, Mods, ServoEngine, WebEngine, WebviewConfig,
};
use crate::transport::{new_nonce, ConsoleTransport, Inbound, Transport};
use dialog::DialogTask;
use window::{Surface, Win};

pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
struct FnWaker(Wake);

impl EventLoopWaker for FnWaker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        (self.0)();
    }
}

struct WakeAdapter(Wake);

impl std::task::Wake for WakeAdapter {
    fn wake(self: Arc<Self>) {
        (self.0)();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Headed,
    Headless,
}

pub struct UiOptions {
    pub mode: Mode,
    pub app_dir: PathBuf,
    pub user_data: PathBuf,
    /// `--test-input <json>`: a key to inject after the first page has loaded.
    pub test_input: Option<Value>,
}

struct Pending {
    target: crate::engine::RenderTarget,
    size: winit::dpi::PhysicalSize<u32>,
    config: WebviewConfig,
    since: Instant,
}

pub struct Ui {
    opts: UiOptions,
    handle: Option<UiHandle>,
    wake: Wake,
    waker: Waker,
    transport: ConsoleTransport,
    schemes: Vec<Scheme>,
    engine: Option<Box<dyn WebEngine>>,
    windows: HashMap<u32, Win>,
    by_contents: HashMap<u32, u32>,
    by_winit: HashMap<WindowId, u32>,
    dialogs: Vec<DialogTask>,
    /// Windows whose page isn't created yet: it is made with its first URL (see
    /// `WebEngine::create_webview`), or blank after a short wait.
    pending: HashMap<u32, Pending>,
    quit: Option<i32>,
    forged: u32,
    test_input_at: Option<Instant>,
    app_dir_canonical: PathBuf,
}

impl Ui {
    pub fn new(opts: UiOptions, handle: UiHandle, wake: Wake) -> Self {
        let app_dir_canonical = dunce::canonicalize(&opts.app_dir).unwrap_or_else(|_| opts.app_dir.clone());
        Ui {
            opts,
            handle: Some(handle),
            waker: Waker::from(Arc::new(WakeAdapter(wake.clone()))),
            wake,
            transport: ConsoleTransport,
            schemes: Vec::new(),
            engine: None,
            windows: HashMap::new(),
            by_contents: HashMap::new(),
            by_winit: HashMap::new(),
            dialogs: Vec::new(),
            pending: HashMap::new(),
            quit: None,
            forged: 0,
            test_input_at: None,
            app_dir_canonical,
        }
    }

    /// `Some(code)` once the app has quit (or its JS side is gone).
    pub fn quit_code(&self) -> Option<i32> {
        self.quit
    }

    /// IPC lines dropped for carrying the wrong nonce.
    pub fn forged_count(&self) -> u32 {
        self.forged
    }

    fn emit(&self, event: UiEvent) {
        if let Some(handle) = &self.handle {
            let _ = handle.events.send(event);
        }
    }

    /// Runs what has been queued: commands from JS, engine events, dialogs, deliveries.
    pub fn pump(&mut self, event_loop: Option<&ActiveEventLoop>) {
        loop {
            let next = match &self.handle {
                Some(handle) => handle.commands.try_recv(),
                None => Err(TryRecvError::Empty),
            };
            match next {
                Ok(command) => self.command(command, event_loop),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // The JS side ended without a `quit`.
                    self.quit.get_or_insert(0);
                    break;
                }
            }
        }
        self.drive();
    }

    /// Spins the engine and handles what it reported.
    pub fn drive(&mut self) {
        // Handling an event can queue more work (a paint, a delivery), so go round until quiet.
        for _ in 0..8 {
            let Some(engine) = self.engine.as_mut() else { break };
            engine.spin();
            let events = engine.take_events();
            if events.is_empty() {
                break;
            }
            for event in events {
                self.engine_event(event);
            }
        }
        let stale: Vec<u32> = self
            .pending
            .iter()
            .filter(|(_, p)| p.since.elapsed() > Duration::from_millis(150))
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.build_page(id, None);
        }
        self.poll_dialogs();
        self.flush_deliveries();
        self.run_test_input();
    }

    // ------------------------------------------------------------ commands

    fn command(&mut self, command: UiCommand, event_loop: Option<&ActiveEventLoop>) {
        if std::env::var_os("RUSTRON_DEBUG_EVENTS").is_some() {
            eprintln!("rustron-host: command {command:?}");
        }
        match command {
            UiCommand::RegisterSchemes { schemes } => self.schemes = schemes,
            UiCommand::Start {} => self.start(),
            UiCommand::CreateWindow { id, web_contents_id, options, preload } => {
                if let Err(err) = self.create_window(event_loop, id, web_contents_id, &options, preload) {
                    eprintln!("rustron-host: creating a window failed: {err:#}");
                }
            }
            UiCommand::LoadUrl { web_contents_id, url } => match self.resolve_url(&url) {
                Ok(url) => {
                    if self.pending.contains_key(&web_contents_id) {
                        self.build_page(web_contents_id, Some(url));
                    } else if let Some(engine) = self.engine.as_mut() {
                        engine.load(web_contents_id, url);
                    }
                }
                Err(err) => eprintln!("rustron-host: cannot load {url}: {err}"),
            },
            UiCommand::WindowOp { id, op } => self.window_op(id, op),
            UiCommand::SetFullScreen { id, on } => {
                if let Some(win) = self.windows.get_mut(&id) {
                    match win.window() {
                        Some(w) => w.set_fullscreen(on.then_some(Fullscreen::Borderless(None))),
                        None => win.mirror.full_screen = on,
                    }
                }
                self.report(id);
            }
            UiCommand::SetTitle { id, title } => {
                if let Some(w) = self.windows.get(&id).and_then(Win::window) {
                    w.set_title(&title);
                }
            }
            UiCommand::SetBounds { id, bounds } => self.set_bounds(id, bounds),
            UiCommand::SetMinimumSize { id, width, height } => {
                if let Some(w) = self.windows.get(&id).and_then(Win::window) {
                    let min = (width > 0 || height > 0)
                        .then(|| LogicalSize::new(width.max(0) as f64, height.max(0) as f64));
                    w.set_min_inner_size(min);
                }
            }
            UiCommand::IpcSend { web_contents_id, payload } => {
                if let Some(win) = self.contents_window(web_contents_id) {
                    win.queue.push(payload);
                }
            }
            UiCommand::EditCommand { web_contents_id, command } => self.edit(web_contents_id, command),
            UiCommand::NavigationReply { request_id, allow } => {
                if let Some(engine) = self.engine.as_mut() {
                    engine.reply_navigation(request_id, allow);
                }
            }
            UiCommand::WindowOpenReply { request_id, allow } => {
                if let Some(engine) = self.engine.as_mut() {
                    engine.reply_window_open(request_id, allow);
                }
            }
            UiCommand::ProtocolResponse { request_id, status, headers, body } => {
                if let Some(engine) = self.engine.as_mut() {
                    engine.reply_protocol(request_id, status, headers, body);
                }
            }
            UiCommand::ShowDialog { request_id, window_id, kind, options } => {
                self.show_dialog(request_id, window_id, kind, &options)
            }
            UiCommand::Quit { code } => {
                self.quit = Some(code);
            }
        }
    }

    fn start(&mut self) {
        let options = EngineOptions {
            app_dir: self.opts.app_dir.clone(),
            user_data: self.opts.user_data.clone(),
            schemes: self.schemes.clone(),
        };
        match ServoEngine::new(options, Box::new(FnWaker(self.wake.clone()))) {
            Ok(engine) => {
                self.engine = Some(Box::new(engine));
                self.emit(UiEvent::Ready {});
            }
            Err(err) => {
                eprintln!("rustron-host: starting the engine failed: {err:#}");
                self.quit = Some(1);
            }
        }
    }

    fn contents_window(&mut self, web_contents_id: u32) -> Option<&mut Win> {
        let id = *self.by_contents.get(&web_contents_id)?;
        self.windows.get_mut(&id)
    }

    /// `file:` URLs inside the app directory load through the app protocol (decision D6).
    fn resolve_url(&self, text: &str) -> Result<Url, String> {
        let url = Url::parse(text).map_err(|e| e.to_string())?;
        if url.scheme() != "file" {
            return Ok(url);
        }
        let path = url.to_file_path().map_err(|_| "not a local path".to_owned())?;
        let path = dunce::canonicalize(&path).unwrap_or(path);
        let relative = path
            .strip_prefix(&self.app_dir_canonical)
            .map_err(|_| format!("ERR_FILE_NOT_FOUND: {} is outside the app directory", path.display()))?;
        let mut app = Url::parse(&format!("{}://{}/", crate::app_protocol::SCHEME, crate::app_protocol::HOST))
            .map_err(|e| e.to_string())?;
        {
            let mut segments = app.path_segments_mut().map_err(|_| "bad app url".to_owned())?;
            segments.clear();
            for part in relative.components() {
                segments.push(&part.as_os_str().to_string_lossy());
            }
        }
        app.set_query(url.query());
        app.set_fragment(url.fragment());
        Ok(app)
    }

    fn create_window(
        &mut self,
        event_loop: Option<&ActiveEventLoop>,
        id: u32,
        web_contents_id: u32,
        options: &Value,
        preload: Option<String>,
    ) -> anyhow::Result<()> {
        if self.engine.is_none() {
            anyhow::bail!("the engine has not started");
        }
        let frameless = window::is_frameless(options);
        let mirror = window::initial_mirror(options);
        let surface = match (self.opts.mode, event_loop) {
            (Mode::Headed, Some(el)) => window::create_headed(el, options, &mirror, frameless)?,
            (Mode::Headed, None) => anyhow::bail!("a window needs the event loop"),
            (Mode::Headless, _) => window::create_headless(&mirror)?,
        };
        let preload = preload.and_then(|path| match std::fs::read_to_string(&path) {
            Ok(source) => Some((PathBuf::from(path), source)),
            Err(err) => {
                eprintln!("Unable to load preload script: {path}: {err}");
                None
            }
        });
        let nonce = new_nonce();
        let user_script = self.transport.user_script(&RendererConfig {
            nonce: nonce.clone(),
            web_contents_id,
            preload,
            platform: platform(),
            frameless,
        });
        let win = Win {
            id,
            web_contents_id,
            surface,
            nonce,
            frameless,
            resizable: options.get("resizable").and_then(Value::as_bool) != Some(false),
            mirror,
            reported: None,
            first_frame: false,
            ready: false,
            queue: Vec::new(),
            cursor: (0.0, 0.0),
            modifiers: Default::default(),
            edge: None,
            page_cursor: None,
        };
        let size = win.physical_size();
        let scale = win.scale() as f32;
        if let Some(w) = win.window() {
            self.by_winit.insert(w.id(), id);
        }
        self.pending.insert(
            web_contents_id,
            Pending {
                target: win.target(),
                size,
                config: WebviewConfig { nonce: win.nonce.clone(), user_script, scale_factor: scale },
                since: Instant::now(),
            },
        );
        // A window that never loads anything still gets its (blank) page.
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(170));
            wake();
        });
        self.by_contents.insert(web_contents_id, id);
        self.windows.insert(id, win);
        self.report(id);
        Ok(())
    }

    /// Makes the page of a window, loading `url` if there is one.
    fn build_page(&mut self, web_contents_id: u32, url: Option<Url>) {
        let Some(pending) = self.pending.remove(&web_contents_id) else { return };
        let Some(engine) = self.engine.as_mut() else { return };
        engine.create_webview(web_contents_id, pending.target, pending.size, pending.config, url);
        if self.opts.mode == Mode::Headless {
            // No window system to give the page focus.
            engine.set_focused(web_contents_id, true);
        }
    }

    fn window_op(&mut self, id: u32, op: WindowOp) {
        if matches!(op, WindowOp::Close | WindowOp::Destroy) {
            self.destroy_window(id);
            return;
        }
        let Some(win) = self.windows.get_mut(&id) else { return };
        match (&win.surface, op) {
            (Surface::Headed { window, .. }, op) => match op {
                WindowOp::Show => {
                    window.set_visible(true);
                    window.set_minimized(false);
                    window.focus_window();
                    win.mirror.visible = true;
                    win.mirror.focused = true;
                }
                WindowOp::Hide => {
                    window.set_visible(false);
                    win.mirror.visible = false;
                    win.mirror.focused = false;
                }
                WindowOp::Focus => window.focus_window(),
                WindowOp::Blur => win.mirror.focused = false,
                WindowOp::Minimize => window.set_minimized(true),
                WindowOp::Maximize => window.set_maximized(true),
                WindowOp::Unmaximize => window.set_maximized(false),
                WindowOp::Restore => {
                    if window.is_minimized().unwrap_or(false) {
                        window.set_minimized(false);
                    } else {
                        window.set_maximized(false);
                    }
                }
                WindowOp::Close | WindowOp::Destroy => {}
            },
            (Surface::Headless { .. }, op) => {
                let m = &mut win.mirror;
                match op {
                    WindowOp::Show => {
                        m.visible = true;
                        m.focused = true;
                    }
                    WindowOp::Hide => {
                        m.visible = false;
                        m.focused = false;
                    }
                    WindowOp::Focus => m.focused = true,
                    WindowOp::Blur => m.focused = false,
                    WindowOp::Minimize => m.minimized = true,
                    WindowOp::Maximize => m.maximized = true,
                    WindowOp::Unmaximize => m.maximized = false,
                    WindowOp::Restore => {
                        if m.minimized {
                            m.minimized = false;
                        } else {
                            m.maximized = false;
                        }
                    }
                    WindowOp::Close | WindowOp::Destroy => {}
                }
            }
        }
        self.report(id);
    }

    fn destroy_window(&mut self, id: u32) {
        if let Some(win) = self.windows.remove(&id) {
            if let Some(w) = win.window() {
                self.by_winit.remove(&w.id());
            }
            self.by_contents.remove(&win.web_contents_id);
            // The webview first, then the window it draws into.
            self.pending.remove(&win.web_contents_id);
            if let Some(engine) = self.engine.as_mut() {
                engine.close(win.web_contents_id);
            }
            drop(win);
        }
        self.emit(UiEvent::Closed { id });
    }

    fn set_bounds(&mut self, id: u32, bounds: Bounds) {
        if let Some(win) = self.windows.get_mut(&id) {
            match win.window() {
                Some(w) => {
                    let _ = w.request_inner_size(LogicalSize::new(bounds.width as f64, bounds.height as f64));
                    w.set_outer_position(LogicalPosition::new(bounds.x as f64, bounds.y as f64));
                }
                None => win.mirror.bounds = bounds,
            }
        }
        self.report(id);
    }

    fn edit(&mut self, web_contents_id: u32, command: EditCommand) {
        if let Some(engine) = self.engine.as_mut() {
            engine.edit(web_contents_id, command);
        }
    }

    fn show_dialog(&mut self, request_id: u32, window_id: Option<u32>, kind: DialogKind, options: &Value) {
        if let Some(result) = dialog::fake_result(request_id) {
            self.emit(result);
            return;
        }
        if self.opts.mode == Mode::Headless {
            self.emit(dialog::cancelled(request_id));
            return;
        }
        let parent = window_id.and_then(|id| self.windows.get(&id)).and_then(Win::window).cloned();
        self.dialogs.push(dialog::start(request_id, kind, options, parent.as_deref()));
    }

    fn poll_dialogs(&mut self) {
        let waker = self.waker.clone();
        let mut done = Vec::new();
        self.dialogs.retain_mut(|task| match task.poll(&waker) {
            Some(event) => {
                done.push(event);
                false
            }
            None => true,
        });
        for event in done {
            self.emit(event);
        }
    }

    /// Sends `windowState` when the window differs from what JS was last told.
    fn report(&mut self, id: u32) {
        let Some(win) = self.windows.get_mut(&id) else { return };
        let snapshot = win.snapshot();
        if win.reported.as_ref() == Some(&snapshot) {
            return;
        }
        let event = win.state_event(&snapshot);
        win.reported = Some(snapshot);
        self.emit(event);
    }

    /// One `evaluate_javascript` per page per turn, for everything queued for it.
    fn flush_deliveries(&mut self) {
        let Some(engine) = self.engine.as_mut() else { return };
        for win in self.windows.values_mut() {
            if win.ready && !win.queue.is_empty() {
                let texts = std::mem::take(&mut win.queue);
                engine.eval(win.web_contents_id, self.transport.deliver_script(&win.nonce, &texts));
            }
        }
    }

    // ------------------------------------------------------------ engine events

    fn engine_event(&mut self, event: EngineEvent) {
        if std::env::var_os("RUSTRON_DEBUG_EVENTS").is_some() {
            eprintln!("rustron-host: engine event {event:?}");
        }
        match event {
            EngineEvent::LoadStarted { id } => {
                if let Some(win) = self.contents_window(id) {
                    win.ready = false;
                    win.first_frame = false;
                }
                self.emit(UiEvent::DidStartLoading { web_contents_id: id });
            }
            EngineEvent::LoadComplete { id } => {
                self.emit(UiEvent::DomReady { web_contents_id: id });
                self.emit(UiEvent::DidFinishLoad { web_contents_id: id });
                if self.opts.test_input.is_some() && self.test_input_at.is_none() {
                    self.test_input_at = Some(Instant::now() + Duration::from_millis(300));
                }
            }
            EngineEvent::Title { id, title } => {
                self.emit(UiEvent::TitleChanged { web_contents_id: id, title });
            }
            EngineEvent::Console { id, level, message } => self.console(id, level, message),
            EngineEvent::FrameReady { id } => self.frame_ready(id),
            EngineEvent::Cursor { id, icon } => {
                if let Some(win) = self.contents_window(id) {
                    win.page_cursor = icon;
                    if win.edge.is_none() {
                        if let Some(w) = win.window() {
                            match icon {
                                Some(icon) => {
                                    w.set_cursor(icon);
                                    w.set_cursor_visible(true);
                                }
                                None => w.set_cursor_visible(false),
                            }
                        }
                    }
                }
            }
            EngineEvent::Crashed { id, reason } => {
                eprintln!("rustron-host: the renderer of web contents {id} crashed: {reason}");
                self.emit(UiEvent::RendererGone { web_contents_id: id, reason: "crashed".into(), exit_code: 0 });
            }
            EngineEvent::Navigation { id, request_id, url } => {
                self.emit(UiEvent::Navigation { request_id, web_contents_id: id, url });
            }
            EngineEvent::WindowOpen { id, request_id, url } => self.emit(UiEvent::WindowOpen {
                request_id,
                web_contents_id: id,
                url,
                frame_name: String::new(),
                features: String::new(),
            }),
            EngineEvent::ProtocolRequest { request_id, url, method, headers } => {
                self.emit(UiEvent::ProtocolRequest { request_id, url, method, headers });
            }
            EngineEvent::Ime { id, area } => {
                if let Some(w) = self.contents_window(id).and_then(|w| w.window().cloned()) {
                    match area {
                        Some((x, y, width, height)) => {
                            w.set_ime_allowed(true);
                            w.set_ime_cursor_area(
                                LogicalPosition::new(x as f64, y as f64),
                                LogicalSize::new(width as f64, height as f64),
                            );
                        }
                        None => w.set_ime_allowed(false),
                    }
                }
            }
        }
    }

    fn console(&mut self, id: u32, level: String, message: String) {
        let Some(nonce) = self.contents_window(id).map(|w| w.nonce.clone()) else { return };
        let parsed = self.transport.parse_console(&nonce, &message);
        match parsed {
            Inbound::Ipc(payload) => self.emit(UiEvent::Ipc { web_contents_id: id, payload }),
            Inbound::Hello => {
                if let Some(win) = self.contents_window(id) {
                    win.ready = true;
                }
            }
            Inbound::Drag => {
                if let Some(w) = self.contents_window(id).and_then(|w| w.window().cloned()) {
                    let _ = w.drag_window();
                }
            }
            Inbound::ToggleMaximize => {
                if let Some(w) = self.contents_window(id).and_then(|w| w.window().cloned()) {
                    w.set_maximized(!w.is_maximized());
                }
            }
            Inbound::Forged => self.forged += 1,
            Inbound::Console => {
                self.emit(UiEvent::ConsoleMessage { web_contents_id: id, level, message });
            }
        }
    }

    fn frame_ready(&mut self, id: u32) {
        let mode = self.opts.mode;
        let Some(win) = self.contents_window(id) else { return };
        let first = !win.first_frame;
        win.first_frame = true;
        let visible = win.mirror.visible;
        match (mode, win.window().cloned()) {
            (Mode::Headed, Some(w)) => {
                if visible {
                    w.request_redraw();
                }
            }
            _ => {
                if let Some(engine) = self.engine.as_mut() {
                    engine.paint(id);
                }
            }
        }
        // Review Focus 1: the first frame is reported even if the window is hidden or unmapped.
        if first {
            self.emit(UiEvent::FirstFrame { web_contents_id: id });
        }
    }

    // ------------------------------------------------------------ input

    fn key(&mut self, web_contents_id: u32, pressed: bool, key: String, code: String, location: u8, mods: Mods, repeat: bool) {
        if let Some(engine) = self.engine.as_mut() {
            engine.input(
                web_contents_id,
                Input::Key { pressed, key: key.clone(), code: code.clone(), location, mods, repeat },
            );
        }
        // After the key reached the page, so `preventDefault()` could change nothing anyway.
        self.emit(UiEvent::BeforeInput {
            web_contents_id,
            input: input::electron_input(pressed, &key, &code, mods, repeat),
        });
    }

    fn run_test_input(&mut self) {
        let Some(at) = self.test_input_at else { return };
        if Instant::now() < at {
            return;
        }
        self.test_input_at = None;
        let Some(spec) = self.opts.test_input.take() else { return };
        let Some(web_contents_id) = self.windows.values().map(|w| w.web_contents_id).min() else { return };
        let text = |k: &str| spec.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let flag = |k: &str| spec.get(k).and_then(Value::as_bool).unwrap_or(false);
        let mods = Mods { shift: flag("shift"), control: flag("ctrl"), alt: flag("alt"), meta: flag("meta") };
        for pressed in [true, false] {
            self.key(web_contents_id, pressed, text("key"), text("code"), 0, mods, false);
        }
    }

    /// Paints a headed window (from `RedrawRequested`).
    fn redraw(&mut self, id: u32) {
        let Some(win) = self.windows.get(&id) else { return };
        if let Some(engine) = self.engine.as_mut() {
            engine.paint(win.web_contents_id);
        }
    }

    /// One winit window event.
    pub fn window_event(&mut self, event_loop: &ActiveEventLoop, window: WindowId, event: WindowEvent) {
        let Some(&id) = self.by_winit.get(&window) else { return };
        let Some(win) = self.windows.get_mut(&id) else { return };
        let wc = win.web_contents_id;
        match event {
            WindowEvent::CloseRequested => self.emit(UiEvent::CloseRequested { id }),
            WindowEvent::RedrawRequested => self.redraw(id),
            WindowEvent::Resized(size) => {
                if let Some(engine) = self.engine.as_mut() {
                    engine.resize(wc, size);
                }
                self.report(id);
            }
            WindowEvent::Moved(_) => self.report(id),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(engine) = self.engine.as_mut() {
                    engine.set_scale_factor(wc, scale_factor as f32);
                }
            }
            WindowEvent::Focused(focused) => {
                win.mirror.focused = focused;
                if let Some(engine) = self.engine.as_mut() {
                    engine.set_focused(wc, focused);
                }
                self.report(id);
            }
            WindowEvent::ModifiersChanged(m) => win.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => self.cursor_moved(id, position),
            WindowEvent::CursorLeft { .. } => {
                if let Some(engine) = self.engine.as_mut() {
                    engine.input(wc, Input::MouseLeft);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                if pressed && win.frameless && win.resizable && button == winit::event::MouseButton::Left {
                    if let (Some(dir), Some(w)) = (win.edge, win.window()) {
                        // The page never sees a press on the frame's edge.
                        let _ = w.drag_resize_window(dir);
                        return;
                    }
                }
                let (x, y) = (win.cursor.0 as f32, win.cursor.1 as f32);
                if let Some(engine) = self.engine.as_mut() {
                    engine.input(wc, Input::MouseButton { pressed, button: input::button(button), x, y });
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy, lines) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x as f64, y as f64, true),
                    MouseScrollDelta::PixelDelta(p) => (p.x, p.y, false),
                };
                let (x, y) = (win.cursor.0 as f32, win.cursor.1 as f32);
                let mods = input::mods(win.modifiers);
                if let Some(engine) = self.engine.as_mut() {
                    engine.input(wc, Input::Wheel { dx, dy, lines, x, y, mods });
                }
            }
            WindowEvent::KeyboardInput { event: key_event, is_synthetic: false, .. } => {
                let mods = input::mods(win.modifiers);
                let KeyEvent { .. } = key_event;
                let info = input::key_info(&key_event);
                self.key(wc, info.pressed, info.key, info.code, info.location, mods, info.repeat);
            }
            WindowEvent::Ime(ime) => {
                let input = match ime {
                    Ime::Enabled => ImeInput::Start,
                    Ime::Preedit(text, _) => ImeInput::Preedit(text),
                    Ime::Commit(text) => ImeInput::Commit(text),
                    Ime::Disabled => ImeInput::Dismissed,
                };
                if let Some(engine) = self.engine.as_mut() {
                    engine.input(wc, Input::Ime(input));
                }
            }
            _ => {}
        }
        let _ = event_loop;
        self.drive();
    }

    fn cursor_moved(&mut self, id: u32, position: PhysicalPosition<f64>) {
        let Some(win) = self.windows.get_mut(&id) else { return };
        win.cursor = (position.x, position.y);
        let size = win.physical_size();
        let edge = if win.frameless && win.resizable {
            frame::edge_at(position.x, position.y, size.width as f64, size.height as f64, win.scale())
        } else {
            None
        };
        if edge != win.edge {
            win.edge = edge;
            if let Some(w) = win.window() {
                match edge {
                    Some(dir) => w.set_cursor(frame::resize_cursor(dir)),
                    None => w.set_cursor(win.page_cursor.unwrap_or(CursorIcon::Default)),
                }
            }
        }
        if edge.is_some() {
            return;
        }
        let wc = win.web_contents_id;
        if let Some(engine) = self.engine.as_mut() {
            engine.input(wc, Input::MouseMove { x: position.x as f32, y: position.y as f32 });
        }
    }

    /// Closes every page and ends the JS side's event stream. The engine stays up until
    /// [`Ui::drop_engine`], so the caller can settle the exit code first.
    pub fn shutdown(&mut self) {
        let ids: Vec<u32> = self.windows.values().map(|w| w.web_contents_id).collect();
        if let Some(engine) = self.engine.as_mut() {
            for id in ids {
                engine.close(id);
            }
        }
        self.pending.clear();
        // Ends the JS side's event stream.
        self.handle = None;
    }

    /// Shuts the engine down, then drops the windows: the content processes end with it.
    pub fn drop_engine(&mut self) {
        self.engine = None;
        self.windows.clear();
        self.by_winit.clear();
        self.by_contents.clear();
    }
}

fn platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}
