# Rustron M2: main-process JavaScript — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A `rustron-js` crate runs Node-style JavaScript on SpiderMonkey with a Tokio event loop, with enough of Node's built-ins and web globals that HML's main-process unit tests that don't use Electron pass on it.

**Architecture:**
- **Two layers.** A small unsafe engine layer wraps `mozjs` (runtime, realms, modules, job queue). A typed op boundary sits on top: Rust functions take and return `OpValue`. Everything else is JavaScript embedded in the binary: the module loader, the built-ins and the globals. That JS calls the ops.
- **Async ops** are Rust futures on a current-thread Tokio `LocalSet`. The event loop resolves their promises and runs timers and microtasks until nothing keeps the process alive.
- **Streams** (sockets, child pipes) are pulled from JS with read ops, never pushed.
- **The `rustron-node` binary** is a Node-like CLI over the same library. It is used for tests and conformance; M3 embeds the library in the host.

**Tech stack:**
- Rust 1.99.1 (`rust-toolchain.toml`).
- `mozjs` 0.26.14 / `mozjs_sys` 153.6.0-2, the versions Servo pins.
- `tokio` (rt, net, process, fs, time, io-util, macros).
- `sha1`, `sha2`, `md-5`, `getrandom`, `flate2`, `url`, `reqwest` (rustls), `hyper` 1.
- Vendored JS:
  - `buffer` 6, `readable-stream` 4, `string_decoder`, `web-streams-polyfill` 4.
  - Node's `lib/path.js` and `lib/events.js`, adapted, from Node v24.22.3 (MIT).
- Dev only: Node v24.22.3, `esbuild`, `vitest`'s `@vitest/expect`, `@vitest/spy` and `@sinonjs/fake-timers`.

**Spec:** `docs/superpowers/specs/2026-11-08-rustron-design.md` ("One JavaScript engine"), roadmap `docs/superpowers/plans/2026-11-08-rustron-stage1-roadmap.md` (M2).

**Where:**
- Work happens on branch `m2-main-js`, in the worktree `../rustron-m2`, created from `main` (3e3072c or later).
- Merge to `main` when Task 13 passes.

## Global Constraints

- **One JavaScript engine.** Rustron ships no V8, Node or Deno. Node is used only on dev machines and in CI for build tooling:
  - re-vendoring JS (`npm run vendor`);
  - bundling HML's tests;
  - checking each test's expected output against real Node.
- **Same mozjs as Servo.** `rustron-js` depends on `mozjs = "=0.26.14"`, exactly the version in `Cargo.lock` from Servo `75d20deef`, so the host links one SpiderMonkey.
  - `rustron-js` must not depend on `servo`. `cargo test -p rustron-js` must build without building Servo.
- **Node behaviour is the reference: Node v24.22.3.**
  - Every `tests/js/**/*.js` file must produce the same stdout and exit code under `node` as under `rustron-node`. Files marked `// rustron-only` (internals) are the only exception.
- **Platforms: Linux and Windows.**
  - Paths, `os`, `child_process` and `net` work on both. On Windows that means named pipes `\\.\pipe\…`, and a `shell` option for `.cmd` files.
  - macOS must not be designed out (no `cfg` that rules it out), but it is not tested.
- **Real name.** The maintainer's real name never appears in committed files, commit messages, logs or results. Use `darkharasho`. Grep before every commit.
- **HML stays out of the repo.** HML's sources and tests are never copied into this repo. The HML test runner reads them from a path given on the command line. The default is `~/Documents/GitHub/hml`, and it must be HML commit 634a969 (v1.12.3) or later.
- **Local builds.** Run heavy builds niced: `nice -n 19 cargo … -j 4`.
- **Vendored JS licences.** Vendored JS keeps its licence header. `crates/rustron-js/js/vendor/LICENSES.md` lists each package, its version and its licence.
- **CI.** CI triggers stay `push` only.
- **Commits.** Commits end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **Windows paths and non-ASCII names.** Backslashes, drive letters and `\\?\` long paths must work. User folders with accents or CJK characters must work through `fs`, `path`, `process.cwd()` and `child_process` cwd.
   - Test: `fs/unicode-paths.js` (Task 6).
2. **Errors that escape.** An uncaught exception or unhandled rejection raised inside a timer, an op callback or an ESM top-level `await` must:
   - print the stack to stderr;
   - exit with code 1, like Node;
   - never hang and never exit 0.

   Tests: `loop/uncaught-in-timer.js`, `loop/unhandled-rejection.js`, `modules/esm-tla-throw.mjs` (Tasks 2 and 3).
3. **Loop liveness.** The process stays alive while any of these is active: a listening server, a running child, a pending fetch or a ref'd interval. It exits as soon as none are left, and `unref()` releases it. HML's CLI server and OAuth callback depend on this.
   - Tests: `loop/unref.js` (Task 2), `net/server-keeps-alive.js` (Task 10).
4. **Bytes across the op boundary.** All of these must survive unchanged:
   - empty buffers;
   - a 64 MB `readFileSync`;
   - non-UTF-8 bytes in child stdout;
   - lone surrogates in strings passed to ops (they become U+FFFD, as in Node);
   - `TextDecoder` on invalid input.

   Tests: `fs/large-file.js` (Task 6), `child_process/binary-stdout.js` (Task 8), `globals/text-codec.js` (Task 4).
5. **Child process edge cases.**
   - Spawning a missing program emits `'error'` with `ENOENT` and does not throw.
   - A child killed by a signal reports `code === null` and `signal === 'SIGTERM'`.
   - `env` replaces the environment, it doesn't merge into it.
   - On Windows, `.cmd` files need `shell: true`.

   Test: `child_process/edge-cases.js` (Task 8).

---

## File structure

```
crates/rustron-js/
  Cargo.toml
  build.rs                 # embeds js/**/*.js as JS_SOURCES (path -> source)
  src/
    lib.rs                 # pub Runtime, RuntimeOptions
    engine/                # the only module with `unsafe` mozjs code
      mod.rs               # JS runtime + global, eval, job queue, exceptions
      modules.rs           # SpiderMonkey module hooks -> loader callbacks
      convert.rs           # JSVal <-> OpValue
    event_loop.rs          # Tokio LocalSet, timers, op completions, liveness
    ops/
      mod.rs               # OpValue, OpError, OpRegistry, OpState, ResourceTable
      fs.rs os.rs process.rs crypto.rs zlib.rs child.rs net.rs http.rs fetch.rs text.rs url.rs timers.rs
    bin/rustron-node.rs    # CLI
  js/
    internal/              # bootstrap.js, errors.js, loader.js, timers.js, process.js, console.js, web/*.js
    node/                  # one file per built-in: path.js, fs.js, fs_promises.js, events.js, ...
    vendor/                # generated by js-vendor, committed
  js-vendor/               # package.json (pinned) + vendor.mjs (esbuild), dev only
  tests/
    js_suite.rs            # runs tests/js/**: compares stdout with .out, checks exit code
    js/<area>/*.js(.mjs) + same-name .out files
tools/hml-tests/           # dev-only Node project: bundles HML tests, vitest shim
  package.json  bundle.mjs  run.mjs  shim/vitest.js
tests/node-parallel/       # Node's test/parallel subset + common/ shim + list.txt
docs/results/2026-12-m2-hml-tests.md, docs/results/2026-12-m2-conformance.md
```

**Test convention (all tasks):**
- `tests/js/<area>/<name>.js` (or `.mjs`) has a sibling `<name>.out` holding the exact expected stdout.
- A first-line comment `// exit: N` sets the expected exit code. The default is 0.
- `// stderr-contains: <text>` checks stderr.
- `js_suite.rs` has one `#[test]` per area, `fn fs()`, `fn loop_()` and so on, generated by a macro over the directory.
- It also runs `node` on the same file when `node` is on PATH and the file isn't `// rustron-only`. Both outputs must match the `.out` file.
- Run one area with `cargo test -p rustron-js --test js_suite <area>`.

---

### Task 1: Crate, engine and `rustron-node`

**Files:**
- Create:
  - `crates/rustron-js/{Cargo.toml,build.rs}`
  - `src/lib.rs`, `src/engine/{mod.rs,convert.rs}`, `src/ops/mod.rs`
  - `src/bin/rustron-node.rs`
  - `js/internal/{bootstrap.js,console.js,errors.js}`
  - `tests/js_suite.rs`, `tests/js/basic/*`
- Modify: `.github/workflows/ci.yml` (run `cargo test -p rustron-js` on both jobs before the host build)

**Interfaces:**
- Produces:
  - `pub struct RuntimeOptions { pub argv: Vec<String>, pub exec_path: PathBuf, pub cwd: PathBuf }`
  - `pub struct Runtime`, with:
    - `Runtime::new(RuntimeOptions) -> anyhow::Result<Runtime>`;
    - `Runtime::run_main(&mut self, entry: MainEntry) -> anyhow::Result<i32>`, which returns the exit code.
  - `pub enum MainEntry { File(PathBuf), Eval(String) }`.
  - `pub enum OpValue { Undefined, Null, Bool(bool), Number(f64), BigInt(i64), String(String), Bytes(Vec<u8>), Array(Vec<OpValue>), Object(Vec<(String, OpValue)>) }`
    - `Bytes` maps to `Uint8Array`. JS strings become Rust `String` with lone surrogates replaced by U+FFFD.
  - `pub struct OpError { pub code: Option<String>, pub errno: Option<i32>, pub syscall: Option<String>, pub path: Option<String>, pub dest: Option<String>, pub message: String }`, with `OpError::from_io(&std::io::Error, syscall: &str, path: Option<&Path>)`.
  - `pub struct OpState { pub resources: ResourceTable, pub options: RuntimeOptions }`.
  - `ResourceTable` has these methods:
    - `add<T: 'static>(T) -> u32`
    - `get<T: 'static>(u32) -> Option<&mut T>`
    - `take<T: 'static>(u32) -> Option<T>`
    - `close(u32) -> bool`
  - `pub type SyncOp = fn(&mut OpState, Vec<OpValue>) -> Result<OpValue, OpError>`
  - `OpRegistry::sync(&mut self, name: &'static str, f: SyncOp)`
  - In JS, the bootstrap function receives `(ops, sources)`:
    - `ops.<name>(...args)` is a sync op. It returns the converted value, or throws `{ code, errno, syscall, path, dest, message }`.
    - `internal/errors.js` exports `fromOpError(raw) -> Error`, which builds Node-style errors: message `ENOENT: no such file or directory, open '<path>'`, with `.code`, `.errno` (negative on POSIX, as in Node), `.syscall` and `.path`.
  - CLI: `rustron-node <file> [args…]`, `rustron-node -e <code>`, `rustron-node --version`. `--version` prints `v24.22.3-rustron.0`; `process.version` reports `v24.22.3` (Task 4).

- [ ] **Step 1: Write the failing tests.**
  - `tests/js/basic/hello.js` runs `console.log('hello', 1, true, null, undefined, [1,'a'], {a:1})`. Its `.out` is Node's output: `hello 1 true null undefined [ 1, 'a' ] { a: 1 }`.
  - `basic/throw.js` starts with `// exit: 1` and `// stderr-contains: Error: boom`, then throws `new Error('boom')`.
  - `basic/console-error.js` writes to stderr with `console.error` and has an empty `.out`.
- [ ] **Step 2: Run the tests and make sure they fail.** Run `cargo test -p rustron-js --test js_suite basic`. It should fail because the crate does not build yet.
- [ ] **Step 3: Build it.**
  - **Engine.** The engine follows `mozjs-0.26.14/examples/eval.rs`: `JSEngine::init()`, `Runtime::new`, a global object with standard classes, and one realm. Exceptions are taken with `JS_GetPendingException`, then the stack is formatted from `error.stack`.
  - **Sources.** `build.rs` walks `js/` and writes `OUT_DIR/js_sources.rs` with `pub static JS_SOURCES: &[(&str, &str)]`, using `include_str!` on absolute paths.
  - **Bootstrap.** `bootstrap.js` is evaluated as a function expression and called with the ops object.
  - **Console.** For now `console.js` formats with a minimal `inspect` (primitives, arrays, plain objects, errors), matching Node's spacing. Task 5 replaces it with `util.inspect`.
- [ ] **Step 4: Run the tests and make sure they pass.** Run `cargo test -p rustron-js --test js_suite basic`. Expected: PASS, and Node matches the `.out` files.
- [ ] **Step 5: Check the build stays Servo-free and uses one mozjs.**
  - Run `cargo tree -p rustron-js | grep -c servo`. Expected: `0`.
  - Run `cargo tree -i mozjs_sys --workspace`. It should show one version, `153.6.0-2`.
- [ ] **Step 6: Add the CI step and commit.**
  - In `ci.yml`, add a `cargo test -p rustron-js` step before the host build. On Linux, run it niced with `-j 4`.
  - Commit with the message `feat(js): rustron-js crate with a SpiderMonkey runtime and rustron-node`.

### Task 2: Event loop, async ops and timers

**Files:**
- Create: `src/event_loop.rs`, `src/ops/timers.rs`, `js/internal/timers.js`, `tests/js/loop/*`
- Modify: `src/engine/mod.rs` (job queue), `src/ops/mod.rs` (async ops)

**Interfaces:**
- Consumes: Task 1's `OpRegistry`, `OpState` and `OpValue`.
- Produces:
  - `pub type AsyncOp = fn(Rc<RefCell<OpState>>, Vec<OpValue>) -> LocalBoxFuture<'static, Result<OpValue, OpError>>`
  - `OpRegistry::async_op(&mut self, name: &'static str, f: AsyncOp)`. In JS, `ops.<name>(...)` returns a Promise.
  - Liveness. Each resource holds a ref until it is closed:
    - `OpState::ref_handle(&mut self) -> HandleId`
    - `unref_handle(HandleId)`
    - `release(HandleId)`

    A pending async op counts as alive. JS `timer.unref()` and `server.unref()` call `ops.handleUnref(id)`.
  - JS globals: `setTimeout`, `setInterval`, `setImmediate`, `clearTimeout`, `clearInterval`, `clearImmediate`, `queueMicrotask`.
    - They are writable and configurable, so `@sinonjs/fake-timers` can replace them.
    - Timeouts return `Timeout` objects with `ref`, `unref`, `hasRef`, `refresh` and `[Symbol.toPrimitive]` (the id).
  - Process-level hooks for Task 4: `internal/timers.js` exports `runNextTicks()`, called after each macrotask; the queue fills in Task 4.

- [ ] **Step 1: Write the failing tests.**
  - `loop/order.js` runs, inside a `setTimeout(…, 0)` callback, `setTimeout(t0, 0)`, `setImmediate(im)`, `Promise.resolve().then(mi)` and `console.log('sync')`. Expected output: `sync`, `micro`, `immediate`, `timeout0`. Node only guarantees immediate-before-timeout when both are scheduled from inside a callback, so the test doesn't check the top level.
  - `loop/interval.js` runs an interval three times, then clears it, and the process exits 0.
  - `loop/unref.js`: an unref'd 10 s interval plus a 10 ms timeout. Expected: the process exits about 10 ms later, with output `done`.
  - `loop/uncaught-in-timer.js` (exit 1): throws inside `setTimeout`. Expected: stderr contains `Error: late`.
  - `loop/unhandled-rejection.js` (exit 1): `Promise.reject(new Error('nope'))`. Expected: stderr contains `Error: nope`.
- [ ] **Step 2: Run `cargo test -p rustron-js --test js_suite loop`.** Expected: FAIL.
- [ ] **Step 3: Build the loop.**
  1. **Jobs.** Use a custom job queue: `JS::SetJobQueue` through the jsglue `CreateJobQueue` traps, or `js::UseInternalJobQueues` with `js::RunJobs`. Pick whichever 0.26.14 exposes. Microtasks drain after every macrotask.
  2. **Unhandled rejections.** Track them with `JS::SetPromiseRejectionTrackerCallback`. After each microtask drain, any rejection still unhandled is fatal: exit 1, as in Node's default mode.
  3. **Loop order** per turn: due timers, then completed async ops (resolve or reject), then immediates. Exit when there are no ref'd handles, no pending ops, no immediates and no ref'd timers.
- [ ] **Step 4: Run `cargo test -p rustron-js --test js_suite loop`.** Expected: PASS, and the outputs match Node.
- [ ] **Step 5: Commit.** Message: `feat(js): event loop, async ops and timers`.

### Task 3: Module loading (CommonJS and ESM)

**Files:**
- Create: `src/engine/modules.rs`, `js/internal/loader.js`, `tests/js/modules/**` (with fixture `node_modules` trees)

**Interfaces:**
- Consumes:
  - Task 1's ops.
  - Task 2's loop. A top-level `await` promise is driven by the loop.
- Produces:
  - `loader.js` exports:
    - `resolve(specifier: string, parentPath: string | null, mode: 'require' | 'import') -> { kind: 'builtin' | 'cjs' | 'esm' | 'json', path: string }`
    - `requireBuiltin(name: string)`, which returns the `exports` of `js/node/<name>.js`
    - `registerBuiltin(name: string, file: string)`
  - Every later task adds a built-in by putting `js/node/<name>.js` in the tree. Its form is CommonJS, `(exports, require, module, internal)`, where `internal` is `{ ops, errors, primordials }`. It is then listed in `loader.js`'s `BUILTINS` with any `node:` aliases, such as `fs/promises`.
  - Engine hooks in `modules.rs`:
    - Rust calls the JS `loader.resolve` from SpiderMonkey's module resolve hook and dynamic-import hook. Those are `JS::SetModuleResolveHook` and `JS::SetModuleDynamicImportHook`; use the names 0.26.14 exposes.
    - It compiles ESM with `CompileModule`, and links and evaluates with `ModuleLink` and `ModuleEvaluate`.
    - `import.meta.url` is set through `SetModuleMetadataHook`.
- Rules (Node 24):
  - **Order.** Relative and absolute paths come first, then `node_modules` from the parent directory upwards, then built-ins. Built-ins are found with or without `node:`; `node:` is required for `node:test` and other prefix-only names.
  - **Extensions.** Try `.js`, `.json`, `.node`, then `index.*`. A `.node` file is rejected with the error `ERR_DLOPEN_FAILED: Node-API addons arrive in stage 2`.
  - **package.json `exports`.** Support subpath patterns and conditions `node`, `require`/`import` and `default`. Otherwise `main`, then `index.js`.
  - **`"type": "module"`** makes `.js` files ESM. `.mjs` and `.cjs` always win.
  - **ESM importing CJS.** The CJS module is evaluated during resolution. The ESM side sees a synthetic source module, `export default <exports>` plus a named export for each own enumerable key that is a valid identifier, read when the CJS module is evaluated.
  - **`require()` of ESM.** Supported when the graph has no top-level `await`, as in Node 24. Otherwise it throws `ERR_REQUIRE_ASYNC_MODULE`.
  - **`require` extras.** `require.resolve`, `require.cache` and `module.exports` cycles work as in Node.

- [ ] **Step 1: Write the failing tests.**
  - `modules/cjs-basic.js`: relative `require`, `require` of JSON, `index.js`, `__dirname` and `__filename`, and a two-module cycle that prints the partial exports.
  - `modules/pkg-exports.js`: uses the fixture `node_modules/dual` with conditional `exports`.
    - `require('dual')` gets the `require` branch.
    - `import('dual')` gets the `import` branch.
    - `require('dual/feature')` resolves the subpath pattern.
  - `modules/esm-basic.mjs`: static imports, `import.meta.url` ends with `/esm-basic.mjs`, a dynamic `import()`, a top-level `await`, and `import fs, { readFileSync } from 'node:fs'`. The last one needs Task 6, so until then use `node:path` from Task 5, or a fixture built-in.
  - `modules/esm-imports-cjs.mjs`: default and named imports from a CJS fixture.
  - `modules/require-esm.js`: `require` of a sync ESM fixture works. `require` of a top-level-`await` fixture throws `ERR_REQUIRE_ASYNC_MODULE`.
  - `modules/esm-tla-throw.mjs` (exit 1): stderr contains the thrown message.
  - `modules/not-found.js`: prints `err.code`, which is `MODULE_NOT_FOUND`.
- [ ] **Step 2: Run `cargo test -p rustron-js --test js_suite modules`.** Expected: FAIL.
- [ ] **Step 3: Build the loader and module hooks** to the rules above. `rustron-node file.mjs` and `.js` files under `"type": "module"` start as ESM; everything else starts as CJS.
- [ ] **Step 4: Run `cargo test -p rustron-js --test js_suite modules`.** Expected: PASS, and the outputs match Node.
- [ ] **Step 5: Commit.** Message: `feat(js): CommonJS and ESM loading with Node resolution`.

### Task 4: `process`, `Buffer` and web globals

**Files:**
- Create:
  - `js/internal/process.js`
  - `js/node/{buffer.js,string_decoder.js}`
  - `js/internal/web/{text.js,url.js,abort.js,event_target.js,structured_clone.js,performance.js,base64.js}`
  - `src/ops/{process.rs,text.rs,url.rs}`
  - `crates/rustron-js/js-vendor/{package.json,vendor.mjs}`
  - `js/vendor/{buffer.js,string_decoder.js,LICENSES.md}`
  - `tests/js/globals/*`
- Modify: `src/engine/mod.rs` (structured clone)

**Interfaces:**
- Consumes: Task 3's built-in registration. `buffer` is both a built-in and the global `Buffer`.
- Produces:
  - `process` with:
    - identity: `argv`, `argv0`, `execPath`, `env` (live, case-insensitive keys on Windows), `platform`, `arch`, `pid`, `ppid`, `version` (`v24.22.3`), `versions` (`node: '24.22.3'`, `rustron: '0.2.0'`);
    - working directory and exit: `cwd()`, `chdir()`, `exit(code?)`, `exitCode`;
    - timing and memory: `hrtime()`, `hrtime.bigint()`, `uptime()`, `memoryUsage()`;
    - tasks and events: `nextTick(fn, ...args)` (which runs before promise jobs, as in Node), `on`/`once`/`emit` for `exit`, `beforeExit`, `uncaughtException` and `unhandledRejection`;
    - output: `stdout.write` and `stderr.write` (sync writes; `isTTY`; `columns` when on a TTY), and `emitWarning`.
  - `Buffer` from vendored `buffer@6`. In Node, `Buffer.prototype` inherits from `Uint8Array`'s, so `Buffer.from(x) instanceof Uint8Array` is true. Utf8, hex and base64 encode/decode go through ops for speed.
  - Globals:
    - text and encoding: `TextEncoder`, `TextDecoder` (utf-8 and utf-16le, with `fatal` and `ignoreBOM`), `atob`, `btoa`;
    - URLs: `URL` and `URLSearchParams` (WHATWG, backed by the Rust `url` crate through ops);
    - events and cancelling: `AbortController`, `AbortSignal` (with `timeout`, `any` and `abort`), `EventTarget`, `Event`;
    - other: `structuredClone` (SpiderMonkey's `JS_WriteStructuredClone`/`JS_ReadStructuredClone`), `performance.now()`, `performance.timeOrigin`, `globalThis.crypto.getRandomValues` and `randomUUID`.
  - `js-vendor`:
    - `npm run vendor` uses esbuild to bundle each pinned package into `js/vendor/<name>.js` as CommonJS.
    - The packages' own `require('buffer')` and `require('events')` calls stay external, so they reach Rustron's built-ins.

- [ ] **Step 1: Write the failing tests.**
  - `globals/process.js` prints:
    - `typeof process.hrtime.bigint()`;
    - `process.argv.length >= 2`;
    - `process.version`;
    - the result of setting `process.exitCode = 3`, with `// exit: 3`;
    - the order of `nextTick` against `Promise.then`: `tick, promise`.
  - `globals/buffer.js` covers:
    - a round trip of `Buffer.from('héllo')` through `toString('hex')` and `'base64'`;
    - `Buffer.concat`, `Buffer.alloc(0).length`;
    - `readUInt32LE`/`writeUInt32BE`, `Buffer.compare`, `subarray` sharing memory, `instanceof Uint8Array`.
  - `globals/text-codec.js` checks four things:
    - `new TextDecoder().decode(new Uint8Array([0xff,0x61]))` gives `'\ufffda'`;
    - a `fatal` decoder throws `TypeError`;
    - `TextEncoder` turns a lone surrogate `'\ud800'` into `[239,191,189]`;
    - `Buffer.from('\ud800')` gives the same bytes.
  - `globals/url.js` covers:
    - `new URL('../a?b=1#c', 'file:///x/y/z')` fields;
    - `URLSearchParams` sorting and iteration;
    - `URL.canParse`.
  - `globals/abort.js` covers `AbortSignal.timeout(10)`, which aborts with a `TimeoutError` DOMException name, and `AbortSignal.any`.
  - `globals/structured-clone.js` covers:
    - Map, Set, Date and typed arrays round-trip;
    - a function throws `DataCloneError`.
- [ ] **Step 2: Run `cargo test -p rustron-js --test js_suite globals`.** Expected: FAIL.
- [ ] **Step 3: Build the above.** Hook `nextTick` processing into `runNextTicks()` from Task 2.
- [ ] **Step 4: Run `cargo test -p rustron-js --test js_suite globals`.** Expected: PASS, and Node matches.
- [ ] **Step 5: Commit.** Commit `js-vendor/package-lock.json` too. Message: `feat(js): process, Buffer and web globals`.

### Task 5: `path`, `url`, `events`, `util`, `assert`

**Files:**
- Create: `js/node/{path.js,url.js,events.js,util.js,util_types.js,assert.js,assert_strict.js}`, `tests/js/std/*`
- Modify: `js/internal/console.js` (use `util.inspect` and `util.format`)

**Interfaces:**
- Consumes: Tasks 3 and 4.
- Produces:
  - **`path`.** Adapted from Node v24.22.3 `lib/path.js`. `path` is `path.win32` on Windows and `path.posix` elsewhere, and both are always available.
  - **`url`.** `URL`, `URLSearchParams`, `fileURLToPath`, `pathToFileURL`, `format`, and legacy `parse`.
  - **`events`.** `EventEmitter` (adapted from Node `lib/events.js`), `once` (promise form, with `AbortSignal`), `on`, `errorMonitor` and `captureRejections`. The default export is `EventEmitter`.
  - **`util`.**
    - `format`, `inspect` (depth, colors off, `util.inspect.custom`, Maps/Sets/errors/class names/circular refs as `<ref *1>`/`[Circular *1]`);
    - `promisify` (with `util.promisify.custom`), `callbackify`, `deprecate`, `inherits`, `isDeepStrictEqual`;
    - `types` (`isPromise`, `isDate`, `isRegExp`, `isUint8Array`, `isAnyArrayBuffer`, `isNativeError`), `TextEncoder`/`TextDecoder`, `stripVTControlCharacters`.
  - **`assert`.** `ok`, `equal`, `strictEqual`, `deepEqual`, `deepStrictEqual`, `notStrictEqual`, `notDeepStrictEqual`, `throws`, `rejects`, `doesNotThrow`, `match`, `fail`, and `AssertionError`. `assert/strict` is also provided. Error messages may differ from Node's; `.code === 'ERR_ASSERTION'` must match.

- [ ] **Step 1: Write the failing tests.** `tests/js/std/`:
  - `path-posix.js` and `path-win32.js` cover `join`, `resolve` (with `process.cwd()` replaced by a fixed absolute path), `relative`, `parse`, `format`, `normalize`, `isAbsolute` and `toNamespacedPath`. Include `C:\\a\\..\\b`, UNC `\\\\server\\share\\x` and trailing separators.
  - `url-file.js` round-trips `pathToFileURL`/`fileURLToPath` with spaces, `%` and `#`, plus a Windows drive path. That part is guarded by `process.platform`, and both branches print the same lines.
  - `events.js` covers listener order, `once`, `prependListener`, `removeListener` during emit, the `'error'` throw when there is no listener, `events.once` with `AbortSignal`, and `listenerCount`.
  - `util-inspect.js` covers nested objects at depth 2 (Node prints `[Object]` past it), a circular reference, `Map(2) { 'a' => 1, 'b' => 2 }`, a class instance `Foo { x: 1 }`, and `util.format('%s %d %j %o', …)`.
  - `util-promisify.js` covers a custom symbol and an error-first callback.
  - `assert.js` covers `deepStrictEqual` on Maps and Buffers, `throws` with a regex and with a validation object, and `rejects`.
- [ ] **Step 2: Run `cargo test -p rustron-js --test js_suite std`.** Expected: FAIL.
- [ ] **Step 3: Build the modules.** Point `console.log` at `util.formatWithOptions`. Re-run `basic` too.
- [ ] **Step 4: Run `cargo test -p rustron-js --test js_suite std basic`.** Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(js): path, url, events, util and assert`.

### Task 6: `fs` and `fs/promises`

**Files:**
- Create: `src/ops/fs.rs`, `js/node/{fs.js,fs_promises.js}`, `tests/js/fs/*`

**Interfaces:**
- Consumes: Task 1's `OpError::from_io`, Task 2's async ops, Task 4's `Buffer`, and Task 5's `events`.
- Produces:
  - Every call below exists in three forms: sync, callback, and `fs.promises` (also `require('fs/promises')`):
    - read, write and append: `readFile`, `writeFile` (string, Buffer or Uint8Array; `encoding`, `flag`, `mode`), `appendFile`;
    - directories: `mkdir` (with `recursive`, which returns the first dir created), `mkdtemp`, `readdir` (with `withFileTypes` returning `Dirent`, and `recursive`), `rmdir`;
    - file info and metadata: `stat`, `lstat` (`Stats` with `isFile`/`isDirectory`/`isSymbolicLink`, `size`, `mtimeMs`, `mtime`, `mode`), `access` (with `fs.constants.F_OK`/`R_OK`/`W_OK`/`X_OK`), `chmod`, `utimes`;
    - moving and copying: `rename`, `copyFile`, `cp` (with `recursive`), `rm` (with `recursive` and `force`), `realpath`;
    - links and open files: `symlink` (on Windows, the `type` argument is `'file'`, `'dir'` or `'junction'`), `open` and `close` (`FileHandle` in promises with `read`, `write`, `close` and `stat`).
  - Also `existsSync` and `fs.constants`.
  - Errors carry Node's `code`, `syscall` and `path` (and `dest` for `rename`/`copyFile`/`symlink`). Message format: `ENOENT: no such file or directory, open '/x'`.
  - Sync ops use `std::fs`. Async ops use `tokio::fs`, or `spawn_blocking` for `cp` and recursive `rm`.

- [ ] **Step 1: Write the failing tests.** Each file makes its own `mkdtemp` under `os.tmpdir()`. `os` arrives in Task 7, so until then use the `process.env.TMPDIR`/`TEMP` fallback in `fs/_tmp.js`, and switch to `os.tmpdir()` in Task 7.
  - `fs/read-write.js` covers write, read and append in all three forms, and checks encodings `utf8`, `base64` and `null` (a Buffer).
  - `fs/dirs.js` covers recursive `mkdir`'s return value, `readdir` `withFileTypes` (sorted names and `isDirectory()`), recursive `readdir`, `rm` with recursive and force on a missing path (no error), and `cp` recursive.
  - `fs/errors.js` prints `code`, `syscall` and the message's `ENOENT` prefix for: `readFileSync` of a missing file, `rename` of a missing source, and `mkdir` of an existing dir (`EEXIST`).
  - `fs/stat.js` covers `stat` vs `lstat` on a symlink, `mtimeMs` after `utimesSync`, and `access` with `X_OK` on a non-exec file (POSIX branch only; the Windows branch prints the same lines).
  - `fs/unicode-paths.js` uses directory `é/日本 dir` with file `naïve.txt`. It round-trips through `writeFile`, `readdir`, `realpath` and `rename`.
  - `fs/large-file.js` writes 64 MiB of a repeating byte pattern, reads it back, compares, and prints `true`.
  - `fs/filehandle.js` uses `fs.promises.open` with `read` into a buffer at a position, `write`, and `close`.
- [ ] **Step 2: Run `cargo test -p rustron-js --test js_suite fs`.** Expected: FAIL.
- [ ] **Step 3: Build `fs`.** On Windows, map `ERROR_*` codes to Node's `code` strings the way libuv does (`uv_translate_sys_error`), for example `ERROR_FILE_NOT_FOUND` and `ERROR_PATH_NOT_FOUND` to `ENOENT`. Put the table in `ops/fs.rs` as a `match`.
- [ ] **Step 4: Run `cargo test -p rustron-js --test js_suite fs`.** Expected: PASS on Linux. Windows is checked in CI.
- [ ] **Step 5: Commit.** Message: `feat(js): fs and fs/promises`.

### Task 7: `os`, `crypto`, `zlib`

**Files:**
- Create: `src/ops/{os.rs,crypto.rs,zlib.rs}`, `js/node/{os.js,crypto.js,zlib.js}`, `tests/js/sys/*`

**Interfaces:**
- Produces:
  - **`os`**:
    - `homedir`, `tmpdir`, `hostname`, `platform`, `type`, `release`, `arch`, `EOL`, `cpus`, `totalmem`, `freemem`, `userInfo` (`username` and `homedir`);
    - the default export is the same object.
  - **`crypto`**:
    - `createHash` for `md5`, `sha1`, `sha256` and `sha512`, with chained `update(data, enc?)` and `digest(enc?)` (`hex`, `base64`, `base64url` or a Buffer); `hash.copy()`;
    - `createHmac` with the same algorithms;
    - `randomBytes` (sync and callback), `randomUUID`, `randomInt`, `timingSafeEqual` (throws `ERR_CRYPTO_TIMING_SAFE_EQUAL_LENGTH` when lengths differ), and `webcrypto.getRandomValues`;
    - any other algorithm throws `Error` with code `ERR_OSSL_EVP_UNSUPPORTED`.
  - **`zlib`**: `gzipSync`, `gunzipSync`, `deflateSync`, `inflateSync`, `deflateRawSync`, `inflateRawSync`, their callback forms, and `constants`. Options: `level`. Errors carry `code: 'Z_DATA_ERROR'`.

- [ ] **Step 1: Write the failing tests.**
  - `sys/os.js` prints:
    - `typeof os.homedir() === 'string'`;
    - `os.EOL === (process.platform === 'win32' ? '\r\n' : '\n')`;
    - `os.platform() === process.platform`;
    - `os.cpus().length > 0`.
  - `sys/hash.js` prints these digests:
    - `md5('')` → `d41d8cd98f00b204e9800998ecf8427e`;
    - `sha256('abc')` → `ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad`;
    - `sha1` of a Buffer, split across two `update` calls;
    - an HMAC-SHA256 RFC 4231 test case 2 vector, as base64url.
  - `sys/random.js` checks `randomBytes(16).length`, the `randomUUID` regex, the `timingSafeEqual` length error code, and `randomInt(5)` in range.
  - `sys/zlib.js` covers:
    - a gzip round trip of 1 MB;
    - `gunzipSync` of a gzip fixture made by real Node (`fixtures/hello.gz`, committed), which gives `hello\n`;
    - `inflateSync` of junk throwing `Z_DATA_ERROR`.
- [ ] **Step 2: Run `cargo test -p rustron-js --test js_suite sys`.** Expected: FAIL.
- [ ] **Step 3: Build the three modules** on `sha1`, `sha2`, `md-5`, `hmac`, `getrandom` and `flate2`, plus `sysinfo` or plain libc/Win32 calls for `os`. Pick the smaller dependency.
- [ ] **Step 4: Run `cargo test -p rustron-js --test js_suite sys`.** Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(js): os, crypto and zlib`.

### Task 8: `stream` and `child_process`

**Files:**
- Create:
  - `src/ops/child.rs`
  - `js/node/{stream.js,stream_promises.js,child_process.js}`
  - `js/vendor/readable-stream.js` (via `js-vendor`)
  - `tests/js/child_process/*`, `tests/js/stream/*`

**Interfaces:**
- Consumes: Task 2's liveness handles and Task 5's `events`.
- Produces:
  - **`stream`.** Vendored `readable-stream@4` (`Readable`, `Writable`, `Duplex`, `Transform`, `PassThrough`, `pipeline` and `finished`); `stream/promises` too.
  - **Pipe and socket adapters.** `internal/stream_rid.js` exports `readableFromRid(rid)` and `writableFromRid(rid)`:
    - reading loops `ops.ioRead(rid, 65536) -> Uint8Array | null` (null means EOF);
    - writing calls `ops.ioWrite(rid, bytes)`;
    - `ops.ioClose(rid)` closes the resource.

    Task 10 reuses this for sockets.
  - **`child_process` ops.**
    - `ops.childSpawn({ file, args, cwd, env, stdio: ['pipe'|'inherit'|'ignore' x3], detached, windowsHide, shell })` returns `{ pid, rid, stdin?, stdout?, stderr? }`, where the last three are rids.
    - `ops.childWait(rid)` resolves to `{ code: number|null, signal: string|null }`.
    - `ops.childKill(rid, signal)`.
    - `ops.childSpawnSync(...)` returns `{ status, signal, stdout: Uint8Array, stderr: Uint8Array, error? }`.
  - **`child_process` JS API.**
    - `spawn`. Returns a `ChildProcess` with `stdin`/`stdout`/`stderr` streams, `pid`, `kill()`, `exitCode`, `signalCode`, and the events `spawn`, `exit`, `close` and `error`.
    - `execFile`. Callback `(err, stdout, stderr)`. `util.promisify.custom` resolves to `{ stdout, stderr }`.
    - `execFileSync` and `spawnSync`. On failure `execFileSync` throws an error with `status`, `stdout` and `stderr`.
    - `exec`, through the shell.
    - Options: `encoding`, `maxBuffer`, `timeout` and `killSignal`.
  - **Windows.**
    - `shell: true` runs `cmd.exe /d /s /c` with Node's quoting.
    - `windowsHide` sets `CREATE_NO_WINDOW`.
    - `detached` sets `DETACHED_PROCESS`.
    - Signals map to `TerminateProcess`, and `signal` is reported as Node does.

- [ ] **Step 1: Write the failing tests.**
  - `child_process/spawn.js` spawns `process.execPath` with `-e` printing argv and env. The tests stay portable because they spawn `process.execPath`, which is `rustron-node` or `node`.
    - It checks the order of `stdout` data and then the `exit` and `close` events.
    - `env: { ONLY: '1' }` makes `process.env.PATH` undefined in the child.
  - `child_process/exec-file.js`: `promisify(execFile)` gives `{ stdout, stderr }`. `execFileSync` with exit code 2 throws, with `err.status === 2`.
  - `child_process/binary-stdout.js`: the child writes bytes `0..255` and the parent gets a 256-byte Buffer with the same bytes.
  - `child_process/edge-cases.js` covers four cases:
    1. `spawn('definitely-not-a-program-xyz')` emits `error` with `code === 'ENOENT'` and does not throw.
    2. A child that sleeps, then `kill('SIGTERM')`. On POSIX the `exit` arguments are `null 'SIGTERM'`. On Windows Node also reports `null 'SIGTERM'`, so the test prints the same.
    3. `stdin` piped through `cat`-like code: the child echoes stdin back.
    4. A `.cmd` on win32 with `shell: true`. This case is guarded, and prints `skip` on POSIX in both runtimes.
  - `stream/pipeline.js`: `pipeline(Readable.from(['a','b']), new Transform(upper), collect)` gives `AB`.
- [ ] **Step 2: Run `cargo test -p rustron-js --test js_suite child_process stream`.** Expected: FAIL.
- [ ] **Step 3: Build** on `tokio::process`.
- [ ] **Step 4: Run `cargo test -p rustron-js --test js_suite child_process stream`.** Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(js): stream and child_process`.

### Task 9: `fetch` and the web stream globals

**Files:**
- Create:
  - `src/ops/fetch.rs`
  - `js/internal/web/{fetch.js,headers.js,body.js,blob.js,form_data.js}`
  - `js/vendor/web-streams.js` (via `js-vendor`)
  - `tests/js/fetch/*`
  - `tests/support/http_fixture.rs` (a local hyper server the test harness starts; its URL goes in env `RUSTRON_TEST_HTTP`)

**Interfaces:**
- Produces:
  - **Globals:**
    - `fetch`;
    - `Headers` (case-insensitive, ordered, `getSetCookie`);
    - `Request`;
    - `Response` (`ok`, `status`, `statusText`, `headers`, `url`, `redirected`, `body` as a `ReadableStream`, `text`, `json`, `arrayBuffer`, `bytes`, `blob`, `clone`, and the static `Response.json`, `Response.error`, `Response.redirect`);
    - `Blob`, `File`, `FormData`;
    - `ReadableStream`, `WritableStream`, `TransformStream`, `TextEncoderStream`, `TextDecoderStream`.
  - **Ops:**
    - `ops.fetchStart({ method, url, headers: [[k,v]], body?: Uint8Array, redirect })` resolves to `{ status, statusText, headers, url, redirected, rid }`;
    - `ops.ioRead(rid, n)` streams the body;
    - abort calls `ops.fetchAbort(rid)` and rejects with the signal's reason. With a default reason that is an `AbortError` `DOMException`.
  - **Rules:**
    - `reqwest` uses rustls with webpki roots plus the OS store via `rustls-native-certs`, gzip/brotli decoding on, and a redirect limit of 20.
    - HTTP errors resolve normally with `ok === false`. Network failures reject with `TypeError('fetch failed')`, with `.cause` set.
  - **Note:** `new Response(body)` built in JS for test mocks must work with no network.

- [ ] **Step 1: Write the failing tests.**
  - `fetch/response-local.js` needs no network:
    - `new Response('{"a":1}', {status:201, headers:{'X-A':'1'}})`: `json()`, `status`, `headers.get('x-a')`, and `bodyUsed` after reading;
    - `Response.json({b:2})`, `clone()`, and a body built from a `ReadableStream`.
  - `fetch/fixture.js` is `// rustron-only`, because the server is in the Rust harness:
    - a GET returns text;
    - a POST echoes JSON;
    - a 404 gives `ok === false`;
    - a redirect gives `redirected === true`;
    - a gzip body is decoded;
    - streaming 3 chunks through `response.body.getReader()`;
    - aborting a slow request gives `err.name === 'AbortError'`;
    - a closed port rejects with `TypeError` and a `cause`.
- [ ] **Step 2: Run `cargo test -p rustron-js --test js_suite fetch`.** Expected: FAIL.
- [ ] **Step 3: Build** the globals, ops and fixture server.
- [ ] **Step 4: Run `cargo test -p rustron-js --test js_suite fetch`.** Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(js): fetch, Response and web streams`.

### Task 10: `net` and `http`

**Files:**
- Create: `src/ops/{net.rs,http.rs}`, `js/node/{net.js,http.js}`, `tests/js/net/*`

**Interfaces:**
- Consumes: Task 8's `readableFromRid`/`writableFromRid` and Task 2's handles.
- Produces:
  - **`net`.**
    - `createServer(connListener)` returns a `Server` with `listen(port|{port,host}|path, cb)`, `address()` (`AddressInfo`, or the path string), `close(cb)`, `unref`/`ref`, and the events `connection`, `listening`, `close` and `error` (`EADDRINUSE`).
    - `createConnection`/`connect(port, host | path)` returns a `Socket` (Duplex), with `setEncoding`, `end`, `destroy`, `remoteAddress` and the events `connect`, `data`, `end`, `close` and `error`.
    - `path` is a Unix socket on POSIX and a named pipe `\\.\pipe\name` on Windows.
    - **Ops:**
      - `netListen({ kind: 'tcp'|'ipc', host, port, path })` returns `{ rid, address }`;
      - `netAccept(rid)` resolves to `{ rid, remoteAddress, remotePort }`, or `null` when the server is closed;
      - `netConnect(...)`, plus `ioRead`, `ioWrite`, `ioShutdown` and `ioClose`.
  - **`http`.**
    - `createServer((req, res) => …)` returns a `Server` with `listen`, `address()` and `close()`.
    - `req` is an `IncomingMessage`: a Readable with `method`, `url` and `headers` (lower-cased).
    - `res` is a `ServerResponse` with `statusCode`, `setHeader`, `writeHead`, `write`, `end`, and `headersSent`.
    - It is backed by hyper 1 on the server side: `ops.httpListen`, `ops.httpNextRequest(rid)` resolving to `{ rid, method, url, headers, bodyRid }`, and `ops.httpRespond(rid, status, headers, bodyChunks…)`.
    - The client side (`http.request`/`get`) is not in M2. HML uses `fetch`; this is checked in Task 12.

- [ ] **Step 1: Write the failing tests.**
  - `net/echo-tcp.js`: a server on port 0, a client writes `ping`, the server echoes `pong:ping`, both close, and the process exits.
  - `net/ipc.js` uses `path.join(os.tmpdir(), 'rustron-test-<pid>.sock')` on POSIX and `\\.\pipe\rustron-test-<pid>` on Windows. It runs the same exchange, the same way HML's `cli/transport.ts` does.
  - `net/server-keeps-alive.js`: a listening server keeps the process alive. A 50 ms timer then connects, gets a reply and calls `server.close()`. Output: `reply`, then `closed`, then exit 0.
  - `net/addr-in-use.js` listens twice on the same port. The second listen emits `error` with `EADDRINUSE`.
  - `net/http-server.js` covers:
    - an `http.createServer` on port 0;
    - a `fetch` to `http://127.0.0.1:<port>/cb?code=x`, where the server reads `req.url` and answers HTML 200;
    - the client prints the status and body;
    - then `server.close()`.

    This is the same flow as HML's Nexus OAuth callback.
- [ ] **Step 2: Run `cargo test -p rustron-js --test js_suite net`.** Expected: FAIL.
- [ ] **Step 3: Build.** Named pipes use `tokio::net::windows::named_pipe`. The server creates the next pipe instance before handing off the accepted one.
- [ ] **Step 4: Run `cargo test -p rustron-js --test js_suite net`.** Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(js): net and http server`.

### Task 11: The vitest shim and HML test bundler

**Files:**
- Create: `tools/hml-tests/{package.json,package-lock.json,bundle.mjs,run.mjs,shim/vitest.js,README.md}`

**Interfaces:**
- Consumes: `rustron-node` from Tasks 1–10.
- Produces:
  - **`node tools/hml-tests/bundle.mjs --hml <dir> --out <dir>`.** For each `tests/{main,shared,share}/**/*.test.ts` in HML, it bundles one ESM file with esbuild:
    - `platform: 'node'`, `format: 'esm'`;
    - `node:*` and built-ins external;
    - `vitest` aliased to `shim/vitest.js`;
    - HML's `node_modules` packages bundled in.

    It writes `<out>/manifest.json`, `[{ test, bundle, status: 'ok'|'electron'|'vi.mock', reason }]`, with these statuses:
    - `electron`: the esbuild metafile shows an import of `electron`, `electron-updater` or `@electron-toolkit/*`. Mark those packages external and inspect the metafile.
    - `vi.mock`: the source calls `vi.mock` or `vi.hoisted`.
  - **`node tools/hml-tests/run.mjs --out <dir> --runtime <rustron-node path> [--compare-node]`.**
    - Runs every `ok` bundle with cwd set to the HML dir and prints a table: test file, passed, failed, ms.
    - Exits 1 if any test fails.
    - `--compare-node` also runs each bundle on `node` and flags any test that passes on one runtime only.
  - **`shim/vitest.js`:**
    - suites and hooks: `describe` (+ `.skip`, `.only`, `.each`), `it`/`test` (+ `.skip`, `.only`, `.each`, `.todo`), `beforeAll`, `afterAll`, `beforeEach`, `afterEach`;
    - `expect` from `@vitest/expect` (`JestChaiExpect`, `JestAsymmetricMatchers`, `expect.extend`, `.resolves`/`.rejects`, `expect.assertions`);
    - `vi.fn`, `spyOn`, `mocked` and `restoreAllMocks` from `@vitest/spy`;
    - `vi.useFakeTimers`/`useRealTimers`, `advanceTimersByTime`, `advanceTimersByTimeAsync`, `setSystemTime` and `getTimerCount` on `@sinonjs/fake-timers`, with vitest's default `toFake` list;
    - `vi.waitFor` (interval 50 ms, timeout 1000 ms, like vitest), `vi.stubGlobal`/`unstubAllGlobals`;
    - `vi.importActual`, which throws "unsupported" (it is only used with `vi.mock`).
  - The shim runs the collected tests when the bundle's top level finishes. Each test has a 5000 ms timeout, as in vitest. Output: `✓`/`✗` per test, then a `RESULT <passed> <failed>` line that `run.mjs` parses.

- [ ] **Step 1: Write the failing check.** Run `node tools/hml-tests/bundle.mjs --hml ~/Documents/GitHub/hml --out /tmp/hml-bundles`, then `node tools/hml-tests/run.mjs --out /tmp/hml-bundles --runtime node`. This should fail, because the scripts don't exist yet.
- [ ] **Step 2: Write the scripts and shim.**
- [ ] **Step 3: Check the shim against real Node.** Run `run.mjs --runtime node`. Expected: every `ok` bundle passes on Node. This proves the shim matches vitest, separately from Rustron. Any test that fails on Node is a shim bug to fix here.
- [ ] **Step 4: Check the classification.** Print the `electron` and `vi.mock` rows of `manifest.json` and compare them with HML's test imports by hand. `tests/main/services.test.ts` and `tests/main/sync/{owner,follower}.test.ts` should be `vi.mock`. `windowFrame.test.ts` and `updater.test.ts` should be `electron` if they import it, directly or through other files.
- [ ] **Step 5: Commit.** Message: `test(hml): vitest shim and bundler for running HML's tests on rustron-node`. Grep `tools/` for the real name first.

### Task 12: HML's tests pass on Rustron (the exit test)

**Files:**
- Modify: whatever `crates/rustron-js` files the failures point to (each fix gets a `tests/js` case first)
- Create: `docs/results/2026-12-m2-hml-tests.md`

- [ ] **Step 1: Run the bundles on Rustron.** Build `rustron-node` (`nice -n 19 cargo build -p rustron-js --release -j 4`), then run `node tools/hml-tests/run.mjs --out /tmp/hml-bundles --runtime target/release/rustron-node --compare-node`. Record the failing tests.
- [ ] **Step 2: Fix each failure test-first.** For each failure:
  1. Reduce it to a `tests/js/<area>/<case>.js` that fails on Rustron and matches Node.
  2. Fix it.
  3. Run `cargo test -p rustron-js --test js_suite <area>`.
  4. Commit with message `fix(js): <what>`.

  Use `superpowers:systematic-debugging` for any failure that isn't obvious.
- [ ] **Step 3: Repeat** until `run.mjs` exits 0 on Linux.
- [ ] **Step 4: Run on Windows.** Copy the bundles and `rustron-node.exe` (from the CI artifact) to the Windows test machine (r3x, over SSH). Run there with HML checked out at the same commit. Expected: exit 0. Fix failures the same way.
- [ ] **Step 5: Write `docs/results/2026-12-m2-hml-tests.md`.**
  - Record the HML commit, Rustron commit, OS and Node version.
  - Include the per-status counts (ok, electron, vi.mock), with the files in the last two groups listed and moved to M3.
  - Add the pass table for both platforms and any tests that behave differently from Node.
  - Grep it for the real name, then commit with message `docs: M2 HML test results`.

### Task 13: Node conformance subset and wrap-up

**Files:**
- Create:
  - `tests/node-parallel/{NODE_VERSION,list.txt,excluded.txt,common/index.js,common/tmpdir.js,common/fixtures.js,run.mjs}`
  - the vendored test files under `tests/node-parallel/parallel/`, with Node's LICENSE alongside
  - `docs/results/2026-12-m2-conformance.md`
- Modify: `.github/workflows/ci.yml` (run the conformance list on both OSes), `README.md` (a `rustron-node` section)

**Interfaces:**
- Produces:
  - `tests/node-parallel/run.mjs --runtime <path>` runs each file in `list.txt` with cwd set to `tests/node-parallel`, and exits 1 on any failure.
  - `common/` is Rustron's own small version of Node's `test/common`, covering what the chosen tests use:
    - `mustCall`, `mustCallAtLeast`, `mustNotCall`, `mustSucceed`, `expectsError`;
    - platform flags `isWindows` and `isLinux`;
    - `tmpdir.refresh()` and `tmpdir.path`;
    - `fixtures.path()`.

    Any test needing more is excluded, not shimmed.
- Rules:
  - The tests come from Node `v24.22.3` `test/parallel`. Candidates are files matching:
    - `test-path-*`, `test-url-*`, `test-event-emitter-*`;
    - `test-util-format*`, `test-util-promisify*`, `test-buffer-*`, `test-fs-*`;
    - `test-crypto-hash*`, `test-crypto-random*`, `test-crypto-hmac*`;
    - `test-child-process-spawn*`, `test-child-process-exec-file*`;
    - `test-zlib-*`, `test-net-*`, `test-http-server*`, `test-timers-*`, `test-process-*`.
  - A candidate goes in `list.txt` if it passes, or in `excluded.txt` with a one-line reason. Valid reasons:
    - `internals` (uses `--expose-internals` or `internalBinding`);
    - `out of scope: <api>`, for an API outside M2;
    - `common: <helper>`, for a helper not in Rustron's shim.
  - A candidate that fails for any other reason is a bug, fixed test-first as in Task 12, Step 2.
  - Done means: at least 20 files on the list per built-in for `path`, `fs`, `buffer`, `events` and `timers`, and at least 5 each for the rest. Every listed file passes on Linux and Windows.

- [ ] **Step 1: Vendor the candidates and write `common/`.** Fetch them with `git archive` from the `nodejs/node` tag `v24.22.3`.
- [ ] **Step 2: Run them.** Run `node tests/node-parallel/run.mjs --runtime target/release/rustron-node --all-candidates`. Expected: a list of passes and failures.
- [ ] **Step 3: Sort the failures** into `excluded.txt` (valid reasons only) or fixes.
- [ ] **Step 4: Rerun with the list.** Run `node tests/node-parallel/run.mjs --runtime target/release/rustron-node`. Expected: exit 0, with the per-built-in counts meeting the bar.
- [ ] **Step 5: Add the CI step and update the README.** Add a CI step after `cargo test -p rustron-js` that builds `rustron-node` (release) and runs the list (`actions/setup-node` is only needed on Windows). Add a README section on `rustron-node` and what it supports.
- [ ] **Step 6: Write `docs/results/2026-12-m2-conformance.md`.** Include the counts per built-in, the exclusion reasons grouped, and links to the HML results. Grep for the real name, then commit with message `test(js): Node conformance subset`.
- [ ] **Step 7: Merge and release.** Push the branch, then wait for green CI on both OSes. Merge to `main`, and tag `v0.2.0-m2`. The release zips gain `rustron-node`, and the Windows build is signed by the existing steps (add `rustron-node.exe` to the verify step's expected files).
