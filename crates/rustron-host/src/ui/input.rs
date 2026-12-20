//! winit input as the engine-neutral [`Input`], and Electron's `before-input-event` shape.

use serde_json::{json, Value};
use winit::event::{ElementState, KeyEvent, MouseButton};
use winit::keyboard::{Key, KeyLocation, ModifiersState, NamedKey, PhysicalKey};

use crate::engine::Mods;

pub fn mods(state: ModifiersState) -> Mods {
    Mods {
        shift: state.shift_key(),
        control: state.control_key(),
        alt: state.alt_key(),
        meta: state.super_key(),
    }
}

/// `KeyboardEvent.key` for a logical key. winit's named keys are spelled as the W3C values except
/// space and `Super`.
pub fn key_string(key: &Key) -> String {
    match key {
        Key::Character(s) => s.to_string(),
        Key::Named(NamedKey::Space) => " ".into(),
        Key::Named(NamedKey::Super | NamedKey::Hyper) => "Meta".into(),
        Key::Named(named) => format!("{named:?}"),
        Key::Dead(_) => "Dead".into(),
        Key::Unidentified(_) => "Unidentified".into(),
    }
}

/// `KeyboardEvent.code`: winit's `KeyCode` names are the W3C ones.
pub fn code_string(key: &PhysicalKey) -> String {
    match key {
        PhysicalKey::Code(code) => format!("{code:?}"),
        PhysicalKey::Unidentified(_) => "Unidentified".into(),
    }
}

pub fn location(location: KeyLocation) -> u8 {
    match location {
        KeyLocation::Standard => 0,
        KeyLocation::Left => 1,
        KeyLocation::Right => 2,
        KeyLocation::Numpad => 3,
    }
}

pub fn button(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        MouseButton::Back => 3,
        MouseButton::Forward => 4,
        MouseButton::Other(n) => n.min(250) as u8 + 5,
    }
}

pub struct KeyInfo {
    pub pressed: bool,
    pub key: String,
    pub code: String,
    pub location: u8,
    pub repeat: bool,
}

pub fn key_info(event: &KeyEvent) -> KeyInfo {
    KeyInfo {
        pressed: event.state == ElementState::Pressed,
        key: key_string(&event.logical_key),
        code: code_string(&event.physical_key),
        location: location(event.location),
        repeat: event.repeat,
    }
}

/// Electron's `Input` object for `before-input-event`.
pub fn electron_input(pressed: bool, key: &str, code: &str, mods: Mods, repeat: bool) -> Value {
    json!({
        "type": if pressed { "keyDown" } else { "keyUp" },
        "key": key,
        "code": code,
        "control": mods.control,
        "shift": mods.shift,
        "alt": mods.alt,
        "meta": mods.meta,
        "isAutoRepeat": repeat,
    })
}
