use std::path::PathBuf;
use std::process::ExitCode;

use rustron_host::app_protocol::{HOST, SCHEME};
use rustron_host::launcher;
use rustron_host::servo_window::{run_window, HostOptions};

const LEGACY_USAGE: &str =
    "usage: rustron-host --app-dir <dir> [--url <app://app/...>] [--window-size 1200x780]";

fn parse_size(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// M1's form, kept for the bench: one window on an `app://` URL, no Electron API.
fn parse_legacy(args: impl Iterator<Item = String>) -> Result<HostOptions, String> {
    let mut app_dir: Option<PathBuf> = None;
    let mut url = format!("{SCHEME}://{HOST}/index.html");
    let mut window_size = (1200, 780);
    let mut args = args;
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--app-dir" => app_dir = Some(PathBuf::from(value()?)),
            "--url" => url = value()?,
            "--window-size" => {
                let v = value()?;
                window_size = parse_size(&v).ok_or_else(|| format!("bad --window-size {v:?}, want WxH"))?;
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(HostOptions {
        app_dir: app_dir.ok_or("--app-dir is required")?,
        url: url::Url::parse(&url).map_err(|e| format!("bad --url {url:?}: {e}"))?,
        window_size,
    })
}

fn main() -> ExitCode {
    rustron_host::ipc_shutdown_guard::install();
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Servo's content processes are re-runs of this binary. This is checked first, before
    // anything else touches the process.
    if args.first().map(String::as_str) == Some("--content-process") {
        let Some(token) = args.get(1).cloned() else { return ExitCode::from(2) };
        // Nothing to report from a content process: it ends once its pipelines are gone.
        rustron_host::ipc_shutdown_guard::arm(0);
        servo::run_content_process(token);
        return ExitCode::SUCCESS;
    }

    if args.iter().any(|a| a == "--app-dir") {
        let opts = match parse_legacy(args.into_iter()) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("rustron-host: {e}\n{LEGACY_USAGE}");
                return ExitCode::from(2);
            }
        };
        return match run_window(opts) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("rustron-host: {e:#}");
                ExitCode::FAILURE
            }
        };
    }

    let parsed = match launcher::parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("rustron-host: {e}\n{}", launcher::USAGE);
            return ExitCode::from(2);
        }
    };
    match launcher::run(parsed) {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("rustron-host: {e:#}");
            ExitCode::FAILURE
        }
    }
}
