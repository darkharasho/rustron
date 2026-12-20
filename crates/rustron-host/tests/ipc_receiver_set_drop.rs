//! Reproduces the Windows-only abort seen at Servo shutdown (ipc-channel 0.23.1).
//!
//! `OsIpcReceiverSet::drop` cancels every read in flight with `CancelIoEx`. For a read that already
//! completed, that returns `ERROR_NOT_FOUND`; the code then forgets the reader, but the completion
//! packet is still queued on the set's IOCP. The drain loop that follows (it runs when any other
//! reader still has a read in flight) dequeues that packet, finds no reader for it and panics
//! ("got notification for a receiver it doesn't know about"). Unwinding out of `drop` then drops
//! a `MessageReader` that is still in the set, which asserts, and a panic while unwinding aborts
//! the process (0xC0000409). Servo's constellation drops the router's set in `ROUTER.shutdown()`.
//!
//! The scenario runs in a child process because the failure is an abort.

#![cfg(windows)]

use std::process::Command;
use std::time::Duration;

use ipc_channel::ipc::{self, IpcReceiverSet};

const CHILD: &str = "RUSTRON_IPC_SET_DROP_CHILD";

fn scenario() {
    let mut set = IpcReceiverSet::new().unwrap();
    // One idle route keeps a read in flight, so the drain loop runs.
    let (_idle_tx, idle_rx) = ipc::channel::<u32>().unwrap();
    set.add(idle_rx).unwrap();
    // Routes whose read completes before the set is dropped, with no `select` in between.
    let mut senders = Vec::new();
    for _ in 0..4 {
        let (tx, rx) = ipc::channel::<u32>().unwrap();
        set.add(rx).unwrap();
        tx.send(1).unwrap();
        senders.push(tx);
    }
    std::thread::sleep(Duration::from_millis(100));
    drop(set);
}

#[test]
#[ignore = "fails on ipc-channel 0.23.1 (aborts); enable once the Servo/ipc-channel fork carries the fix"]
fn dropping_a_receiver_set_with_a_completed_read_does_not_abort() {
    if std::env::var_os(CHILD).is_some() {
        scenario();
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let out = Command::new(exe)
        .args(["--ignored", "--exact", "dropping_a_receiver_set_with_a_completed_read_does_not_abort", "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "child exit {:?}\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
}
