//! Runs `tests/electron` cases on the real host: `rustron-host --headless <app dir>`, with Servo
//! in multiprocess mode and software rendering. stdout is compared with the case's `.out` (the
//! same file the fake-UI suite uses), plus the header comments of `electron_suite.rs`.
//!
//! A case without `// app-dir:` runs as a temporary app whose `package.json` `main` is the case.
//! Cases run one at a time (each is a full Servo with its own content processes).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const HOST: &str = env!("CARGO_BIN_EXE_rustron-host");
const TIMEOUT: Duration = Duration::from_secs(90);
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Headers {
    exit: i32,
    app_dir: Option<String>,
    host_args: Vec<String>,
    env: Vec<(String, String)>,
    stderr_contains: Vec<String>,
}

fn parse_headers(source: &str) -> Headers {
    let mut h = Headers { exit: 0, app_dir: None, host_args: Vec::new(), env: Vec::new(), stderr_contains: Vec::new() };
    for line in source.lines() {
        let Some(comment) = line.trim().strip_prefix("//") else { break };
        let comment = comment.trim();
        if let Some(v) = comment.strip_prefix("exit:") {
            h.exit = v.trim().parse().unwrap();
        } else if let Some(v) = comment.strip_prefix("app-dir:") {
            h.app_dir = Some(v.trim().to_owned());
        } else if let Some(v) = comment.strip_prefix("host-args:") {
            // `--flag value` pairs; a value may hold JSON, so split on the first space only.
            let v = v.trim();
            match v.split_once(' ') {
                Some((flag, value)) => h.host_args.extend([flag.to_owned(), value.to_owned()]),
                None => h.host_args.push(v.to_owned()),
            }
        } else if let Some(v) = comment.strip_prefix("env:") {
            let (k, v) = v.trim().split_once('=').unwrap();
            h.env.push((k.to_owned(), v.to_owned()));
        } else if let Some(v) = comment.strip_prefix("stderr-contains:") {
            h.stderr_contains.push(v.trim().to_owned());
        }
    }
    h
}

fn cases_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/electron")
}

fn run_case(name: &str) {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let file = dunce::canonicalize(cases_dir().join(format!("{name}.js"))).unwrap();
    let source = std::fs::read_to_string(&file).unwrap();
    let headers = parse_headers(&source);
    // `<name>.rustron.out` replaces `<name>.out` where the host knowingly differs from Electron
    // (each such file is a documented gap in the plan).
    let own = file.with_extension("rustron.out");
    let expected_file = if own.exists() { own } else { file.with_extension("out") };
    let expected = std::fs::read_to_string(expected_file).unwrap().replace("\r\n", "\n");

    let temp = tempfile::tempdir().unwrap();
    let app_dir = match &headers.app_dir {
        Some(dir) => file.parent().unwrap().join(dir),
        None => {
            let manifest = serde_json::json!({ "main": file.to_string_lossy() });
            std::fs::write(temp.path().join("package.json"), manifest.to_string()).unwrap();
            temp.path().to_path_buf()
        }
    };
    let mut cmd = Command::new(HOST);
    cmd.arg("--headless").args(&headers.host_args).arg(&app_dir);
    cmd.current_dir(file.parent().unwrap())
        .envs(headers.env.iter().map(|(k, v)| (k, v)))
        // One user-data directory per run, so cases don't see each other's state.
        .env("XDG_CONFIG_HOME", temp.path().join("config"))
        .env("APPDATA", temp.path().join("config"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap_or_else(|e| panic!("running {HOST}: {e}"));
    let pipe = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            r.read_to_end(&mut buf).map(|_| buf).unwrap_or_default()
        })
    };
    let stdout = pipe(Box::new(child.stdout.take().unwrap()));
    let stderr = pipe(Box::new(child.stderr.take().unwrap()));
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = String::from_utf8_lossy(&stdout.join().unwrap()).into_owned();
    let stderr = String::from_utf8_lossy(&stderr.join().unwrap()).into_owned();
    // The host's workaround for the ipc-channel shutdown race (src/ipc_shutdown_guard.rs) says so.
    if stderr.contains("ipc-channel shutdown race") {
        eprintln!("NOTE {name}: ipc-channel shutdown race hit and handled");
    }
    let mut problems = Vec::new();
    match status {
        None => problems.push(format!("still running after {TIMEOUT:?}, killed")),
        Some(s) if s.code() != Some(headers.exit) => {
            problems.push(format!("exit code {:?}, expected {}", s.code(), headers.exit))
        }
        _ => {}
    }
    if stdout != expected {
        problems.push(format!("stdout differs\n--- expected\n{expected}--- actual\n{stdout}---"));
    }
    for text in &headers.stderr_contains {
        if !stderr.contains(text.as_str()) {
            problems.push(format!("stderr lacks {text:?}"));
        }
    }
    assert!(problems.is_empty(), "{name}:\n{}\n--- stderr\n{stderr}---", problems.join("\n"));
}

macro_rules! cases {
    ($($test:ident => $case:literal),* $(,)?) => {
        $( #[test] fn $test() { run_case($case); } )*
    };
}

cases! {
    pump_ready => "pump/ready",
    app_paths => "app/paths",
    app_quit_order => "app/quit-order",
    window_ready_to_show_hidden => "window/ready-to-show-hidden",
    window_statics => "window/statics",
    window_title => "window/title",
    csp_self => "csp/self",
    // Task 11: navigation, windows, dialogs, input.
    window_open_handler => "window/open-handler",
    window_will_navigate => "window/will-navigate",
    window_app_region => "window/app-region",
    dialog_fake => "dialog/fake",
    input_keys => "input/keys",
    // Task 10: IPC, preload, custom protocols.
    ipc_invoke => "ipc/invoke",
    ipc_invoke_errors => "ipc/invoke-errors",
    ipc_clone_errors => "ipc/clone-errors",
    ipc_send_order => "ipc/send-order",
    ipc_send_on_did_finish_load => "ipc/send-on-did-finish-load",
    ipc_sender_frame => "ipc/sender-frame",
    ipc_forged => "ipc/forged",
    preload_expose => "preload/expose",
    preload_runs_first => "preload/runs-first",
    preload_require_sandbox => "preload/require-sandbox",
    protocol_handle => "protocol/handle",
}
