use std::collections::HashMap;
use std::thread::JoinHandle;

use serde_json::Value;

use crate::port::UiHandle;
use crate::protocol::{Bounds, UiCommand, UiEvent, WindowOp};

/// The fake UI, running on its own thread until `quit` or until the JS side drops its port.
pub struct FakeUi;

#[derive(Clone)]
struct Window {
    web_contents_id: u32,
    bounds: Bounds,
    visible: bool,
}

impl FakeUi {
    pub fn spawn(handle: UiHandle) -> JoinHandle<()> {
        std::thread::Builder::new()
            .name("fake-ui".into())
            .spawn(move || run(handle))
            .expect("spawning the fake UI thread")
    }
}

fn run(handle: UiHandle) {
    let mut windows: HashMap<u32, Window> = HashMap::new();
    while let Ok(command) = handle.commands.recv() {
        let events = match command {
            UiCommand::Start {} => vec![UiEvent::Ready {}],
            UiCommand::CreateWindow {
                id,
                web_contents_id,
                options,
                ..
            } => {
                let number = |key: &str, default: i64| {
                    options.get(key).and_then(Value::as_i64).unwrap_or(default) as i32
                };
                let window = Window {
                    web_contents_id,
                    bounds: Bounds {
                        x: number("x", 0),
                        y: number("y", 0),
                        width: number("width", 800),
                        height: number("height", 600),
                    },
                    visible: options.get("show").and_then(Value::as_bool) != Some(false),
                };
                let state = state_of(id, &window);
                windows.insert(id, window);
                vec![state]
            }
            UiCommand::LoadUrl {
                web_contents_id, ..
            } => vec![
                UiEvent::DidStartLoading { web_contents_id },
                UiEvent::DomReady { web_contents_id },
                UiEvent::DidFinishLoad { web_contents_id },
                UiEvent::FirstFrame { web_contents_id },
            ],
            UiCommand::WindowOp { id, op } => match (windows.get_mut(&id), op) {
                (Some(window), WindowOp::Show) => {
                    window.visible = true;
                    vec![state_of(id, window)]
                }
                (Some(window), WindowOp::Hide) => {
                    window.visible = false;
                    vec![state_of(id, window)]
                }
                _ => Vec::new(),
            },
            UiCommand::Quit { .. } => break,
            _ => Vec::new(),
        };
        for event in events {
            if handle.events.send(event).is_err() {
                return;
            }
        }
    }
    // Dropping `handle` closes the event channel: the JS pump ends.
}

fn state_of(id: u32, window: &Window) -> UiEvent {
    let _ = window.web_contents_id;
    UiEvent::WindowState {
        id,
        bounds: window.bounds,
        maximized: false,
        minimized: false,
        full_screen: false,
        focused: false,
        visible: window.visible,
    }
}
