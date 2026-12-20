//! The Servo implementation of [`WebEngine`]. Every Servo type in the host's app-launching path
//! lives here. Servo runs in multiprocess mode (decision D2): one content process per window.
//! Loads of `app://app/...` are served from the app directory (`AppProtocol`); loads of schemes
//! the app registered as privileged are held until main-process JS answers.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::{self, Future};
use std::pin::Pin;
use std::rc::Rc;

use anyhow::{anyhow, Context};
use http::header::{HeaderName, HeaderValue, CONTENT_TYPE};
use http::{HeaderMap, StatusCode};
use rustron_electron::{EditCommand, Scheme};
use servo::protocol_handler::{
    DoneChannel, FetchContext, NetworkError, ProtocolHandler, ProtocolRegistry, Request, Response,
};
use servo::{
    ClipboardAction, CompositionEvent, CompositionState, Cursor, DevicePoint, EmbedderControl,
    EmbedderControlId, EventLoopWaker, ImeEvent, InputEvent, KeyboardEvent, LoadStatus,
    MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, NavigationRequest, Opts,
    Preferences, RenderingContext, Servo, ServoBuilder, UserContentManager, UserScript,
    WebResourceLoad, WebResourceResponse, WebView, WebViewBuilder, WebViewDelegate, WheelDelta,
    WheelEvent, WheelMode,
};
use servo::{Code, Key, KeyState, Location, Modifiers, NamedKey};
use servo::{ConsoleLogLevel, CreateNewWebViewRequest};
use url::Url;
use winit::dpi::PhysicalSize;
use winit::window::CursorIcon;

use super::{
    EngineEvent, EngineOptions, ImeInput, Input, Mods, WebEngine, WebviewConfig,
};
use crate::app_protocol::{AppProtocol, SCHEME};

/// What a window gives the engine to draw into.
pub type RenderTarget = Rc<dyn RenderingContext>;

struct SchemeHandler {
    secure: bool,
}

impl ProtocolHandler for SchemeHandler {
    fn load<'a>(
        &'a self,
        _request: &'a mut Request,
        _done_chan: &mut DoneChannel,
        _context: &FetchContext,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + 'a>> {
        // Every load of these schemes is intercepted by the delegate before it gets here.
        Box::pin(future::ready(Response::network_error(NetworkError::ResourceLoadError(
            "the load was not intercepted by the embedder".into(),
        ))))
    }

    fn is_fetchable(&self) -> bool {
        true
    }

    fn is_secure(&self) -> bool {
        self.secure
    }
}

fn protocol_registry(schemes: &[Scheme]) -> anyhow::Result<ProtocolRegistry> {
    let mut registry = ProtocolRegistry::default();
    registry
        .register(SCHEME, SchemeHandler { secure: true })
        .map_err(|e| anyhow!("registering the {SCHEME} scheme failed: {e:?}"))?;
    for scheme in schemes {
        if scheme.scheme == SCHEME {
            continue;
        }
        registry
            .register(&scheme.scheme, SchemeHandler { secure: scheme.secure })
            .map_err(|e| anyhow!("registering the {} scheme failed: {e:?}", scheme.scheme))?;
    }
    Ok(registry)
}

/// State the page delegates share with the engine.
struct Shared {
    events: RefCell<Vec<EngineEvent>>,
    app: AppProtocol,
    privileged: HashSet<String>,
    next_request: Cell<u32>,
    navigations: RefCell<HashMap<u32, NavigationRequest>>,
    opens: RefCell<HashMap<u32, CreateNewWebViewRequest>>,
    loads: RefCell<HashMap<u32, (WebResourceLoad, Url)>>,
    ime: RefCell<HashMap<u32, EmbedderControlId>>,
}

impl Shared {
    fn push(&self, event: EngineEvent) {
        self.events.borrow_mut().push(event);
    }

    fn request_id(&self) -> u32 {
        let id = self.next_request.get() + 1;
        self.next_request.set(id);
        id
    }
}

struct PageDelegate {
    id: u32,
    shared: Rc<Shared>,
}

impl PageDelegate {
    fn serve_app(&self, load: WebResourceLoad, url: Url) {
        let response = self.shared.app.respond(&url);
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(response.mime));
        let status = StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let reason = status.canonical_reason().unwrap_or("").as_bytes().to_vec();
        let mut intercepted = load.intercept(
            WebResourceResponse::new(url).headers(headers).status_code(status).status_message(reason),
        );
        intercepted.send_body_data(response.body);
        intercepted.finish();
    }
}

fn cursor_icon(cursor: Cursor) -> Option<CursorIcon> {
    Some(match cursor {
        Cursor::None => return None,
        Cursor::Default => CursorIcon::Default,
        Cursor::Pointer => CursorIcon::Pointer,
        Cursor::ContextMenu => CursorIcon::ContextMenu,
        Cursor::Help => CursorIcon::Help,
        Cursor::Progress => CursorIcon::Progress,
        Cursor::Wait => CursorIcon::Wait,
        Cursor::Cell => CursorIcon::Cell,
        Cursor::Crosshair => CursorIcon::Crosshair,
        Cursor::Text => CursorIcon::Text,
        Cursor::VerticalText => CursorIcon::VerticalText,
        Cursor::Alias => CursorIcon::Alias,
        Cursor::Copy => CursorIcon::Copy,
        Cursor::Move => CursorIcon::Move,
        Cursor::NoDrop => CursorIcon::NoDrop,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
        Cursor::EResize => CursorIcon::EResize,
        Cursor::NResize => CursorIcon::NResize,
        Cursor::NeResize => CursorIcon::NeResize,
        Cursor::NwResize => CursorIcon::NwResize,
        Cursor::SResize => CursorIcon::SResize,
        Cursor::SeResize => CursorIcon::SeResize,
        Cursor::SwResize => CursorIcon::SwResize,
        Cursor::WResize => CursorIcon::WResize,
        Cursor::EwResize => CursorIcon::EwResize,
        Cursor::NsResize => CursorIcon::NsResize,
        Cursor::NeswResize => CursorIcon::NeswResize,
        Cursor::NwseResize => CursorIcon::NwseResize,
        Cursor::ColResize => CursorIcon::ColResize,
        Cursor::RowResize => CursorIcon::RowResize,
        Cursor::AllScroll => CursorIcon::AllScroll,
        Cursor::ZoomIn => CursorIcon::ZoomIn,
        Cursor::ZoomOut => CursorIcon::ZoomOut,
    })
}

impl WebViewDelegate for PageDelegate {
    fn load_web_resource(&self, _webview: WebView, load: WebResourceLoad) {
        let url = load.request.url.as_url().clone();
        let scheme = url.scheme();
        if std::env::var_os("RUSTRON_DEBUG_EVENTS").is_some() {
            eprintln!("rustron-host: load_web_resource {url}");
        }
        if scheme == SCHEME {
            self.serve_app(load, url);
        } else if self.shared.privileged.contains(scheme) {
            let request_id = self.shared.request_id();
            let headers = load
                .request
                .headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_owned()))
                .collect();
            self.shared.push(EngineEvent::ProtocolRequest {
                request_id,
                url: url.to_string(),
                method: load.request.method.to_string(),
                headers,
            });
            self.shared.loads.borrow_mut().insert(request_id, (load, url));
        }
        // Any other scheme: dropped without intercept, so Servo loads it normally.
    }

    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        match status {
            LoadStatus::Started => self.shared.push(EngineEvent::LoadStarted { id: self.id }),
            LoadStatus::Complete => self.shared.push(EngineEvent::LoadComplete { id: self.id }),
            _ => {}
        }
    }

    fn notify_page_title_changed(&self, _webview: WebView, title: Option<String>) {
        if let Some(title) = title {
            self.shared.push(EngineEvent::Title { id: self.id, title });
        }
    }

    fn notify_new_frame_ready(&self, _webview: WebView) {
        self.shared.push(EngineEvent::FrameReady { id: self.id });
    }

    fn notify_cursor_changed(&self, _webview: WebView, cursor: Cursor) {
        self.shared.push(EngineEvent::Cursor { id: self.id, icon: cursor_icon(cursor) });
    }

    fn notify_crashed(&self, _webview: WebView, reason: String, _backtrace: Option<String>) {
        self.shared.push(EngineEvent::Crashed { id: self.id, reason });
    }

    fn show_console_message(&self, _webview: WebView, level: ConsoleLogLevel, message: String) {
        let level = match level {
            ConsoleLogLevel::Warn => "warning",
            ConsoleLogLevel::Error => "error",
            ConsoleLogLevel::Debug => "verbose",
            _ => "info",
        };
        self.shared.push(EngineEvent::Console { id: self.id, level: level.into(), message });
    }

    fn request_navigation(&self, _webview: WebView, request: NavigationRequest) {
        let request_id = self.shared.request_id();
        self.shared.push(EngineEvent::Navigation {
            id: self.id,
            request_id,
            url: request.url.to_string(),
        });
        self.shared.navigations.borrow_mut().insert(request_id, request);
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        let request_id = self.shared.request_id();
        // The request carries no URL at this rev; main-process JS opens its own window for it.
        self.shared.push(EngineEvent::WindowOpen { id: self.id, request_id, url: String::new() });
        self.shared.opens.borrow_mut().insert(request_id, request);
    }

    fn show_embedder_control(&self, _webview: WebView, control: EmbedderControl) {
        if let EmbedderControl::InputMethod(ime) = control {
            let area = ime.position();
            self.shared.ime.borrow_mut().insert(self.id, ime.id());
            self.shared.push(EngineEvent::Ime {
                id: self.id,
                area: Some((
                    area.min.x as f32,
                    area.min.y as f32,
                    (area.max.x - area.min.x) as f32,
                    (area.max.y - area.min.y) as f32,
                )),
            });
        }
    }

    fn hide_embedder_control(&self, _webview: WebView, control_id: EmbedderControlId) {
        let mut ime = self.shared.ime.borrow_mut();
        if ime.get(&self.id) == Some(&control_id) {
            ime.remove(&self.id);
            self.shared.push(EngineEvent::Ime { id: self.id, area: None });
        }
    }
}

struct View {
    webview: WebView,
    target: RenderTarget,
    // Keeps the user script registered for the webview's lifetime.
    _user_content: Rc<UserContentManager>,
}

pub struct ServoEngine {
    servo: Servo,
    shared: Rc<Shared>,
    views: HashMap<u32, View>,
}

impl ServoEngine {
    pub fn new(options: EngineOptions, waker: Box<dyn EventLoopWaker>) -> anyhow::Result<Self> {
        static CRYPTO: std::sync::Once = std::sync::Once::new();
        CRYPTO.call_once(|| {
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        });
        let app = AppProtocol::new(&options.app_dir)
            .with_context(|| format!("app dir {}", options.app_dir.display()))?;
        let privileged = options.schemes.iter().map(|s| s.scheme.clone()).collect();
        let opts = Opts {
            multiprocess: true,
            sandbox: false, // decision D2: the Linux sandbox is stage 2
            hard_fail: false,
            config_dir: Some(options.user_data.join("Rustron")),
            ..Opts::default()
        };
        let servo = ServoBuilder::default()
            .opts(opts)
            .preferences(Preferences::default())
            .event_loop_waker(waker)
            .protocol_registry(protocol_registry(&options.schemes)?)
            .build();
        let shared = Rc::new(Shared {
            events: RefCell::new(Vec::new()),
            app,
            privileged,
            next_request: Cell::new(0),
            navigations: RefCell::new(HashMap::new()),
            opens: RefCell::new(HashMap::new()),
            loads: RefCell::new(HashMap::new()),
            ime: RefCell::new(HashMap::new()),
        });
        Ok(ServoEngine { servo, shared, views: HashMap::new() })
    }
}

fn modifiers(m: Mods) -> Modifiers {
    let mut out = Modifiers::empty();
    out.set(Modifiers::SHIFT, m.shift);
    out.set(Modifiers::CONTROL, m.control);
    out.set(Modifiers::ALT, m.alt);
    out.set(Modifiers::META, m.meta);
    out
}

fn key_event(pressed: bool, key: &str, code: &str, location: u8, mods: Mods, repeat: bool) -> InputEvent {
    let key = match key.parse::<NamedKey>() {
        Ok(named) if key.chars().count() > 1 => Key::Named(named),
        _ => Key::Character(key.to_owned()),
    };
    let code = code.parse::<Code>().unwrap_or(Code::Unidentified);
    let location = match location {
        1 => Location::Left,
        2 => Location::Right,
        3 => Location::Numpad,
        _ => Location::Standard,
    };
    InputEvent::Keyboard(KeyboardEvent::new_without_event(
        if pressed { KeyState::Down } else { KeyState::Up },
        key,
        code,
        location,
        modifiers(mods),
        repeat,
        false,
    ))
}

impl WebEngine for ServoEngine {
    fn create_webview(&mut self, id: u32, target: RenderTarget, size: PhysicalSize<u32>, cfg: WebviewConfig, url: Option<Url>) {
        let user_content = Rc::new(UserContentManager::new(&self.servo));
        user_content.add_script(Rc::new(UserScript::new(cfg.user_script, None)));
        let delegate = Rc::new(PageDelegate { id, shared: self.shared.clone() });
        let mut builder = WebViewBuilder::new(&self.servo, target.clone())
            .hidpi_scale_factor(euclid::Scale::new(cfg.scale_factor))
            .user_content_manager(user_content.clone())
            .delegate(delegate);
        if let Some(url) = url {
            builder = builder.url(url);
        }
        let webview = builder.build();
        webview.resize(size);
        self.views.insert(id, View { webview, target, _user_content: user_content });
    }

    fn load(&mut self, id: u32, url: Url) {
        if let Some(v) = self.views.get(&id) {
            v.webview.load(url);
        }
    }

    fn eval(&mut self, id: u32, script: String) {
        if let Some(v) = self.views.get(&id) {
            v.webview.evaluate_javascript(script, |_| {});
        }
    }

    fn paint(&mut self, id: u32) {
        if let Some(v) = self.views.get(&id) {
            let _ = v.target.make_current();
            v.webview.paint();
            v.target.present();
        }
    }

    fn resize(&mut self, id: u32, size: PhysicalSize<u32>) {
        if let Some(v) = self.views.get(&id) {
            v.target.resize(size);
            v.webview.resize(size);
        }
    }

    fn set_scale_factor(&mut self, id: u32, scale: f32) {
        if let Some(v) = self.views.get(&id) {
            v.webview.set_hidpi_scale_factor(euclid::Scale::new(scale));
        }
    }

    fn input(&mut self, id: u32, input: Input) {
        let Some(v) = self.views.get(&id) else { return };
        let event = match input {
            Input::MouseMove { x, y } => {
                InputEvent::MouseMove(MouseMoveEvent::new(DevicePoint::new(x, y).into()))
            }
            Input::MouseButton { pressed, button, x, y } => {
                let button = match button {
                    0 => MouseButton::Primary,
                    1 => MouseButton::Auxiliary,
                    2 => MouseButton::Secondary,
                    3 => MouseButton::Back,
                    4 => MouseButton::Forward,
                    n => MouseButton::Other(n as u16),
                };
                let action = if pressed { MouseButtonAction::Down } else { MouseButtonAction::Up };
                InputEvent::MouseButton(MouseButtonEvent::new(action, button, DevicePoint::new(x, y).into()))
            }
            Input::MouseLeft => {
                InputEvent::MouseLeftViewport(servo::MouseLeftViewportEvent::default())
            }
            Input::Wheel { dx, dy, lines, x, y, mods } => {
                let (dx, dy, mode) = if lines {
                    (dx * 76.0, dy * 76.0, WheelMode::DeltaLine)
                } else {
                    (dx, dy, WheelMode::DeltaPixel)
                };
                InputEvent::Wheel(WheelEvent::new(
                    WheelDelta { x: dx, y: dy, z: 0.0, mode },
                    DevicePoint::new(x, y).into(),
                    modifiers(mods),
                ))
            }
            Input::Key { pressed, key, code, location, mods, repeat } => {
                key_event(pressed, &key, &code, location, mods, repeat)
            }
            Input::Ime(ime) => {
                let composition = |state, data| {
                    InputEvent::Ime(ImeEvent::Composition(CompositionEvent { state, data }))
                };
                match ime {
                    ImeInput::Start => composition(CompositionState::Start, String::new()),
                    ImeInput::Preedit(text) => composition(CompositionState::Update, text),
                    ImeInput::Commit(text) => {
                        v.webview.notify_input_event(composition(CompositionState::Update, text.clone()));
                        composition(CompositionState::End, text)
                    }
                    ImeInput::Dismissed => InputEvent::Ime(ImeEvent::Dismissed),
                }
            }
        };
        v.webview.notify_input_event(event);
    }

    fn edit(&mut self, id: u32, command: EditCommand) {
        let Some(v) = self.views.get(&id) else { return };
        match command {
            EditCommand::Cut => {
                v.webview.notify_input_event(InputEvent::EditingAction(ClipboardAction::Cut));
            }
            EditCommand::Copy => {
                v.webview.notify_input_event(InputEvent::EditingAction(ClipboardAction::Copy));
            }
            EditCommand::Paste => {
                v.webview.notify_input_event(InputEvent::EditingAction(ClipboardAction::Paste));
            }
            EditCommand::SelectAll => {
                // The Ctrl/Cmd+A key pair, which Servo turns into select-all.
                let meta = cfg!(target_os = "macos");
                let mods = Mods { control: !meta, meta, ..Mods::default() };
                for pressed in [true, false] {
                    v.webview.notify_input_event(key_event(pressed, "a", "KeyA", 0, mods, false));
                }
            }
        }
    }

    fn set_focused(&mut self, id: u32, focused: bool) {
        if let Some(v) = self.views.get(&id) {
            v.webview.set_focused(focused);
        }
    }

    fn close(&mut self, id: u32) {
        self.views.remove(&id);
        self.shared.ime.borrow_mut().remove(&id);
    }

    fn reply_navigation(&mut self, request_id: u32, allow: bool) {
        if let Some(request) = self.shared.navigations.borrow_mut().remove(&request_id) {
            if allow {
                request.allow();
            } else {
                request.deny();
            }
        }
    }

    fn reply_window_open(&mut self, request_id: u32, _allow: bool) {
        // Allowed or not, the page's `window.open` gets `null`: main-process JS opens a
        // `BrowserWindow` of its own for an allowed request. Dropping the request denies it.
        self.shared.opens.borrow_mut().remove(&request_id);
    }

    fn reply_protocol(&mut self, request_id: u32, status: u16, headers: Vec<(String, String)>, body: Vec<u8>) {
        let Some((load, url)) = self.shared.loads.borrow_mut().remove(&request_id) else { return };
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            if let (Ok(name), Ok(value)) = (HeaderName::try_from(name), HeaderValue::try_from(value)) {
                map.append(name, value);
            }
        }
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let reason = status.canonical_reason().unwrap_or("").as_bytes().to_vec();
        let mut intercepted = load
            .intercept(WebResourceResponse::new(url).headers(map).status_code(status).status_message(reason));
        intercepted.send_body_data(body);
        intercepted.finish();
    }

    fn spin(&mut self) {
        self.servo.spin_event_loop();
    }

    fn take_events(&mut self) -> Vec<EngineEvent> {
        std::mem::take(&mut *self.shared.events.borrow_mut())
    }
}
