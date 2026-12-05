//! The SpiderMonkey layer: the only module with `unsafe` mozjs code.
//!
//! One JS runtime with one global (standard classes, one realm), the op functions JS calls, the
//! `compileFunction` primitive, and uncaught-exception formatting.

mod convert;

use std::cell::RefCell;
use std::ffi::{c_char, c_void, CString};
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use anyhow::{anyhow, bail};
use mozjs::context::{JSContext, RawJSContext};
use mozjs::gc::Traceable;
use mozjs::jsapi::{
    CallArgs, CompileFunction, ExceptionStackBehavior, GetFunctionNativeReserved, Heap,
    InitRealmStandardClasses, JSObject, JSTracer, JS_AddExtraGCRootsTracer, JS_CallFunctionValue,
    JS_ClearPendingException, JS_DefineProperty, JS_GetContextPrivate, JS_GetFunctionObject,
    JS_GetPendingException, JS_GetProperty, JS_NewGlobalObject, JS_NewPlainObject,
    JS_RemoveExtraGCRootsTracer, JS_ReportErrorUTF8, JS_SetContextPrivate, JS_SetPendingException,
    NewFunctionWithReserved, OnNewGlobalHookOption, SetFunctionNativeReserved, SupportUnscopables,
    Value, JSPROP_ENUMERATE,
};
use mozjs::jsval::{Int32Value, ObjectValue, UndefinedValue};
use mozjs::realm::AutoRealm;
use mozjs::rooted;
use mozjs::rust::{
    transform_str_to_source_text, transform_u16_to_source_text, CompileOptionsWrapper,
    EnvironmentChain, JSEngine, JSEngineHandle, RealmOptions, Runtime as JsRuntime,
    SIMPLE_GLOBAL_CLASS,
};

use crate::ops::{OpRegistry, OpState, OpValue};
use convert::{from_op_value, to_op_value, ConvertError};

/// An exception that escaped to Rust, formatted like Node's `Error: message\n    at ...`.
#[derive(Debug)]
pub(crate) struct JsException(pub String);

/// What op natives reach through the context private.
struct OpContext {
    registry: OpRegistry,
    state: Rc<RefCell<OpState>>,
}

// Fields drop in order: the global's root and the op context first, then the runtime, then the
// live count.
pub(crate) struct Engine {
    global: Box<Heap<*mut JSObject>>,
    ops: Box<OpContext>,
    runtime: JsRuntime,
    _live: LiveEngine,
}

struct LiveEngine;

impl LiveEngine {
    fn new() -> LiveEngine {
        LIVE_ENGINES.fetch_add(1, Ordering::SeqCst);
        LiveEngine
    }
}

impl Drop for LiveEngine {
    fn drop(&mut self) {
        LIVE_ENGINES.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Engines alive in this process (on any thread).
static LIVE_ENGINES: AtomicUsize = AtomicUsize::new(0);

/// SpiderMonkey can be initialised once per process and never again after shutdown, so it is
/// initialised on first use and shut down at process exit. Shutting down matters: without it,
/// SpiderMonkey's static destructors run while its helper threads hold their locks, and the
/// process crashes on the way out.
fn engine_handle() -> anyhow::Result<JSEngineHandle> {
    static HANDLE: OnceLock<Result<JSEngineHandle, String>> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let engine = JSEngine::init().map_err(|e| format!("{e:?}"))?;
            let handle = engine.handle();
            // Shut down through `shutdown_at_exit` instead (the wrapper would need every
            // handle dropped, and `HANDLE` lives forever).
            std::mem::forget(engine);
            // Registered after JS_Init, so it runs before SpiderMonkey's static destructors.
            unsafe { libc::atexit(shutdown_at_exit) };
            Ok(handle)
        })
        .clone()
        .map_err(|e| anyhow!("initialising SpiderMonkey: {e}"))
}

/// Every `Engine` must be dropped before the process exits; a live one makes shutdown unsafe,
/// and then it is skipped.
extern "C" fn shutdown_at_exit() {
    if LIVE_ENGINES.load(Ordering::SeqCst) == 0 {
        unsafe { mozjs::jsapi::JS_ShutDown() };
    }
}

unsafe extern "C" fn trace_global(trc: *mut JSTracer, data: *mut c_void) {
    (*(data as *const Heap<*mut JSObject>)).trace(trc);
}

impl Engine {
    pub(crate) fn new(registry: OpRegistry, state: OpState) -> anyhow::Result<Engine> {
        let mut runtime = JsRuntime::new(engine_handle()?);
        let global = Heap::boxed(ptr::null_mut());
        let ops = Box::new(OpContext {
            registry,
            state: Rc::new(RefCell::new(state)),
        });
        unsafe {
            let raw = runtime.cx().raw_cx();
            let options = RealmOptions::default();
            let obj = JS_NewGlobalObject(
                raw,
                &SIMPLE_GLOBAL_CLASS,
                ptr::null_mut(),
                OnNewGlobalHookOption::FireOnNewGlobalHook,
                &*options,
            );
            if obj.is_null() {
                bail!("could not create the JS global object");
            }
            global.set(obj);
            if !JS_AddExtraGCRootsTracer(
                raw,
                Some(trace_global),
                &*global as *const _ as *mut c_void,
            ) {
                bail!("could not root the JS global object");
            }
            JS_SetContextPrivate(raw, &*ops as *const OpContext as *mut c_void);
        }
        // From here on, `Drop` undoes the tracer and the context private.
        let mut engine = Engine {
            global,
            ops,
            runtime,
            _live: LiveEngine::new(),
        };
        let global = NonNull::new(engine.global.get()).expect("global is set");
        let mut realm = AutoRealm::new(engine.runtime.cx(), global);
        if !unsafe { InitRealmStandardClasses(realm.raw_cx()) } {
            bail!("could not initialise the JS standard classes");
        }
        drop(realm);
        Ok(engine)
    }

    /// Evaluates `source`, a function expression `(ops, sources) => runMain`, calls it, then calls
    /// `runMain(arg)` and returns its result.
    pub(crate) fn call_bootstrap(
        &mut self,
        source: &str,
        filename: &str,
        sources: &[(&str, &str)],
        arg: OpValue,
    ) -> Result<OpValue, JsException> {
        let global = NonNull::new(self.global.get()).expect("global is set");
        let registry = &self.ops.registry;
        let mut realm = AutoRealm::new(self.runtime.cx(), global);
        let cx: &mut JSContext = &mut realm;
        unsafe {
            let raw = cx.raw_cx();
            rooted!(in(raw) let global = global.as_ptr());
            rooted!(in(raw) let mut bootstrap = UndefinedValue());
            let filename = CString::new(filename).expect("no NUL in bootstrap filename");
            let options = CompileOptionsWrapper::new(cx, filename, 1);
            let mut text = transform_str_to_source_text(source);
            if !mozjs::jsapi::Evaluate2(raw, options.ptr, &mut text, bootstrap.handle_mut().into())
            {
                return Err(take_exception(cx));
            }

            rooted!(in(raw) let ops = make_ops_object(cx, registry));
            if ops.get().is_null() {
                return Err(take_exception(cx));
            }
            let sources = OpValue::Object(
                sources
                    .iter()
                    .map(|(k, v)| (k.to_string(), OpValue::String(v.to_string())))
                    .collect(),
            );
            rooted!(in(raw) let mut sources_val = UndefinedValue());
            if !from_op_value(cx, &sources, sources_val.handle_mut().into()) {
                return Err(take_exception(cx));
            }
            rooted!(in(raw) let args = mozjs::gc::ValueArray::<2>::new([ObjectValue(ops.get()), sources_val.get()]));
            rooted!(in(raw) let mut run_main = UndefinedValue());
            if !JS_CallFunctionValue(
                raw,
                global.handle().into(),
                bootstrap.handle().into(),
                &(&args).into(),
                run_main.handle_mut().into(),
            ) {
                return Err(take_exception(cx));
            }

            rooted!(in(raw) let mut arg_val = UndefinedValue());
            if !from_op_value(cx, &arg, arg_val.handle_mut().into()) {
                return Err(take_exception(cx));
            }
            rooted!(in(raw) let args = mozjs::gc::ValueArray::<1>::new([arg_val.get()]));
            rooted!(in(raw) let mut result = UndefinedValue());
            if !JS_CallFunctionValue(
                raw,
                global.handle().into(),
                run_main.handle().into(),
                &(&args).into(),
                result.handle_mut().into(),
            ) {
                return Err(take_exception(cx));
            }
            match to_op_value(cx, result.handle().into()) {
                Ok(value) => Ok(value),
                Err(ConvertError::Pending) => Err(take_exception(cx)),
                Err(ConvertError::Unsupported(msg)) => {
                    Err(JsException(format!("bootstrap result: {msg}")))
                }
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            let raw = self.runtime.cx().raw_cx();
            JS_SetContextPrivate(raw, ptr::null_mut());
            JS_RemoveExtraGCRootsTracer(
                raw,
                Some(trace_global),
                &*self.global as *const _ as *mut c_void,
            );
        }
    }
}

/// `{ <op name>: function, ..., compileFunction }`. Null with an exception pending on failure.
unsafe fn make_ops_object(cx: &mut JSContext, registry: &OpRegistry) -> *mut JSObject {
    let raw = cx.raw_cx();
    rooted!(in(raw) let obj = JS_NewPlainObject(raw));
    if obj.get().is_null() {
        return ptr::null_mut();
    }
    let natives = registry
        .sync_ops()
        .iter()
        .enumerate()
        .map(|(i, (name, _))| (*name, op_native as NativeFn, Some(i as i32)))
        .chain(std::iter::once((
            "compileFunction",
            compile_function as NativeFn,
            None,
        )));
    rooted!(in(raw) let mut fun = UndefinedValue());
    for (name, native, slot) in natives {
        let cname = CString::new(name).expect("no NUL in op names");
        let f = NewFunctionWithReserved(raw, Some(native), 0, 0, cname.as_ptr());
        if f.is_null() {
            return ptr::null_mut();
        }
        let f = JS_GetFunctionObject(f);
        if let Some(index) = slot {
            SetFunctionNativeReserved(f, 0, &Int32Value(index));
        }
        fun.set(ObjectValue(f));
        if !JS_DefineProperty(
            raw,
            obj.handle().into(),
            cname.as_ptr(),
            fun.handle().into(),
            JSPROP_ENUMERATE as u32,
        ) {
            return ptr::null_mut();
        }
    }
    obj.get()
}

type NativeFn = unsafe extern "C" fn(*mut RawJSContext, u32, *mut Value) -> bool;

unsafe fn report(raw: *mut RawJSContext, message: &str) {
    let message = CString::new(message.replace('\0', "\\0")).unwrap();
    JS_ReportErrorUTF8(raw, c"%s".as_ptr(), message.as_ptr());
}

/// Runs a catch-unwind-wrapped native body; a panic becomes a JS error instead of an abort.
unsafe fn guarded(raw: *mut RawJSContext, name: &str, body: impl FnOnce() -> bool) -> bool {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(ok) => ok,
        Err(panic) => {
            let what = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            report(raw, &format!("internal error in {name}: {what}"));
            false
        }
    }
}

/// The native behind every sync op; reserved slot 0 holds the op's index in the registry.
unsafe extern "C" fn op_native(raw: *mut RawJSContext, argc: u32, vp: *mut Value) -> bool {
    let args = CallArgs::from_vp(vp, argc);
    let index = (*GetFunctionNativeReserved(args.callee(), 0)).to_int32() as usize;
    let ctx = &*(JS_GetContextPrivate(raw) as *const OpContext);
    let (name, op) = ctx.registry.sync_ops()[index];
    guarded(raw, name, || {
        let mut cx = JSContext::from_ptr(NonNull::new(raw).unwrap());
        let mut values = Vec::with_capacity(argc as usize);
        for i in 0..argc {
            match to_op_value(&mut cx, args.get(i)) {
                Ok(v) => values.push(v),
                Err(ConvertError::Pending) => return false,
                Err(ConvertError::Unsupported(msg)) => {
                    report(raw, &format!("ops.{name}: argument {i}: {msg}"));
                    return false;
                }
            }
        }
        let result = op(&mut ctx.state.borrow_mut(), values);
        match result {
            Ok(value) => from_op_value(&mut cx, &value, args.rval()),
            Err(err) => {
                rooted!(in(raw) let mut thrown = UndefinedValue());
                if from_op_value(&mut cx, &err.to_op_value(), thrown.handle_mut().into()) {
                    JS_SetPendingException(
                        raw,
                        thrown.handle().into(),
                        ExceptionStackBehavior::Capture,
                    );
                }
                false
            }
        }
    })
}

/// `compileFunction(source, filename, params)`: compiles `source` as the body of a function in
/// the global scope, with `filename` and line 1 in its stack frames.
unsafe extern "C" fn compile_function(raw: *mut RawJSContext, argc: u32, vp: *mut Value) -> bool {
    let args = CallArgs::from_vp(vp, argc);
    guarded(raw, "compileFunction", || {
        let mut cx = JSContext::from_ptr(NonNull::new(raw).unwrap());
        let mut values = Vec::with_capacity(3);
        for i in 0..3 {
            match to_op_value(&mut cx, args.get(i)) {
                // A getter threw: keep its exception.
                Err(ConvertError::Pending) => return false,
                other => values.push(other.ok()),
            }
        }
        let (
            Some(OpValue::String(source)),
            Some(OpValue::String(filename)),
            Some(OpValue::Array(params)),
        ) = (values[0].take(), values[1].take(), values[2].take())
        else {
            report(
                raw,
                "compileFunction(source: string, filename: string, params: string[])",
            );
            return false;
        };
        let mut names = Vec::with_capacity(params.len());
        for p in params {
            match p {
                OpValue::String(s) if !s.contains('\0') => names.push(CString::new(s).unwrap()),
                _ => {
                    report(raw, "compileFunction: params must be identifiers");
                    return false;
                }
            }
        }
        let name_ptrs: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
        let Ok(filename) = CString::new(filename) else {
            report(raw, "compileFunction: filename contains NUL");
            return false;
        };
        let chain = EnvironmentChain::new(&mut cx, SupportUnscopables::No);
        // SpiderMonkey puts the generated `function (params) {` header on the options' line and
        // the body on the next, so line 0 makes the body's first line 1.
        let options = CompileOptionsWrapper::new(&cx, filename, 0);
        let units: Vec<u16> = source.encode_utf16().collect();
        let mut text = transform_u16_to_source_text(&units);
        let fun = CompileFunction(
            raw,
            chain.get(),
            options.ptr,
            ptr::null(),
            name_ptrs.len() as u32,
            name_ptrs.as_ptr(),
            &mut text,
        );
        if fun.is_null() {
            return false;
        }
        args.rval().set(ObjectValue(JS_GetFunctionObject(fun)));
        true
    })
}

/// Takes the pending exception and formats it like Node: `String(error)`, then the frames of
/// `error.stack` as `    at fn (file:line:col)`. A syntax error starts with its `file:line`, as
/// its stack does not say where the bad code is.
unsafe fn take_exception(cx: &mut JSContext) -> JsException {
    let raw = cx.raw_cx();
    rooted!(in(raw) let mut exception = UndefinedValue());
    if !JS_GetPendingException(raw, exception.handle_mut().into()) {
        return JsException("uncaught exception (uncatchable, such as out of memory)".into());
    }
    JS_ClearPendingException(raw);

    let mut text = string_of(cx, exception.handle().into())
        .unwrap_or_else(|| "[exception could not be converted to a string]".to_owned());
    if exception.get().is_object() {
        rooted!(in(raw) let obj = exception.get().to_object());
        if text.starts_with("SyntaxError") {
            if let (Some(OpValue::String(file)), Some(OpValue::Number(line))) = (
                property(cx, obj.get(), c"fileName"),
                property(cx, obj.get(), c"lineNumber"),
            ) {
                text = format!("{file}:{line}\n{text}");
            }
        }
        if let Some(OpValue::String(stack)) = property(cx, obj.get(), c"stack") {
            for frame in stack.lines().filter(|l| !l.is_empty()) {
                text.push('\n');
                text.push_str(&node_frame(frame));
            }
        }
    }
    JsException(text)
}

/// `obj[name]` as an `OpValue`, or `None` if reading or converting it fails.
unsafe fn property(
    cx: &mut JSContext,
    obj: *mut JSObject,
    name: &std::ffi::CStr,
) -> Option<OpValue> {
    let raw = cx.raw_cx();
    rooted!(in(raw) let obj = obj);
    rooted!(in(raw) let mut value = UndefinedValue());
    let value = if JS_GetProperty(
        raw,
        obj.handle().into(),
        name.as_ptr(),
        value.handle_mut().into(),
    ) {
        to_op_value(cx, value.handle().into()).ok()
    } else {
        None
    };
    JS_ClearPendingException(raw);
    value
}

/// `String(value)`, or `None` if that throws.
unsafe fn string_of(cx: &mut JSContext, value: mozjs::jsapi::HandleValue) -> Option<String> {
    let raw = cx.raw_cx();
    let s = mozjs::rust::ToString(cx, mozjs::rust::Handle::from_raw(value));
    if s.is_null() {
        JS_ClearPendingException(raw);
        return None;
    }
    rooted!(in(raw) let s = s);
    Some(mozjs::conversions::jsstr_to_string(
        cx,
        NonNull::new(s.get()).unwrap(),
    ))
}

/// SpiderMonkey's `fn@file:line:col` as Node's `    at fn (file:line:col)`.
fn node_frame(frame: &str) -> String {
    match frame.split_once('@') {
        Some(("", location)) => format!("    at {location}"),
        Some((function, location)) => format!("    at {function} ({location})"),
        None => format!("    at {frame}"),
    }
}

#[cfg(test)]
mod tests;
