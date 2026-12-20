//! The engine boundary of the host: everything the UI layer needs from a web engine, with no
//! engine types in it. `servo` is the only implementation today (a CEF host would add another).

pub mod servo;

use std::path::PathBuf;

use rustron_electron::{EditCommand, Scheme};
use winit::dpi::PhysicalSize;
use winit::window::CursorIcon;

pub use servo::{RenderTarget, ServoEngine};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImeInput {
    Start,
    Preedit(String),
    Commit(String),
    Dismissed,
}

/// Input in the page's terms, with no engine or windowing type in it.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    MouseMove { x: f32, y: f32 },
    /// `button`: 0 primary, 1 middle, 2 secondary, 3 back, 4 forward.
    MouseButton { pressed: bool, button: u8, x: f32, y: f32 },
    MouseLeft,
    Wheel { dx: f64, dy: f64, lines: bool, x: f32, y: f32, mods: Mods },
    /// `key` and `code` are the W3C `KeyboardEvent.key` and `.code` strings; `location` is
    /// 0 standard, 1 left, 2 right, 3 numpad.
    Key { pressed: bool, key: String, code: String, location: u8, mods: Mods, repeat: bool },
    Ime(ImeInput),
}

/// What a page reports to the UI. Drained with [`WebEngine::take_events`].
#[derive(Debug)]
pub enum EngineEvent {
    LoadStarted { id: u32 },
    LoadComplete { id: u32 },
    Title { id: u32, title: String },
    Console { id: u32, level: String, message: String },
    FrameReady { id: u32 },
    Cursor { id: u32, icon: Option<CursorIcon> },
    Crashed { id: u32, reason: String },
    /// A page-initiated top-level navigation, held until [`WebEngine::reply_navigation`].
    Navigation { id: u32, request_id: u32, url: String },
    /// `window.open`, held until [`WebEngine::reply_window_open`].
    WindowOpen { id: u32, request_id: u32, url: String },
    /// A load of a privileged scheme, held until [`WebEngine::reply_protocol`].
    ProtocolRequest { request_id: u32, url: String, method: String, headers: Vec<(String, String)> },
    /// A text field wants an input method at this rectangle (logical pixels), or lost it.
    Ime { id: u32, area: Option<(f32, f32, f32, f32)> },
}

pub struct WebviewConfig {
    pub nonce: String,
    /// The renderer runtime and preload, run before any page script.
    pub user_script: String,
    pub scale_factor: f32,
}

pub struct EngineOptions {
    pub app_dir: PathBuf,
    pub user_data: PathBuf,
    pub schemes: Vec<Scheme>,
}

pub trait WebEngine {
    /// Creates the page. `url` is loaded from the start: loading after creation races the initial
    /// blank document (the load is dropped if that document isn't complete yet).
    fn create_webview(&mut self, id: u32, target: RenderTarget, size: PhysicalSize<u32>, cfg: WebviewConfig, url: Option<url::Url>);
    fn load(&mut self, id: u32, url: url::Url);
    /// Runs `script` in the page; the result is ignored.
    fn eval(&mut self, id: u32, script: String);
    /// Paints the page into its rendering target and presents it.
    fn paint(&mut self, id: u32);
    fn resize(&mut self, id: u32, size: PhysicalSize<u32>);
    fn set_scale_factor(&mut self, id: u32, scale: f32);
    fn input(&mut self, id: u32, input: Input);
    fn edit(&mut self, id: u32, command: EditCommand);
    fn set_focused(&mut self, id: u32, focused: bool);
    /// Drops the page (and with it its content process).
    fn close(&mut self, id: u32);
    fn reply_navigation(&mut self, request_id: u32, allow: bool);
    fn reply_window_open(&mut self, request_id: u32, allow: bool);
    fn reply_protocol(&mut self, request_id: u32, status: u16, headers: Vec<(String, String)>, body: Vec<u8>);
    fn spin(&mut self);
    fn take_events(&mut self) -> Vec<EngineEvent>;
}
