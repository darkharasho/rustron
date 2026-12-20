use rustron_host::transport::{new_nonce, ConsoleTransport, Inbound, Transport};

#[test]
fn parses_console_lines_by_nonce() {
    let t = ConsoleTransport;
    assert_eq!(t.parse_console("abc", "\u{1}rustron:abc:{\"k\":1}"), Inbound::Ipc("{\"k\":1}".into()));
    assert_eq!(t.parse_console("abc", "\u{1}rustron:abc:hello"), Inbound::Hello);
    assert_eq!(t.parse_console("abc", "\u{1}rustron:abc:drag"), Inbound::Drag);
    assert_eq!(t.parse_console("abc", "\u{1}rustron:abc:toggleMaximize"), Inbound::ToggleMaximize);
    assert_eq!(t.parse_console("abc", "\u{1}rustron:wrong:{}"), Inbound::Forged);
    assert_eq!(t.parse_console("abc", "plain"), Inbound::Console);
}

#[test]
fn deliver_script_batches_in_order() {
    let script = ConsoleTransport.deliver_script("n", &["a".into(), "b".into()]);
    let a = script.find("\"a\"").unwrap();
    let b = script.find("\"b\"").unwrap();
    assert!(a < b);
    assert_eq!(script.matches("__rustronDeliver").count(), 2);
}

#[test]
fn nonces_are_32_hex_and_differ() {
    let (a, b) = (new_nonce(), new_nonce());
    assert_eq!(a.len(), 32);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b);
}
