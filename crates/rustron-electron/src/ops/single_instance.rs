//! The single-instance lock. The endpoint is a Unix socket (`<userData>/RustronSingleton`) or a
//! named pipe (`\\.\pipe\rustron-<hash>`); JS picks the name. The first instance listens. A later
//! one connects, sends one JSON line (`{ argv, cwd, additionalData }`), waits for the line `ok`,
//! and is told it did not get the lock.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use rustron_js::{LocalBoxFuture, OpError, OpRegistry, OpState, OpValue};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Notify;

const IO_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) fn register(registry: &mut OpRegistry) {
    registry.sync("instanceLock", instance_lock);
    // Weak: the lock alone does not keep the process alive (the app's UI link does).
    registry.async_op_weak("instanceAccept", instance_accept);
    registry.sync("instanceRelease", instance_release);
}

/// What the first instance holds.
struct Lock {
    /// `None` while an accept has it.
    listener: Option<imp::Listener>,
    endpoint: String,
    released: Rc<Notify>,
    is_released: Rc<std::cell::Cell<bool>>,
}

fn text(args: &[OpValue], i: usize) -> String {
    match args.get(i) {
        Some(OpValue::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn failure(err: impl std::fmt::Display) -> OpError {
    OpError::with_code("ERR_RUSTRON_SINGLE_INSTANCE", err.to_string())
}

/// `instanceLock(endpoint, payload)`: `true` when this process now holds the lock, `false` when
/// another instance has it (and has been told about this one).
fn instance_lock(state: &mut OpState, args: Vec<OpValue>) -> Result<OpValue, OpError> {
    let (endpoint, payload) = (text(&args, 0), text(&args, 1));
    if state.extra::<Lock>().is_some() {
        return Ok(OpValue::Bool(true));
    }
    match imp::acquire(&endpoint, &payload).map_err(failure)? {
        Some(listener) => {
            state.put_extra(Lock {
                listener: Some(listener),
                endpoint,
                released: Rc::new(Notify::new()),
                is_released: Rc::new(std::cell::Cell::new(false)),
            });
            Ok(OpValue::Bool(true))
        }
        None => Ok(OpValue::Bool(false)),
    }
}

/// `instanceRelease()`: gives the lock up; a pending `instanceAccept` resolves with `null`.
fn instance_release(state: &mut OpState, _: Vec<OpValue>) -> Result<OpValue, OpError> {
    if let Some(lock) = state.take_extra::<Lock>() {
        lock.is_released.set(true);
        lock.released.notify_waiters();
        imp::cleanup(&lock.endpoint);
        drop(lock.listener);
    }
    Ok(OpValue::Undefined)
}

/// `instanceAccept()`: the payload line of the next second instance, or `null` after release.
fn instance_accept(
    state: Rc<RefCell<OpState>>,
    _: Vec<OpValue>,
) -> LocalBoxFuture<'static, Result<OpValue, OpError>> {
    Box::pin(async move {
        let taken = {
            let mut state = state.borrow_mut();
            state.extra::<Lock>().and_then(|lock| {
                lock.listener
                    .take()
                    .map(|l| (l, lock.released.clone(), lock.is_released.clone()))
            })
        };
        let Some((mut listener, released, is_released)) = taken else {
            return Ok(OpValue::Null);
        };
        let result = loop {
            if is_released.get() {
                break None;
            }
            let notified = released.notified();
            tokio::pin!(notified);
            // Register for the notification before looking at the flag again.
            notified.as_mut().enable();
            if is_released.get() {
                break None;
            }
            let line = tokio::select! {
                _ = &mut notified => break None,
                line = imp::next_message(&mut listener) => line,
            };
            match line {
                Ok(Some(line)) => break Some(line),
                // A client that went away or sent nothing: wait for the next one.
                Ok(None) => continue,
                Err(err) => {
                    eprintln!("single-instance lock: {err}");
                    break None;
                }
            }
        };
        // Give the listener back unless the lock was released meanwhile.
        if !is_released.get() {
            if let Some(lock) = state.borrow_mut().extra::<Lock>() {
                lock.listener = Some(listener);
            }
        }
        Ok(result.map_or(OpValue::Null, OpValue::String))
    })
}

/// Reads one line from a connection and answers `ok`.
async fn converse<S>(stream: S) -> std::io::Result<Option<String>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let read = tokio::time::timeout(IO_TIMEOUT, reader.read_line(&mut line)).await;
    match read {
        Ok(Ok(n)) if n > 0 => {}
        _ => return Ok(None),
    }
    let _ = reader.get_mut().write_all(b"ok\n").await;
    let _ = reader.get_mut().flush().await;
    Ok(Some(line.trim_end().to_owned()))
}

/// Sends `payload` to the instance that holds the lock and waits for its `ok`.
fn notify_blocking<S: std::io::Read + std::io::Write>(
    mut stream: S,
    payload: &str,
) -> std::io::Result<()> {
    use std::io::BufRead;
    stream.write_all(payload.replace('\n', " ").as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut reply = String::new();
    std::io::BufReader::new(stream).read_line(&mut reply)?;
    Ok(())
}

#[cfg(unix)]
mod imp {
    use std::io::ErrorKind;
    use std::os::unix::net::UnixStream;
    use std::path::Path;

    use super::{converse, notify_blocking, IO_TIMEOUT};

    pub(super) type Listener = tokio::net::UnixListener;

    pub(super) fn acquire(endpoint: &str, payload: &str) -> Result<Option<Listener>, String> {
        let path = Path::new(endpoint);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        for attempt in 0..2 {
            match Listener::bind(path) {
                Ok(listener) => return Ok(Some(listener)),
                Err(err) if err.kind() == ErrorKind::AddrInUse => {}
                Err(err) => return Err(format!("{endpoint}: {err}")),
            }
            match UnixStream::connect(path) {
                Ok(stream) => {
                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                    notify_blocking(stream, payload).map_err(|e| format!("{endpoint}: {e}"))?;
                    return Ok(None);
                }
                // Nobody listens: a stale socket file. Remove it and take the lock.
                Err(err)
                    if attempt == 0
                        && matches!(
                            err.kind(),
                            ErrorKind::ConnectionRefused | ErrorKind::NotFound
                        ) =>
                {
                    let _ = std::fs::remove_file(path);
                }
                Err(err) => return Err(format!("{endpoint}: {err}")),
            }
        }
        Err(format!("{endpoint}: could not take the lock"))
    }

    pub(super) async fn next_message(listener: &mut Listener) -> std::io::Result<Option<String>> {
        let (stream, _) = listener.accept().await?;
        converse(stream).await
    }

    pub(super) fn cleanup(endpoint: &str) {
        let _ = std::fs::remove_file(endpoint);
    }
}

#[cfg(windows)]
mod imp {
    use std::fs::OpenOptions;
    use std::io::ErrorKind;
    use std::time::Duration;

    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

    use super::{converse, notify_blocking};

    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_PIPE_BUSY: i32 = 231;

    /// The pipe instance waiting for the next client, and the pipe's name.
    pub(super) struct Listener {
        pipe: NamedPipeServer,
        name: String,
    }

    pub(super) fn acquire(endpoint: &str, payload: &str) -> Result<Option<Listener>, String> {
        match ServerOptions::new()
            .first_pipe_instance(true)
            .create(endpoint)
        {
            Ok(pipe) => Ok(Some(Listener {
                pipe,
                name: endpoint.to_owned(),
            })),
            Err(err)
                if err.raw_os_error() == Some(ERROR_ACCESS_DENIED)
                    || err.kind() == ErrorKind::PermissionDenied =>
            {
                // Another instance has the pipe: tell it, waiting out a busy pipe.
                let mut tries = 0;
                loop {
                    match OpenOptions::new().read(true).write(true).open(endpoint) {
                        Ok(file) => {
                            notify_blocking(file, payload)
                                .map_err(|e| format!("{endpoint}: {e}"))?;
                            return Ok(None);
                        }
                        Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && tries < 100 => {
                            tries += 1;
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        Err(e) => return Err(format!("{endpoint}: {e}")),
                    }
                }
            }
            Err(err) => Err(format!("{endpoint}: {err}")),
        }
    }

    pub(super) async fn next_message(listener: &mut Listener) -> std::io::Result<Option<String>> {
        listener.pipe.connect().await?;
        // The next instance first, so a client arriving now finds one.
        let next = ServerOptions::new().create(&listener.name)?;
        let connected = std::mem::replace(&mut listener.pipe, next);
        converse(connected).await
    }

    pub(super) fn cleanup(_endpoint: &str) {}
}

#[cfg(not(any(unix, windows)))]
mod imp {
    pub(super) struct Listener;

    pub(super) fn acquire(_: &str, _: &str) -> Result<Option<Listener>, String> {
        Err("the single-instance lock is not supported on this platform".into())
    }

    pub(super) async fn next_message(_: &mut Listener) -> std::io::Result<Option<String>> {
        Ok(None)
    }

    pub(super) fn cleanup(_: &str) {}
}
