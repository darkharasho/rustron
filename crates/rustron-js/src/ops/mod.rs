//! The typed boundary between JavaScript and Rust.
//!
//! A sync op is a plain Rust function over [`OpValue`]s. JS calls it as `ops.<name>(...args)`: the
//! engine converts the arguments, runs the op and converts the result back, or throws the
//! [`OpError`] as a plain `{ code, errno, syscall, path, dest, message }` object that
//! `internal/errors.js` turns into a Node-style error.

mod errno;
mod stdio;

use std::any::Any;
use std::collections::HashMap;
use std::path::Path;

use crate::RuntimeOptions;

/// A JS value as an op sees it.
///
/// `Bytes` is a `Uint8Array` (so also a `Buffer`). JS strings become Rust strings with lone
/// surrogates replaced by U+FFFD. Objects are their own enumerable string-keyed properties, in
/// property order.
#[derive(Clone, Debug, PartialEq)]
pub enum OpValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    BigInt(i64),
    String(String),
    Bytes(Vec<u8>),
    Array(Vec<OpValue>),
    Object(Vec<(String, OpValue)>),
}

/// An op failure. System errors carry `code`, `errno` and `syscall` (and `path`/`dest` when
/// relevant) and `message` is libuv's description, such as `no such file or directory`; other
/// errors carry only `message` and maybe a `code` such as `ERR_INVALID_ARG_VALUE`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpError {
    pub code: Option<String>,
    pub errno: Option<i32>,
    pub syscall: Option<String>,
    pub path: Option<String>,
    pub dest: Option<String>,
    pub message: String,
}

impl OpError {
    /// A Node-style system error: `code`, `errno` (libuv's number: negative errno on POSIX,
    /// libuv's own table on Windows) and description from `err`.
    pub fn from_io(err: &std::io::Error, syscall: &str, path: Option<&Path>) -> OpError {
        let sys = errno::describe(err);
        OpError {
            code: Some(sys.code.to_owned()),
            errno: Some(sys.errno),
            syscall: Some(syscall.to_owned()),
            path: path.map(|p| p.to_string_lossy().into_owned()),
            dest: None,
            message: sys.message,
        }
    }

    /// A non-system error with a Node error code, such as `ERR_INVALID_ARG_VALUE`.
    pub fn with_code(code: &str, message: impl Into<String>) -> OpError {
        OpError {
            code: Some(code.to_owned()),
            message: message.into(),
            ..OpError::default()
        }
    }

    /// The value JS receives as the thrown object.
    pub(crate) fn to_op_value(&self) -> OpValue {
        let text = |v: &Option<String>| v.clone().map(OpValue::String);
        let fields = [
            ("code", text(&self.code)),
            ("errno", self.errno.map(|n| OpValue::Number(n.into()))),
            ("syscall", text(&self.syscall)),
            ("path", text(&self.path)),
            ("dest", text(&self.dest)),
            ("message", Some(OpValue::String(self.message.clone()))),
        ];
        OpValue::Object(
            fields
                .into_iter()
                .filter_map(|(k, v)| Some((k.to_owned(), v?)))
                .collect(),
        )
    }
}

/// Owned Rust objects that JS refers to by a numeric id (files, sockets, child processes...).
#[derive(Default)]
pub struct ResourceTable {
    next_id: u32,
    entries: HashMap<u32, Box<dyn Any>>,
}

impl ResourceTable {
    /// Stores `value` and returns its id. Ids start at 1 and are never reused.
    pub fn add<T: 'static>(&mut self, value: T) -> u32 {
        self.next_id += 1;
        self.entries.insert(self.next_id, Box::new(value));
        self.next_id
    }

    /// The resource with `id`, if it exists and is a `T`.
    pub fn get<T: 'static>(&mut self, id: u32) -> Option<&mut T> {
        self.entries.get_mut(&id)?.downcast_mut()
    }

    /// Removes and returns the resource with `id` if it is a `T`; otherwise leaves it in place.
    pub fn take<T: 'static>(&mut self, id: u32) -> Option<T> {
        if !self.entries.get(&id)?.is::<T>() {
            return None;
        }
        self.entries.remove(&id)?.downcast().ok().map(|b| *b)
    }

    /// Drops the resource with `id`. Returns whether it existed.
    pub fn close(&mut self, id: u32) -> bool {
        self.entries.remove(&id).is_some()
    }
}

/// What every op can reach.
pub struct OpState {
    pub resources: ResourceTable,
    pub options: RuntimeOptions,
}

pub type SyncOp = fn(&mut OpState, Vec<OpValue>) -> Result<OpValue, OpError>;

/// The ops JS sees as `ops.<name>`.
#[derive(Default)]
pub struct OpRegistry {
    sync: Vec<(&'static str, SyncOp)>,
}

impl OpRegistry {
    /// Registers a sync op. Panics if `name` is already taken.
    pub fn sync(&mut self, name: &'static str, f: SyncOp) {
        assert!(
            !self.sync.iter().any(|(n, _)| *n == name),
            "op {name} registered twice"
        );
        self.sync.push((name, f));
    }

    pub(crate) fn sync_ops(&self) -> &[(&'static str, SyncOp)] {
        &self.sync
    }

    /// Every built-in op.
    pub(crate) fn builtin() -> OpRegistry {
        let mut registry = OpRegistry::default();
        stdio::register(&mut registry);
        registry
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn resource_table_add_get_take_close() {
        let mut table = ResourceTable::default();
        let a = table.add(String::from("a"));
        let b = table.add(7u32);
        assert_ne!(a, b);
        assert_eq!(table.get::<String>(a).map(|s| s.as_str()), Some("a"));
        table.get::<String>(a).unwrap().push('!');
        assert!(table.get::<u32>(a).is_none(), "wrong type is None");
        assert!(table.take::<u32>(a).is_none(), "wrong type is not taken");
        assert_eq!(table.take::<String>(a).as_deref(), Some("a!"));
        assert!(table.get::<String>(a).is_none());
        assert!(table.close(b));
        assert!(!table.close(b));
        assert!(table.add(()) > b, "ids are not reused");
    }

    #[test]
    fn from_io_not_found() {
        let err = io::Error::from(io::ErrorKind::NotFound);
        let op = OpError::from_io(&err, "open", Some(Path::new("/nope")));
        assert_eq!(op.code.as_deref(), Some("ENOENT"));
        assert_eq!(op.errno, Some(if cfg!(windows) { -4058 } else { -2 }));
        assert_eq!(op.syscall.as_deref(), Some("open"));
        assert_eq!(op.path.as_deref(), Some("/nope"));
        assert_eq!(op.message, "no such file or directory");
    }

    #[test]
    fn from_io_raw_os_error() {
        let real = std::fs::File::open("/definitely/not/here").unwrap_err();
        let op = OpError::from_io(&real, "open", None);
        assert_eq!(op.code.as_deref(), Some("ENOENT"));
        assert_eq!(op.errno, Some(if cfg!(windows) { -4058 } else { -2 }));
        assert_eq!(op.path, None);
    }

    #[cfg(unix)]
    #[test]
    fn from_io_posix_errno_is_negated() {
        let op = OpError::from_io(&io::Error::from_raw_os_error(libc::EACCES), "open", None);
        assert_eq!(op.code.as_deref(), Some("EACCES"));
        assert_eq!(op.errno, Some(-libc::EACCES));
        assert_eq!(op.message, "permission denied");
    }

    #[test]
    #[should_panic(expected = "registered twice")]
    fn duplicate_op_panics() {
        fn op(_: &mut OpState, _: Vec<OpValue>) -> Result<OpValue, OpError> {
            Ok(OpValue::Undefined)
        }
        let mut registry = OpRegistry::default();
        registry.sync("x", op);
        registry.sync("x", op);
    }
}
