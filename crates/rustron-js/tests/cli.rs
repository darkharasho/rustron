//! The `rustron-node` command line: `--version`, `-e <code>` and usage errors.

use std::process::Command;

fn rustron_node(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rustron-node"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn version() {
    let out = rustron_node(&["--version"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "v24.22.3-rustron.0\n");
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn eval() {
    let out = rustron_node(&["-e", "console.log('from -e', [1 + 1])"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "from -e [ 2 ]\n");
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn eval_throw_exits_1_with_stack() {
    let out = rustron_node(&["-e", "function f() { throw new TypeError('bad') }\nf()"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr.contains("TypeError: bad"), "stderr: {stderr}");
    assert!(stderr.contains("    at f ([eval]:1:"), "stderr: {stderr}");
}

#[test]
fn missing_file_exits_1() {
    let out = rustron_node(&["/definitely/not/here.js"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr.contains("Cannot find module"), "stderr: {stderr}");
}

#[test]
fn eval_needs_an_argument() {
    let out = rustron_node(&["-e"]);
    assert_eq!(out.status.code(), Some(9));
    assert!(String::from_utf8_lossy(&out.stderr).contains("-e requires an argument"));
}

#[test]
fn unreadable_entry_prints_the_real_error() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let out = rustron_node(&[dir]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(!stderr.contains("Cannot find module"), "stderr: {stderr}");
    // Linux reads a directory as EISDIR; Windows refuses to open it.
    if cfg!(unix) {
        assert!(
            stderr.contains("Error: EISDIR: illegal operation on a directory, read"),
            "stderr: {stderr}"
        );
    }
}
