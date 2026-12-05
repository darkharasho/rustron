//! The event loop: a current-thread Tokio runtime and `LocalSet` that run async ops, plus the
//! phases that call back into JS.
//!
//! One turn runs, in Node's order:
//! 1. timers that are due, each followed by a microtask checkpoint;
//! 2. a wait for I/O: async ops make progress until one completes or the next timer is due (no
//!    wait when immediates are queued);
//! 3. completed async ops, settling their promises, each followed by a checkpoint;
//! 4. the immediates queued before this phase, each followed by a checkpoint.
//!
//! The loop ends when no handle is ref'd and no async op is pending.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use std::time::Instant;

use anyhow::Context as _;
use tokio::sync::Notify;
use tokio::task::LocalSet;

use crate::engine::{Engine, JsError};
use crate::ops::{LocalBoxFuture, OpError, OpValue};

/// The id of the promise an async op settles.
pub(crate) type PromiseId = u32;

type Completion = (PromiseId, Result<OpValue, OpError>);

pub(crate) struct EventLoop {
    // Dropped first: pending op futures go before the runtime that drives them.
    local: LocalSet,
    runtime: tokio::runtime::Runtime,
    completions: Rc<RefCell<VecDeque<Completion>>>,
    completed: Rc<Notify>,
    /// Async ops spawned and not yet settled.
    pending: Cell<usize>,
}

impl EventLoop {
    pub(crate) fn new() -> anyhow::Result<EventLoop> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("starting the Tokio runtime")?;
        Ok(EventLoop {
            local: LocalSet::new(),
            runtime,
            completions: Rc::default(),
            completed: Rc::default(),
            pending: Cell::new(0),
        })
    }

    /// Runs `start` (an async op, which may call Tokio when it builds its future) and spawns the
    /// future; its result settles promise `id`. A panic in the future rejects the promise.
    pub(crate) fn spawn(
        &self,
        id: PromiseId,
        name: &'static str,
        start: impl FnOnce() -> LocalBoxFuture<'static, Result<OpValue, OpError>>,
    ) {
        let future = {
            let _runtime = self.runtime.enter();
            let _local = self.local.enter();
            start()
        };
        self.pending.set(self.pending.get() + 1);
        let completions = self.completions.clone();
        let completed = self.completed.clone();
        self.local.spawn_local(async move {
            let result = CatchUnwind(future).await.unwrap_or_else(|panic| {
                Err(OpError {
                    message: format!("internal error in {name}: {panic}"),
                    ..OpError::default()
                })
            });
            completions.borrow_mut().push_back((id, result));
            completed.notify_one();
        });
    }

    /// Lets async ops run until one completes or `deadline` passes (`None`: no deadline). They
    /// always get at least one turn, even when `deadline` has passed.
    fn wait(&self, deadline: Option<Instant>) {
        let completions = &self.completions;
        let completed = &self.completed;
        self.runtime.block_on(self.local.run_until(async move {
            tokio::task::yield_now().await;
            if !completions.borrow().is_empty() {
                return;
            }
            match deadline {
                Some(deadline) => {
                    let deadline = tokio::time::Instant::from_std(deadline);
                    let _ = tokio::time::timeout_at(deadline, completed.notified()).await;
                }
                None => completed.notified().await,
            }
        }));
    }

    fn take_completion(&self) -> Option<Completion> {
        let completion = self.completions.borrow_mut().pop_front()?;
        self.pending.set(self.pending.get() - 1);
        Some(completion)
    }

    fn has_completions(&self) -> bool {
        !self.completions.borrow().is_empty()
    }
}

/// Whether anything keeps the loop alive: a ref'd handle or a pending async op.
pub(crate) fn alive(engine: &Engine) -> bool {
    engine.state().borrow().handles.any_refed() || engine.event_loop().pending.get() > 0
}

/// Runs the loop until nothing keeps it alive. `process.exit()` or a fatal error (an uncaught
/// exception or unhandled rejection that no listener handles) ends it with `Err`.
pub(crate) fn run(engine: &mut Engine) -> Result<(), JsError> {
    let state = engine.state();
    let event_loop = engine.event_loop();
    let alive = || state.borrow().handles.any_refed() || event_loop.pending.get() > 0;
    while alive() {
        let now = Instant::now();
        loop {
            let due = state.borrow_mut().timers.pop_due(now);
            let Some(id) = due else { break };
            engine.call_hook("runTimer", OpValue::Number(id.0.into()))?;
            engine.checkpoint()?;
        }

        if !alive() {
            break;
        }
        let deadline = {
            let mut state = state.borrow_mut();
            if state.timers.has_immediates() || event_loop.has_completions() {
                Some(now)
            } else {
                state.timers.next_deadline()
            }
        };
        event_loop.wait(deadline);

        while let Some((id, result)) = event_loop.take_completion() {
            engine.settle(id, result)?;
            engine.checkpoint()?;
        }

        // Only those queued before this phase; ones they queue wait for the next turn.
        let queued = state.borrow_mut().timers.take_immediates();
        for id in queued {
            if !state.borrow_mut().start_immediate(id) {
                continue;
            }
            engine.call_hook("runImmediate", OpValue::Number(id.0.into()))?;
            engine.checkpoint()?;
        }
    }
    Ok(())
}

/// A future whose panic is caught and returned as its message.
struct CatchUnwind(LocalBoxFuture<'static, Result<OpValue, OpError>>);

impl Future for CatchUnwind {
    type Output = Result<Result<OpValue, OpError>, String>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let future = &mut self.0;
        match std::panic::catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(cx))) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(result)) => Poll::Ready(Ok(result)),
            Err(panic) => Poll::Ready(Err(panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default())),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::ops::{OpRegistry, OpState};
    use crate::RuntimeOptions;

    /// `sleepEcho(ms, value)`: `value` after `ms` milliseconds.
    fn sleep_echo(
        _: Rc<RefCell<OpState>>,
        args: Vec<OpValue>,
    ) -> LocalBoxFuture<'static, Result<OpValue, OpError>> {
        Box::pin(async move {
            let Some(OpValue::Number(ms)) = args.first() else {
                return Err(OpError::with_code("ERR_INVALID_ARG_TYPE", "ms"));
            };
            tokio::time::sleep(Duration::from_millis(*ms as u64)).await;
            Ok(args.get(1).cloned().unwrap_or(OpValue::Undefined))
        })
    }

    fn fail_later(
        _: Rc<RefCell<OpState>>,
        _: Vec<OpValue>,
    ) -> LocalBoxFuture<'static, Result<OpValue, OpError>> {
        Box::pin(async {
            tokio::task::yield_now().await;
            Err(OpError::with_code("ERR_TEST", "failed later"))
        })
    }

    fn panic_later(
        _: Rc<RefCell<OpState>>,
        _: Vec<OpValue>,
    ) -> LocalBoxFuture<'static, Result<OpValue, OpError>> {
        Box::pin(async {
            tokio::task::yield_now().await;
            panic!("op blew up")
        })
    }

    /// `record(value)`: appends `value` to the resource table, in order.
    fn record(state: &mut OpState, args: Vec<OpValue>) -> Result<OpValue, OpError> {
        state
            .resources
            .add(args.into_iter().next().unwrap_or(OpValue::Undefined));
        Ok(OpValue::Undefined)
    }

    /// Runs `main`, the body of `(ops) => { ... }`, and the loop; returns the recorded values.
    fn run_loop(main: &str) -> Result<Vec<OpValue>, JsError> {
        let mut registry = OpRegistry::default();
        registry.async_op("sleepEcho", sleep_echo);
        registry.async_op("failLater", fail_later);
        registry.async_op("panicLater", panic_later);
        registry.sync("record", record);
        let options = RuntimeOptions {
            argv: vec![],
            exec_path: "x".into(),
            cwd: ".".into(),
        };
        let mut engine = Engine::new(registry, OpState::new(options)).unwrap();
        let source = format!("(ops) => ({{ main() {{ {main} }} }})");
        engine.bootstrap(&source, "test-loop", &[])?;
        engine.call_hook("main", OpValue::Undefined)?;
        // Pending op promises, the hooks and tracked rejections are only reachable from Rust.
        engine.gc();
        engine.checkpoint()?;
        engine.gc();
        run(&mut engine)?;
        let state = engine.state();
        let mut state = state.borrow_mut();
        Ok((1..)
            .map_while(|id| state.resources.take::<OpValue>(id))
            .collect())
    }

    fn s(v: &str) -> OpValue {
        OpValue::String(v.into())
    }

    #[test]
    fn async_ops_return_promises_and_keep_the_loop_alive() {
        let recorded = run_loop(
            "const p = ops.sleepEcho(20, 'slow'); ops.record(p instanceof Promise); \
             p.then((v) => ops.record(v)); \
             ops.sleepEcho(1, { fast: [1] }).then((v) => ops.record(v.fast[0]));",
        )
        .unwrap();
        assert_eq!(
            recorded,
            vec![OpValue::Bool(true), OpValue::Number(1.0), s("slow")]
        );
    }

    #[test]
    fn async_op_errors_reject_with_the_plain_error() {
        let recorded = run_loop(
            "ops.failLater().catch((e) => { ops.record(e.code); ops.record(e.message); });",
        )
        .unwrap();
        assert_eq!(recorded, vec![s("ERR_TEST"), s("failed later")]);
    }

    #[test]
    fn async_op_panics_reject() {
        let recorded = run_loop("ops.panicLater().catch((e) => ops.record(e.message));").unwrap();
        assert_eq!(
            recorded,
            vec![s("internal error in panicLater: op blew up")]
        );
    }

    #[test]
    fn async_ops_await_in_sequence() {
        let recorded = run_loop(
            "(async () => { for (const v of ['a', 'b', 'c']) ops.record(await ops.sleepEcho(1, v)); })();",
        )
        .unwrap();
        assert_eq!(recorded, vec![s("a"), s("b"), s("c")]);
    }

    #[test]
    fn many_pending_promises_survive_gc() {
        let recorded = run_loop(
            "const all = []; for (let i = 0; i < 200; i++) all.push(ops.sleepEcho(i % 7, { i }).then((v) => v.i)); \
             Promise.all(all).then((v) => ops.record(v.reduce((a, b) => a + b, 0)));",
        )
        .unwrap();
        assert_eq!(
            recorded,
            vec![OpValue::Number((0..200).sum::<i32>().into())]
        );
    }

    #[test]
    fn a_rejection_tracked_across_gc_is_still_reported() {
        let err = run_loop("Promise.reject(new Error('kept'));").unwrap_err();
        assert!(
            err.message().starts_with("Error: kept\n    at "),
            "{}",
            err.message()
        );
    }

    #[test]
    fn an_unhandled_op_rejection_is_fatal() {
        let err = run_loop("ops.failLater(); ops.sleepEcho(5000);").unwrap_err();
        assert!(
            err.message().starts_with("UnhandledPromiseRejection: ")
                && err.message().contains("#<Object>"),
            "{}",
            err.message()
        );
    }
}
