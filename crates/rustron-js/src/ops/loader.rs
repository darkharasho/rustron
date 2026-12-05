//! The module loader's file access (`internal/loader.js`), kept apart from `fs`:
//!
//! - `loaderReadFile(path)`: the file as UTF-8 text (invalid sequences become U+FFFD);
//! - `loaderStat(path)`: `'file'`, `'dir'`, or `null` when it does not exist or cannot be read;
//! - `loaderRealpath(path)`: the canonical path, with symlinks resolved.

use std::path::{Path, PathBuf};

use super::{OpError, OpRegistry, OpState, OpValue};

pub(super) fn register(registry: &mut OpRegistry) {
    registry.sync("loaderReadFile", read_file);
    registry.sync("loaderStat", stat);
    registry.sync("loaderRealpath", realpath);
}

fn path_arg(args: Vec<OpValue>) -> Result<PathBuf, OpError> {
    match args.into_iter().next() {
        Some(OpValue::String(path)) => Ok(PathBuf::from(path)),
        _ => Err(OpError::with_code(
            "ERR_INVALID_ARG_TYPE",
            "The \"path\" argument must be of type string",
        )),
    }
}

fn read_file(_: &mut OpState, args: Vec<OpValue>) -> Result<OpValue, OpError> {
    let path = path_arg(args)?;
    let bytes = std::fs::read(&path).map_err(|e| OpError::from_io(&e, "open", Some(&path)))?;
    Ok(OpValue::String(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    }))
}

fn stat(_: &mut OpState, args: Vec<OpValue>) -> Result<OpValue, OpError> {
    let path = path_arg(args)?;
    Ok(match std::fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => OpValue::String("dir".into()),
        Ok(_) => OpValue::String("file".into()),
        Err(_) => OpValue::Null,
    })
}

fn realpath(_: &mut OpState, args: Vec<OpValue>) -> Result<OpValue, OpError> {
    let path = path_arg(args)?;
    let real =
        std::fs::canonicalize(&path).map_err(|e| OpError::from_io(&e, "realpath", Some(&path)))?;
    Ok(OpValue::String(
        without_verbatim_prefix(&real)
            .to_string_lossy()
            .into_owned(),
    ))
}

/// Windows' `canonicalize` returns `\\?\C:\x` or `\\?\UNC\server\share\x`; Node's realpath gives
/// `C:\x` and `\\server\share\x`.
fn without_verbatim_prefix(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_prefixes_are_dropped() {
        assert_eq!(
            without_verbatim_prefix(Path::new(r"\\?\C:\x\y.js")),
            Path::new(r"C:\x\y.js")
        );
        assert_eq!(
            without_verbatim_prefix(Path::new(r"\\?\UNC\server\share\x.js")),
            Path::new(r"\\server\share\x.js")
        );
        assert_eq!(
            without_verbatim_prefix(Path::new("/a/b.js")),
            Path::new("/a/b.js")
        );
    }
}
