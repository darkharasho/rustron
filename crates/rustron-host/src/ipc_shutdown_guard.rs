//! Workaround for an ipc-channel 0.23.1 bug that aborts the process while Servo shuts down on
//! Windows. This is not a fix; the fix belongs in ipc-channel (the Servo fork, plan task 12).
//!
//! The bug: `OsIpcReceiverSet::drop` cancels each read in flight with `CancelIoEx`. A read that
//! completed in the meantime answers `ERROR_NOT_FOUND`; the set forgets that reader, but its
//! completion packet is still queued on the set's IOCP. The drain loop that follows dequeues the
//! packet, finds no reader for it and panics ("ReceiverSet got notification for a receiver it
//! doesn't know about"). Unwinding out of `drop` then drops a `MessageReader` that is still in the
//! set, whose `cancel_io` asserts, and a panic while unwinding aborts the process with 0xC0000409.
//! Servo's constellation drops the router's set in `ROUTER.shutdown()`, the last thing it does
//! after flushing every thread and storage, so a completion arriving at that moment (a thread or
//! content process closing its channels) triggers it. Servo issues 37187 and 39440 are the same.
//!
//! The workaround: the panic hook of the `router-proxy` thread, when it sees that exact message
//! after the shutdown has begun, ends the process with the exit code the app already settled on,
//! instead of letting the unwind abort. Before [`arm`] is called (during normal running) the
//! panic is reported as usual.

#[cfg(windows)]
mod imp {
    use std::io::Write;
    use std::panic::{self, PanicHookInfo};
    use std::sync::atomic::{AtomicI32, Ordering};

    const NOT_ARMED: i32 = i32::MIN;
    static EXIT_CODE: AtomicI32 = AtomicI32::new(NOT_ARMED);

    const MESSAGE: &str = "got notification for a receiver it doesn't know about";

    fn is_router_shutdown_panic(info: &PanicHookInfo<'_>) -> bool {
        if std::thread::current().name() != Some("router-proxy") {
            return false;
        }
        // `Display` carries the message however the payload was built (&str or formatted).
        info.to_string().contains(MESSAGE)
    }

    pub fn install() {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let code = EXIT_CODE.load(Ordering::SeqCst);
            if code != NOT_ARMED && is_router_shutdown_panic(info) {
                // One line, so CI can count how often the race still happens.
                eprintln!("rustron-host: ipc-channel shutdown race (known bug), exiting {code}");
                let _ = std::io::stdout().flush();
                std::process::exit(code);
            }
            previous(info);
        }));
    }

    pub fn arm(code: i32) {
        EXIT_CODE.store(code, Ordering::SeqCst);
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn install() {}
    pub fn arm(_code: i32) {}
}

/// Installs the panic hook. Call once, first thing in `main`.
pub fn install() {
    imp::install();
}

/// The process is shutting down and will exit with `code`: from here the router-shutdown panic
/// ends the process with it.
pub fn arm(code: i32) {
    imp::arm(code);
}
