//! One Electron window: a winit window with a Servo rendering context (headed), or just a
//! software rendering context and a state mirror (`--headless`).

use std::rc::Rc;

use anyhow::{anyhow, Context};
use rustron_electron::{Bounds, UiEvent};
use serde_json::Value;
use servo::{RenderingContext, SoftwareRenderingContext, WindowRenderingContext};
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{ResizeDirection, Window};

use crate::engine::RenderTarget;

/// What `windowState` reports.
#[derive(Clone, Debug, PartialEq)]
pub struct Mirror {
    pub bounds: Bounds,
    pub maximized: bool,
    pub minimized: bool,
    pub full_screen: bool,
    pub focused: bool,
    pub visible: bool,
}

pub enum Surface {
    Headed { window: Rc<Window>, context: Rc<WindowRenderingContext> },
    Headless { context: Rc<SoftwareRenderingContext> },
}

pub struct Win {
    pub id: u32,
    pub web_contents_id: u32,
    pub surface: Surface,
    pub nonce: String,
    pub frameless: bool,
    pub resizable: bool,
    /// Headless: the state the commands have produced. Headed: only `visible`/`focused` are
    /// kept here, the rest is read from the window.
    pub mirror: Mirror,
    pub reported: Option<Mirror>,
    pub first_frame: bool,
    /// The page's runtime has said hello: sends may go.
    pub ready: bool,
    pub queue: Vec<String>,
    pub cursor: (f64, f64),
    pub modifiers: ModifiersState,
    pub edge: Option<ResizeDirection>,
    pub page_cursor: Option<winit::window::CursorIcon>,
}

fn number(options: &Value, key: &str) -> Option<f64> {
    options.get(key).and_then(Value::as_f64)
}

impl Win {
    pub fn target(&self) -> RenderTarget {
        match &self.surface {
            Surface::Headed { context, .. } => context.clone(),
            Surface::Headless { context } => context.clone(),
        }
    }

    pub fn window(&self) -> Option<&Rc<Window>> {
        match &self.surface {
            Surface::Headed { window, .. } => Some(window),
            Surface::Headless { .. } => None,
        }
    }

    pub fn physical_size(&self) -> PhysicalSize<u32> {
        match &self.surface {
            Surface::Headed { window, .. } => window.inner_size(),
            Surface::Headless { context } => context.size(),
        }
    }

    pub fn scale(&self) -> f64 {
        self.window().map_or(1.0, |w| w.scale_factor())
    }

    /// The window as it is now.
    pub fn snapshot(&self) -> Mirror {
        let Surface::Headed { window, .. } = &self.surface else {
            return self.mirror.clone();
        };
        let scale = window.scale_factor();
        let size = window.inner_size().to_logical::<f64>(scale);
        let position = window
            .outer_position()
            .map(|p| p.to_logical::<f64>(scale))
            .unwrap_or(LogicalPosition::new(0.0, 0.0));
        Mirror {
            bounds: Bounds {
                x: position.x.round() as i32,
                y: position.y.round() as i32,
                width: size.width.round() as i32,
                height: size.height.round() as i32,
            },
            maximized: window.is_maximized(),
            minimized: window.is_minimized().unwrap_or(false),
            full_screen: window.fullscreen().is_some(),
            focused: self.mirror.focused,
            visible: self.mirror.visible,
        }
    }

    pub fn state_event(&self, snapshot: &Mirror) -> UiEvent {
        UiEvent::WindowState {
            id: self.id,
            bounds: snapshot.bounds,
            maximized: snapshot.maximized,
            minimized: snapshot.minimized,
            full_screen: snapshot.full_screen,
            focused: snapshot.focused,
            visible: snapshot.visible,
        }
    }
}

/// `frame: false` or `titleBarStyle: 'hidden'`: no system frame.
pub fn is_frameless(options: &Value) -> bool {
    options.get("frame").and_then(Value::as_bool) == Some(false)
        || options.get("titleBarStyle").and_then(Value::as_str) == Some("hidden")
}

pub fn initial_mirror(options: &Value) -> Mirror {
    Mirror {
        bounds: Bounds {
            x: number(options, "x").unwrap_or(0.0) as i32,
            y: number(options, "y").unwrap_or(0.0) as i32,
            width: number(options, "width").unwrap_or(800.0) as i32,
            height: number(options, "height").unwrap_or(600.0) as i32,
        },
        maximized: false,
        minimized: false,
        full_screen: false,
        focused: false,
        visible: options.get("show").and_then(Value::as_bool) != Some(false),
    }
}

pub fn create_headed(
    event_loop: &ActiveEventLoop,
    options: &Value,
    mirror: &Mirror,
    frameless: bool,
) -> anyhow::Result<Surface> {
    let title = options.get("title").and_then(Value::as_str).unwrap_or("Rustron");
    let mut attrs = Window::default_attributes()
        .with_title(title)
        .with_inner_size(LogicalSize::new(mirror.bounds.width as f64, mirror.bounds.height as f64))
        .with_visible(mirror.visible)
        .with_decorations(!frameless)
        .with_resizable(options.get("resizable").and_then(Value::as_bool) != Some(false));
    if let (Some(x), Some(y)) = (number(options, "x"), number(options, "y")) {
        attrs = attrs.with_position(LogicalPosition::new(x, y));
    }
    let min = (number(options, "minWidth"), number(options, "minHeight"));
    if min.0.is_some() || min.1.is_some() {
        attrs = attrs.with_min_inner_size(LogicalSize::new(min.0.unwrap_or(0.0), min.1.unwrap_or(0.0)));
    }
    let window = Rc::new(event_loop.create_window(attrs).context("creating the window failed")?);
    let display = event_loop.display_handle().context("display handle")?;
    let handle = window.window_handle().context("window handle")?;
    let context = Rc::new(
        WindowRenderingContext::new(display, handle, window.inner_size())
            .map_err(|e| anyhow!("creating the window rendering context failed: {e:?}"))?,
    );
    context
        .make_current()
        .map_err(|e| anyhow!("making the rendering context current failed: {e:?}"))?;
    crate::servo_window::disable_blocking_swap();
    Ok(Surface::Headed { window, context })
}

pub fn create_headless(mirror: &Mirror) -> anyhow::Result<Surface> {
    let size = PhysicalSize::new(mirror.bounds.width.max(1) as u32, mirror.bounds.height.max(1) as u32);
    let context = Rc::new(
        SoftwareRenderingContext::new(size)
            .map_err(|e| anyhow!("creating the software rendering context failed: {e:?}"))?,
    );
    context
        .make_current()
        .map_err(|e| anyhow!("making the rendering context current failed: {e:?}"))?;
    Ok(Surface::Headless { context })
}
