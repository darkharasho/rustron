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
        let cwd = OpValue::String(self.cwd.to_string_lossy().into_owned());
        let windows = OpValue::Bool(cfg!(windows));
        let entry = match entry {
            // The loader resolves the file as Node does (extensions, directories) and reads it.
            MainEntry::File(path) => OpValue::Object(vec![
                ("kind".into(), OpValue::String("file".into())),
                (
                    "filename".into(),
                    OpValue::String(resolve(&self.cwd, &path).to_string_lossy().into_owned()),
                ),
                ("cwd".into(), cwd),
                ("windows".into(), windows),
            ]),
            MainEntry::Eval(code) => OpValue::Object(vec![
                ("kind".into(), OpValue::String("eval".into())),
                ("source".into(), OpValue::String(code)),
                ("cwd".into(), cwd),
                ("windows".into(), windows),
            ]),
        };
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
