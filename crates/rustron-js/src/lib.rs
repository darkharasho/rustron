//! Node-style main-process JavaScript on SpiderMonkey.
//!
//! [`Runtime`] owns one JS runtime. Its built-ins are JavaScript embedded from `js/`
//! ([`JS_SOURCES`]) on top of Rust ops ([`ops`]).

// `OpError` mirrors Node's error fields by design; ops return it by value.
#![allow(clippy::result_large_err)]

mod engine;
mod event_loop;
pub mod ops;

use std::path::{Component, Path, PathBuf};

use anyhow::bail;

pub use ops::{
    AsyncOp, HandleId, LocalBoxFuture, OpError, OpRegistry, OpState, OpValue, ResourceTable, SyncOp,
};

include!(concat!(env!("OUT_DIR"), "/js_sources.rs"));

const BOOTSTRAP: &str = "internal/bootstrap.js";

#[derive(Clone, Debug)]
pub struct RuntimeOptions {
    /// Arguments after the script (or after `-e <code>`).
    pub argv: Vec<String>,
    pub exec_path: PathBuf,
    pub cwd: PathBuf,
}

pub enum MainEntry {
    File(PathBuf),
    Eval(String),
}

pub struct Runtime {
    engine: engine::Engine,
    cwd: PathBuf,
}

impl Runtime {
    pub fn new(options: RuntimeOptions) -> anyhow::Result<Runtime> {
        let cwd = options.cwd.clone();
        let state = OpState::new(options);
        let engine = engine::Engine::new(OpRegistry::builtin(), state)?;
        Ok(Runtime { engine, cwd })
    }

    /// Runs the main script, then the event loop until nothing keeps it alive, and returns the
    /// process exit code. An uncaught exception or unhandled rejection is printed to stderr and
    /// gives exit code 1, as in Node.
    pub fn run_main(&mut self, entry: MainEntry) -> anyhow::Result<i32> {
        let (kind, filename, source) = match entry {
            MainEntry::File(path) => {
                let path = resolve(&self.cwd, &path);
                let bytes = match read_entry(&path) {
                    Ok(bytes) => bytes,
                    Err(message) => {
                        eprintln!("{message}");
                        return Ok(1);
                    }
                };
                let source = String::from_utf8_lossy(&bytes);
                let source = source
                    .strip_prefix('\u{FEFF}')
                    .unwrap_or(&source)
                    .to_owned();
                ("file", path.to_string_lossy().into_owned(), source)
            }
            MainEntry::Eval(code) => ("eval", "[eval]".to_owned(), code),
        };
        let entry = OpValue::Object(vec![
            ("kind".into(), OpValue::String(kind.into())),
            ("filename".into(), OpValue::String(filename)),
            ("source".into(), OpValue::String(source)),
        ]);
        let engine = &mut self.engine;
        let run = || -> Result<OpValue, engine::JsException> {
            engine.bootstrap(source_of(BOOTSTRAP), "node:internal/bootstrap", JS_SOURCES)?;
            let code = engine.call_hook("runMain", entry)?;
            engine.checkpoint()?;
            event_loop::run(engine)?;
            Ok(code)
        };
        match run() {
            Ok(OpValue::Number(code)) => Ok(code as i32),
            Ok(other) => bail!("runMain returned {other:?}, not an exit code"),
            Err(exception) => {
                eprintln!("{}", exception.0);
                Ok(1)
            }
        }
    }
}

/// The entry script's bytes, or the message to print: Node's `Cannot find module` when it is
/// missing or a directory (the module loader will look inside directories), else the system error
/// as Node formats it (`Error: EACCES: permission denied, open '<path>'`).
fn read_entry(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;

    let not_found = || format!("Error: Cannot find module '{}'", path.display());
    if path.is_dir() {
        return Err(not_found());
    }
    let mut file = std::fs::File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            not_found()
        } else {
            system_error(&OpError::from_io(&e, "open", Some(path)))
        }
    })?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| system_error(&OpError::from_io(&e, "read", None)))?;
    Ok(bytes)
}

/// `Error: CODE: description, syscall 'path'`, as `internal/errors.js` builds it.
fn system_error(err: &OpError) -> String {
    let mut message = format!(
        "Error: {}: {}, {}",
        err.code.as_deref().unwrap_or("UNKNOWN"),
        err.message,
        err.syscall.as_deref().unwrap_or("")
    );
    if let Some(path) = &err.path {
        message.push_str(&format!(" '{path}'"));
    }
    message
}

fn source_of(path: &str) -> &'static str {
    JS_SOURCES
        .iter()
        .find(|(p, _)| *p == path)
        .map(|(_, s)| *s)
        .expect("embedded JS source")
}

/// `path` made absolute against `cwd` and normalised lexically, like Node's `path.resolve`.
fn resolve(cwd: &Path, path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in cwd.join(path).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_is_lexical() {
        let cwd = Path::new("/work/dir");
        assert_eq!(
            resolve(cwd, Path::new("./a/../b.js")),
            Path::new("/work/dir/b.js")
        );
        assert_eq!(resolve(cwd, Path::new("../x.js")), Path::new("/work/x.js"));
        assert_eq!(
            resolve(cwd, Path::new("/abs/./y.js")),
            Path::new("/abs/y.js")
        );
    }

    #[test]
    fn sources_are_embedded() {
        assert!(source_of(BOOTSTRAP).contains("function bootstrap(ops, sources)"));
        assert!(JS_SOURCES.iter().any(|(p, _)| *p == "internal/console.js"));
    }
}
