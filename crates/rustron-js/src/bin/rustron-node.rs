//! A Node-like command line over `rustron_js::Runtime`:
//! `rustron-node <file> [args…]`, `rustron-node -e <code> [args…]`, `rustron-node --version`.

use std::process::exit;

use rustron_js::{MainEntry, Runtime, RuntimeOptions};

/// Node's version this runtime follows, with Rustron's own suffix.
const VERSION: &str = "v24.22.3-rustron.0";

/// Node's exit code for bad command-line options.
const EXIT_BAD_OPTION: i32 = 9;

fn usage_error(message: &str) -> ! {
    eprintln!("rustron-node: {message}");
    exit(EXIT_BAD_OPTION);
}

fn main() {
    let mut args = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned());
    let entry = match args.next().as_deref() {
        Some("--version" | "-v") => {
            println!("{VERSION}");
            return;
        }
        Some("-e" | "--eval") => match args.next() {
            Some(code) => MainEntry::Eval(code),
            None => usage_error("-e requires an argument"),
        },
        Some(option) if option.starts_with('-') && option != "-" => {
            usage_error(&format!("bad option: {option}"))
        }
        Some(file) => MainEntry::File(file.into()),
        None => usage_error("usage: rustron-node <file> [args…] | -e <code> | --version"),
    };

    let options = RuntimeOptions {
        argv: args.collect(),
        exec_path: std::env::current_exe().unwrap_or_default(),
        cwd: std::env::current_dir().unwrap_or_default(),
        errors: Default::default(),
    };
    let code = Runtime::new(options).and_then(|mut runtime| runtime.run_main(entry));
    match code {
        Ok(code) => exit(code),
        Err(err) => {
            eprintln!("rustron-node: {err:#}");
            exit(1);
        }
    }
}
