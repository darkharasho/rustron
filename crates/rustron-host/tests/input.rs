use rustron_host::engine::Mods;
use rustron_host::ui::input::{code_string, electron_input, key_string};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};

#[test]
fn key_and_code_follow_the_w3c_names() {
    assert_eq!(key_string(&Key::Character("a".into())), "a");
    assert_eq!(key_string(&Key::Named(NamedKey::Space)), " ");
    assert_eq!(key_string(&Key::Named(NamedKey::ArrowLeft)), "ArrowLeft");
    assert_eq!(key_string(&Key::Named(NamedKey::Super)), "Meta");
    assert_eq!(code_string(&PhysicalKey::Code(KeyCode::KeyA)), "KeyA");
    assert_eq!(code_string(&PhysicalKey::Code(KeyCode::Digit1)), "Digit1");
}

#[test]
fn electron_input_shape() {
    let input = electron_input(true, "a", "KeyA", Mods { control: true, ..Mods::default() }, false);
    assert_eq!(
        input,
        serde_json::json!({"type":"keyDown","key":"a","code":"KeyA","control":true,"shift":false,"alt":false,"meta":false,"isAutoRepeat":false})
    );
}
