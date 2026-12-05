//! Engine primitives for `internal/process.js`, added to `ops`:
//!
//! - `terminate(code)`: stops all JS at once with an uncatchable error (no `catch` or `finally`
//!   runs), and makes the run end with exit code `code` (`process.exit`, and fatal errors once JS
//!   has reported them). The process itself exits only after `Runtime::run_main` returns, so the
//!   engine shuts down cleanly.
//! - `runMicrotasks()`: runs queued promise jobs until none are left (Node's `runMicrotasks`, for
//!   `processTicksAndRejections`).
//! - `takeRejections()`: the promises rejected without a handler since the last call, oldest
//!   first. A promise that gets a handler in the meantime drops out.
//! - `heapStats()`: `{ heapUsed, heapTotal }` in bytes, for `process.memoryUsage()`.

use std::ptr::{self, NonNull};

use mozjs::context::{JSContext, RawJSContext};
use mozjs::jsapi::{
    CallArgs, JSGCParamKey, JSObject, JS_DefineElement, JS_GetContextPrivate, JS_GetGCParameter,
    NewArrayObject1, ReportUncatchableException, Value, JSPROP_ENUMERATE,
};
use mozjs::jsval::{ObjectValue, UndefinedValue};
use mozjs::rooted;

use super::convert::{from_op_value, to_op_value};
use super::{guarded, jobs, report, NativeFn, OpContext};
use crate::ops::OpValue;

pub(super) const NATIVES: &[(&str, NativeFn)] = &[
    ("terminate", terminate),
    ("runMicrotasks", run_microtasks),
    ("takeRejections", take_rejections),
    ("heapStats", heap_stats),
];

unsafe fn context<'a>(raw: *mut RawJSContext) -> &'a OpContext {
    &*(JS_GetContextPrivate(raw) as *const OpContext)
}

unsafe extern "C" fn terminate(raw: *mut RawJSContext, argc: u32, vp: *mut Value) -> bool {
    let args = CallArgs::from_vp(vp, argc);
    guarded(raw, "terminate", || {
        let mut cx = JSContext::from_ptr(NonNull::new(raw).unwrap());
        let code = match to_op_value(&mut cx, args.get(0)) {
            Ok(OpValue::Number(n)) if n.is_finite() => n as i32,
            _ => {
                report(raw, "terminate(code: number)");
                return false;
            }
        };
        context(raw).exit_code.set(Some(code));
        ReportUncatchableException(raw);
        false
    })
}

unsafe extern "C" fn run_microtasks(raw: *mut RawJSContext, argc: u32, vp: *mut Value) -> bool {
    let args = CallArgs::from_vp(vp, argc);
    guarded(raw, "runMicrotasks", || {
        if !jobs::run_microtasks(raw) {
            return false;
        }
        args.rval().set(UndefinedValue());
        true
    })
}

unsafe extern "C" fn take_rejections(raw: *mut RawJSContext, argc: u32, vp: *mut Value) -> bool {
    let args = CallArgs::from_vp(vp, argc);
    guarded(raw, "takeRejections", || {
        // The promises stay in the traced list until the array holds them.
        let roots = &context(raw).roots;
        let count = roots.rejected.borrow().len();
        rooted!(in(raw) let array = NewArrayObject1(raw, count));
        if array.get().is_null() {
            return false;
        }
        rooted!(in(raw) let mut promise = ptr::null_mut::<JSObject>());
        rooted!(in(raw) let mut item = UndefinedValue());
        for i in 0..count {
            promise.set(roots.rejected.borrow()[i].get());
            item.set(ObjectValue(promise.get()));
            if !JS_DefineElement(
                raw,
                array.handle().into(),
                i as u32,
                item.handle().into(),
                JSPROP_ENUMERATE as u32,
            ) {
                return false;
            }
        }
        jobs::take_rejected(roots);
        args.rval().set(ObjectValue(array.get()));
        true
    })
}

unsafe extern "C" fn heap_stats(raw: *mut RawJSContext, argc: u32, vp: *mut Value) -> bool {
    let args = CallArgs::from_vp(vp, argc);
    guarded(raw, "heapStats", || {
        let used = f64::from(JS_GetGCParameter(raw, JSGCParamKey::JSGC_BYTES));
        let stats = OpValue::Object(vec![
            ("heapUsed".into(), OpValue::Number(used)),
            ("heapTotal".into(), OpValue::Number(used)),
        ]);
        let mut cx = JSContext::from_ptr(NonNull::new(raw).unwrap());
        from_op_value(&mut cx, &stats, args.rval())
    })
}
