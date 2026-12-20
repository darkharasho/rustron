# Rustron M3: Electron API, processes and IPC — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `rustron-host <app-dir>` runs an Electron app's built `out/` folder: its main-process JS runs on `rustron-js` with a real `electron` module, every window is a Servo webview whose page runs in its own renderer process, and preload scripts, `contextBridge` and IPC behave as they do in Electron 44. Exit test: HML's real `out/` build runs, with no fixture stub, and its main features work by hand.

**Architecture:**
- **Three threads of control, one rule.** The OS main thread runs winit and Servo (the *UI thread*). Main-process JS runs on its own *JS thread* (a `rustron_js::Runtime`). Each window's page runs in a Servo content process (Servo's multiprocess mode). **The UI thread never blocks on the JS thread.** JS sends commands; the UI thread sends events back. Getters such as `win.isMaximized()` read a state mirror on the JS side that the UI keeps current with `windowState` events.
- **A Servo-free Electron layer.** A new crate, `rustron-electron`, holds the `electron` module (JS), its ops, the command/event protocol (`UiCommand`/`UiEvent`) and the renderer runtime (the JS injected into every page). It never depends on `servo`. Its tests run a fake UI and a fake renderer, so the whole Electron API is tested without building Servo. This protocol is also the engine boundary: a CEF host (stage 3) implements the same `UiCommand`/`UiEvent` loop.
- **The host** (`rustron-host`) becomes the app launcher: it routes Servo's `--content-process` children, starts the JS thread, builds Servo in multiprocess mode once JS has registered its schemes, and turns `UiCommand`s into winit windows and Servo webviews.
- **IPC without engine patches.** Renderer→main messages leave the page as a console message carrying a per-window nonce (`WebViewDelegate::show_console_message`); main→renderer messages enter with `WebView::evaluate_javascript`. Payloads use one tagged-JSON codec with structured-clone semantics, shared by both sides. (Decision D3/D4.)

**Tech stack:**
- Rust 1.99.1, Servo `75d20deef` (plus the patch fork of Decision D7), `mozjs` 0.26.14 through `rustron-js`.
- New dependencies: `rfd` 0.15 (file dialogs; `xdg-portal` on Linux), `image` 0.25 (the version Servo already links; `nativeImage`), `arboard` through Servo's `clipboard` feature, `windows-sys` (registry, `ShellExecuteW`, named pipes) on Windows.
- Reference: Electron **44.8.0** (the version in HML's `node_modules`) for expected outputs, run on dev machines only.

**Spec:** `docs/superpowers/specs/2026-11-08-rustron-design.md` ("Processes", "Electron API surface", "Two engines"); roadmap `docs/superpowers/plans/2026-11-08-rustron-stage1-roadmap.md` (M3). Read with `docs/results/m1-notes.md` (Servo embedding facts) and `docs/results/m1-decision.md`.

**Where:** branch `m3-electron`, worktree `../rustron-m3`, from `main` (15aa4c4 or later). Merge to `main` when Task 15 passes.

## Decisions (all D1-D12 decided: recommendations accepted by darkharasho, 2026-12-19)

Each line: the question, the decision (the recommendation), and the rejected alternative. Tasks follow the decision.

- **D1 Where main-process JS runs.** **DECIDED (recommendation accepted, 2026-12-19).** **Its own thread; the UI thread never waits on it; sync getters read a mirrored state** (Tasks 2, 6, 9). Alternative: JS on the UI thread, polled from winit; simpler, but a busy main process would stop painting, which Electron never does.
- **D2 Renderer processes.** **DECIDED (recommendation accepted, 2026-12-19).** **Servo multiprocess mode, one content process per window, sandbox off in M3** (Task 9). Multiprocess is not optional: in single-process mode Servo calls `JSEngine::init` in the host process (`servo.rs:1047`), and `rustron-js` already does, so the second init fails. Servo has no content sandbox on Windows; on Linux its `gaol` sandbox is left for stage 2. HML asks for `sandbox: true`; M3 ignores it with a one-time warning.
- **D3 IPC transport.** **DECIDED (recommendation accepted, 2026-12-19).** **No Servo patch: renderer→main as console messages tagged with a secret per-window nonce, main→renderer by `evaluate_javascript`, behind a `Transport` trait** (Task 10). It works on the pinned Servo, is unaffected by the page's CSP, and CEF has the same two primitives. Alternative: patch Servo with a hidden `window.__rustronIpc` binding (binary payloads, fewer hops). Revisit if Task 15's IPC latency row fails.
- **D4 IPC serialization.** **DECIDED (recommendation accepted, 2026-12-19).** **A tagged-JSON codec with structured-clone semantics** (cycles, `undefined`, `-0`, `NaN`, `BigInt`, `Date`, `RegExp`, `Map`, `Set`, `ArrayBuffer` and typed arrays, `Error`), **checked against Node's `structuredClone`** (Task 4). Engine-neutral. Alternative: SpiderMonkey structured-clone bytes, which need a Servo patch and tie both sides to one mozjs build.
- **D5 `contextBridge` isolation.** **DECIDED (recommendation accepted, 2026-12-19).** **Emulated in the page's world**: the preload runs as a Servo user script before any page script, `ipcRenderer` stays in its closure, and `exposeInMainWorld` defines frozen, cloned copies (Task 5). Servo has no isolated worlds, so a hostile page could still tamper with built-in prototypes the preload uses later. Fine for darkharasho's own pages; real isolated worlds are later Servo work. Alternative: block M3 on isolated worlds in Servo.
- **D6 `loadFile` and CSP `'self'`.** **DECIDED (recommendation accepted, 2026-12-19).** **`loadFile(path)` loads `app://app/<path relative to the app dir>`, and the app protocol adds `app:` after every `'self'` in the CSP `<meta>` of HTML it serves** (Task 9). Servo gives `app:` and `file:` URLs opaque origins, so `'self'` never matches (M1 notes; `content-security-policy` 0.9.0 compares origins). Pages see `location.protocol === 'app:'`, not `'file:'`; the results doc lists this. Alternatives: patch Servo/url to give these schemes tuple origins (wide blast radius), or serve the app as intercepted `https://app.invalid/` (no rewrite, but further from Electron).
- **D7 Servo patches and crash reporting.** **DECIDED (recommendation accepted, 2026-12-19).** **Start a Servo patch fork now: `darkharasho/servo`, branch `rustron/75d20deef`, wired in with Cargo `[patch."https://github.com/servo/servo"]`.** Its first patch makes the constellation treat a content process that exits as a panic of its event loop, so the embedder gets `notify_crashed` (Task 12). At this rev a *killed* renderer is only removed (`constellation.rs:1253`), and the window silently stops. M4's image-memory fix lands in the same fork. Alternative: no fork; renderer kills go undetected until M4 (fails the roadmap's `render-process-gone` item).
- **D8 Frameless drag regions.** **DECIDED (recommendation accepted, 2026-12-19).** **The app protocol copies `-webkit-app-region: drag|no-drag` declarations in served CSS into a custom property `--rustron-app-region`; the renderer runtime reads it on `mousedown` and asks the host to `drag_window()`; the host does resize edges and double-click maximize itself** (Task 11). Servo drops the unknown property, but custom properties survive and inherit like `app-region`. Alternative: hit-test regions in the host from layout data (needs Servo API that doesn't exist).
- **D9 X11/XWayland panic** **DECIDED (recommendation accepted, 2026-12-19).** (`surfman` `egl/surface.rs:173`). **Fix it in M3** (Task 13): window code is rewritten here, and the Steam Deck's Gaming Mode is XWayland. Alternative: leave it for M7.
- **D10 Left out of M3, as known gaps.** **DECIDED (recommendation accepted, 2026-12-19).** **`safeStorage` reports unavailable** (the Chromium-compatible format is M5; HML then refuses to store a GitHub token, with its own message); **`Notification.isSupported()` is `false`**; **`webUtils.getPathForFile` returns `''`** (the host has no OS file drop into pages yet, so HML's drag-and-drop install doesn't work); the **Nexus pages window** opens but `will-download` never fires (partitions share the default session). The exit checklist leaves these out. Alternative: pull any of them into M3 as an extra task.
- **D11 Errors in the main process.** **DECIDED (recommendation accepted, 2026-12-19).** **Electron's behaviour, read from Electron 44.8.0 reference runs** (Task 1): an uncaught exception or unhandled rejection does not end the process the way it does in Node. Alternative: keep Node's exit-1 (an `ipcMain.handle` bug would kill HML).
- **D12 File dialogs.** **DECIDED (recommendation accepted, 2026-12-19).** **`rfd` with the XDG portal on Linux and `IFileDialog` on Windows** (Task 7). Gaming Mode on the Deck may lack a file-chooser portal; M7 checks it there.

The M1 ANGLE note needs no decision: content processes are re-runs of `rustron-host` itself and do no GL (WebRender paints in the main process), so `libEGL.dll`/`libGLESv2.dll` beside `rustron-host.exe` stay the only extra files. Task 14 checks this from a zip install.

## Global Constraints

- **No app code changes.** HML runs from its own `out/` as built by `electron-vite build`. Nothing in HML is edited, copied into this repo, or stubbed.
- **One JavaScript engine.** No V8, Node or Deno ships. Node and Electron are used only on dev machines and in CI tooling.
- **`rustron-electron` and `rustron-js` must not depend on `servo`.** `cargo tree -p rustron-electron | grep -c servo` is `0`. One `mozjs_sys` (`153.6.0-2`) in the workspace.
- **Servo pin.** `75d20deef`, or the fork branch `rustron/75d20deef` that only adds patches on top of it (Decision D7). Each patch is one commit with an upstreamable message.
- **Electron is the reference: 44.8.0.** Every `tests/electron/**` case with a `.out` file produces that stdout under Electron 44.8.0 (generated by `tools/electron-ref`) and under Rustron. Cases marked `// rustron-only` are the exception, each with a one-line reason.
- **Platforms: Linux (Wayland and X11) and Windows.** macOS must not be designed out.
- **Real name.** Never in committed files, commit messages, logs, results or test output. Use `darkharasho`. Grep before every commit.
- **HML stays out of the repo**, read from a path given on the command line (default `~/Documents/GitHub/hml`, commit 634a969 or later).
- **Local builds and tests** run as `nice -n 19 taskset -c 0-3 cargo … -j 4`. Never two Servo builds at once.
- **CI** triggers stay `push` only. **Commits** end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **A window created with `show: false` must still get `ready-to-show`.** HML only shows its window from that event; if it never fires, HML never appears. It must fire after the first frame, even if the window is hidden or (Wayland) never mapped; at the latest right after `did-finish-load`. Tests: `window/ready-to-show-hidden.js` (Task 6), host e2e `window/ready-to-show-hidden` (Task 9).
2. **`invoke` rejections keep Electron's message**, `Error invoking remote method '<channel>': Error: <message>`, because HML strips exactly that prefix. A handler that throws a non-Error, or rejects, follows Electron too. Test: `ipc/invoke-errors.js` (Task 5).
3. **Nothing sent early is lost or reordered.** `webContents.send` from `did-finish-load`, several sends in one tick, and events the preload's early listener holds must arrive in order. Tests: `ipc/send-order.js`, `ipc/send-on-did-finish-load.js` (Task 5), host e2e of both (Task 10).
4. **A bug in main-process JS doesn't end the app.** A throwing `ipcMain.handle` rejects only that call; an uncaught exception or unhandled rejection behaves as in Electron 44.8.0. Tests: `errors/uncaught.js`, `errors/unhandled-rejection.js` (Task 1), `ipc/invoke-errors.js` (Task 5).
5. **Quitting leaves nothing behind.** Closing the last window → `window-all-closed` → `app.quit()` → `before-quit`, `will-quit`, `quit` → exit code 0, and no content process survives, also after a renderer crash. Tests: `app/quit-order.js` (Task 3), host e2e `app/quit-order` and `crash/no-orphans` (Tasks 9, 12).

---

## File structure

```
crates/rustron-js/src/extension.rs          # Extension: extra ops, JS sources, built-ins, error policy
crates/rustron-electron/                     # NEW, Servo-free
  Cargo.toml  build.rs                       # embeds js/** like rustron-js
  src/
    lib.rs                                   # extension(), run_main_process(), RENDERER_RUNTIME
    protocol.rs                              # UiCommand, UiEvent, OpValue conversions
    port.rs                                  # channel(): UiPort (JS side) / UiHandle (UI side)
    ops/{ui.rs,app.rs,shell.rs,native_image.rs,single_instance.rs,deep_link.rs}
    bin/rustron-electron-test.rs             # runs a main script against FakeUi
    fake/{ui.rs,renderer.rs}                 # FakeUi + fake renderer (a second rustron-js Runtime)
  js/
    electron/{index.js,app.js,browser_window.js,web_contents.js,ipc_main.js,protocol.js,
              session.js,shell.js,dialog.js,native_image.js,notification.js,safe_storage.js,pump.js}
    shared/codec.js                          # D4, used by both sides
    renderer/{runtime.js,ipc_renderer.js,context_bridge.js,preload_require.js,app_region.js}
  tests/
    electron_suite.rs                        # one #[test] per area over tests/electron/<area>
    codec_suite.rs                           # codec corpus vs Node structuredClone
tests/electron/                              # shared by rustron-electron and host e2e
  _harness.js                                # openTestWindow(); runs under Electron and Rustron
  <area>/<name>.js [.preload.js] [.page.js] .out
tools/electron-ref/{run.mjs,README.md}       # regenerates .out files with Electron 44.8.0
crates/rustron-host/src/
  main.rs                                    # content-process dispatch, arg parsing
  launcher.rs                                # JS thread + UI loop wiring
  engine/{mod.rs,servo.rs}                   # WebEngine trait; the Servo implementation
  ui/{mod.rs,window.rs,input.rs,frame.rs,dialog.rs}
  transport.rs                               # D3
  app_protocol.rs                            # + CSP and app-region rewrites, custom schemes
crates/rustron-host/tests/e2e.rs             # runs selected tests/electron cases on the real host
docs/results/2026-12-m3-hml.md
```

**Test convention (all tasks):**
- `tests/electron/<area>/<name>.js` is a main-process script. Optional siblings: `<name>.preload.js` (the window's preload) and `<name>.page.js` (a script the test page loads). `<name>.out` holds the exact expected stdout. First-line comments as in M2: `// exit: N`, `// stderr-contains: <text>`, `// rustron-only: <reason>`.
- `_harness.js` exports `openTestWindow({ preload, page, show = false }) -> Promise<BrowserWindow>`: it makes a window, loads a generated HTML file that includes `page`, prints renderer console lines as `[renderer] <message>` (from `console-message`), and resolves on `did-finish-load`. Tests end with `app.exit(code)` or `app.quit()`.
- `cargo test -p rustron-electron --test electron_suite <area>` runs an area on `rustron-electron-test` (fake UI). `cargo test -p rustron-host --test e2e` runs the cases listed in `e2e.rs` on `rustron-host --headless`. Both compare with the same `.out`.
- `node tools/electron-ref/run.mjs --electron ~/Documents/GitHub/hml/node_modules/electron/dist/electron [--case <area>/<name>]` writes `.out` files from Electron 44.8.0 (needs a display, or `--ozone-platform=headless`). Commit regenerated outputs only when the change is intended.

---

### Task 1: `rustron-js` extensions and Electron's error policy

**Files:**
- Create: `crates/rustron-js/src/extension.rs`, `crates/rustron-js/tests/js/extension/*`
- Modify: `crates/rustron-js/src/{lib.rs,ops/mod.rs,engine/mod.rs}`, `js/internal/{loader.js,process.js,bootstrap.js}`

**Interfaces:**
- Produces:
  - `pub struct Extension { pub ops: OpRegistry, pub sources: &'static [(&'static str, &'static str)], pub builtins: &'static [(&'static str, &'static str)], pub setup: Option<&'static str> }`. `sources` paths are namespaced by the extension (e.g. `electron/app.js`); `builtins` maps a module name to a source path; `setup` is a source path run after bootstrap, before the main script.
  - `pub enum ErrorPolicy { Node, Electron }` on `RuntimeOptions { …, pub errors: ErrorPolicy }` (default `Node`, so M2's tests don't change).
  - `Runtime::with_extensions(options: RuntimeOptions, extensions: Vec<Extension>) -> anyhow::Result<Runtime>`; `Runtime::new` = no extensions.
  - `OpRegistry::new() -> OpRegistry` (empty) becomes `pub`.
  - Under `ErrorPolicy::Electron`, the behaviour of an uncaught exception and an unhandled rejection is whatever Electron 44.8.0 does in the reference runs (Step 1), implemented in `process.js` by installing that default handler.

- [ ] **Step 1: Record Electron's behaviour.** Write `tests/electron/errors/uncaught.js` (throws in a `setTimeout`, then logs from a later timer and exits 0 from a third) and `errors/unhandled-rejection.js` (same with `Promise.reject`). Write the minimal `tools/electron-ref/run.mjs` now (runs one main script under Electron, writes stdout to `.out`, prints exit code and stderr). Generate both `.out` files and note in the task report whether Electron printed a dialog, kept running, and the exit code.
- [ ] **Step 2: Write the failing tests.** `tests/js/extension/builtin.js` (`// rustron-only: needs the test extension`) does `require('rustron-test-ext').hello()` and prints `hello from extension`; `js_suite.rs` runs the `extension` area with a test `Extension` that registers one sync op and that built-in. `extension/electron-policy-uncaught.js` and `…-rejection.js` mirror Step 1's cases with `ErrorPolicy::Electron`; their `.out` and exit code equal Step 1's.
- [ ] **Step 3: Run `cargo test -p rustron-js --test js_suite extension`.** Expected: FAIL.
- [ ] **Step 4: Implement.** The loader's `BUILTINS` gets the extension built-ins through `registerBuiltin` during bootstrap; the extension's sources join `JS_SOURCES` lookups; extension ops are merged into the `ops` object (a name clash is a startup error).
- [ ] **Step 5: Run the `extension` area and the whole suite** (`cargo test -p rustron-js`). Expected: PASS, M2's cases unchanged.
- [ ] **Step 6: Commit.** `feat(js): extensions and the Electron error policy`.

> **As built (2026-12-19).** Electron 44.8.0's reference runs: an uncaught exception goes to a default `'uncaughtException'` listener (`listenerCount` is never 0) that calls `dialog.showErrorBox`, which blocks under a real Electron, so the `errors/*` cases replace it with a no-op; the process goes on. An unhandled rejection is **not** an uncaught exception: Electron runs Node's `--unhandled-rejections=warn` (two `UnhandledPromiseRejectionWarning`s on stderr, no dialog). `ErrorPolicy::Electron` does exactly that. The `extension` area runs on a new test-only bin, `rustron-ext-test` (test extension + Electron policy), not `rustron-node`. Also added: `OpState::put_extra/extra/take_extra` and `Runtime::put_state` (typed state for extension ops), `OpRegistry::merge`, and `registerInternalPrefix` so a built-in can `require('electron/app')` (extension sources are internal modules named by their first path segment). `// rustron-only: <reason>` headers are accepted by `js_suite`. Local builds need `LIBRARY_PATH` to hold a `libstdc++.so` symlink on this machine (`~/.cache/rustron-libs`; Bazzite ships no dev link).

### Task 2: `rustron-electron`: protocol, event pump and the fake UI

**Files:**
- Create: the crate (`Cargo.toml`, `build.rs`, `src/{lib.rs,protocol.rs,port.rs,ops/ui.rs}`, `src/bin/rustron-electron-test.rs`, `src/fake/{ui.rs,renderer.rs}`, `js/electron/{index.js,pump.js}`, `tests/electron_suite.rs`), `tests/electron/_harness.js`, `tests/electron/pump/*`
- Modify: `.github/workflows/ci.yml` (run `cargo test -p rustron-electron` on both jobs after `rustron-js`)

**Interfaces:**
- Consumes: Task 1's `Extension`, `ErrorPolicy::Electron`.
- Produces:
  - `pub fn channel(waker: Box<dyn Fn() + Send>) -> (UiPort, UiHandle)`. `UiPort` (JS thread) holds `std::sync::mpsc::Sender<UiCommand>` plus the waker, and a `tokio::sync::mpsc::UnboundedReceiver<UiEvent>`. `UiHandle` (UI thread) holds `Receiver<UiCommand>` and `UnboundedSender<UiEvent>`. Sending a command calls the waker (the host's winit `EventLoopProxy`).
  - `pub struct AppSpec { pub app_dir: PathBuf, pub argv: Vec<String>, pub exec_path: PathBuf, pub cwd: PathBuf }`; `pub fn run_main_process(spec: AppSpec, port: UiPort) -> anyhow::Result<i32>`: reads `<app_dir>/package.json` `main`, runs it with `ErrorPolicy::Electron` and the electron extension; returns the exit code after `quit`.
  - `UiCommand` and `UiEvent` (in `protocol.rs`), each with `to_op_value`/`from_op_value`. JS sends `{ type, ...fields }` objects through sync op `ui.send(cmd)`; async op `ui.next()` resolves with the next event object. The pump in `pump.js` is a ref'd handle from startup until `quit`, so the process lives until the app quits (as Electron does).
    - Commands: `registerSchemes {schemes:[{scheme,standard,secure,supportFetchAPI,corsEnabled}]}`, `start {}`, `createWindow {id, webContentsId, options, preload?}`, `loadUrl {webContentsId, url}`, `windowOp {id, op:'show'|'hide'|'focus'|'blur'|'minimize'|'maximize'|'unmaximize'|'restore'|'close'|'destroy'}`, `setFullScreen {id,on}`, `setTitle {id,title}`, `setBounds {id,bounds}`, `setMinimumSize {id,width,height}`, `ipcSend {webContentsId, payload}`, `editCommand {webContentsId, command:'cut'|'copy'|'paste'|'selectAll'}`, `navigationReply {requestId, allow}`, `windowOpenReply {requestId, allow}`, `protocolResponse {requestId, status, headers, body}`, `showDialog {requestId, windowId?, kind:'open'|'save', options}`, `quit {code}`.
    - Events: `ready {}`, `windowState {id, bounds, maximized, minimized, fullScreen, focused, visible}`, `closeRequested {id}`, `closed {id}`, `didStartLoading {webContentsId}`, `domReady {webContentsId}`, `didFinishLoad {webContentsId}`, `firstFrame {webContentsId}`, `titleChanged {webContentsId, title}`, `consoleMessage {webContentsId, level, message}`, `ipc {webContentsId, payload}`, `navigation {requestId, webContentsId, url}`, `windowOpen {requestId, webContentsId, url, frameName, features}`, `protocolRequest {requestId, url, method, headers}`, `rendererGone {webContentsId, reason, exitCode}`, `beforeInput {webContentsId, input}`, `dialogResult {requestId, canceled, filePaths, filePath}`.
  - `rustron-electron-test <main.js> [args…]`: runs `run_main_process` against `FakeUi`. `FakeUi` answers `start` with `ready`; for `createWindow` it starts a fake renderer and reports `windowState`; `loadUrl` of the harness page runs, in the fake renderer, the renderer runtime (Task 5), the preload, then the page script, then emits `domReady`, `didFinishLoad`, `firstFrame`. The fake renderer is a second `rustron_js::Runtime` on its own thread with a minimal `window`/`document`/`console` shim; its console lines become `consoleMessage` events.

- [ ] **Step 1: Write the failing tests.** `pump/ready.js`: `require('electron').app.whenReady().then(() => { console.log('ready'); app.exit(0) })` → `ready`. `pump/stays-alive.js`: after ready, with no window, no server and no other timer, a 100 ms timer calls `app.exit(3)`; the process must not exit before it (Electron keeps the main process alive until quit). `.out` empty, `// exit: 3`. Generate both `.out` files with `tools/electron-ref`.
- [ ] **Step 2: Run `cargo test -p rustron-electron --test electron_suite pump`.** Expected: FAIL (crate missing).
- [ ] **Step 3: Implement the crate, protocol, ports, pump and `FakeUi`/fake renderer.** `require('electron')` returns `index.js`, which lazily requires each API file.
- [ ] **Step 4: Run the `pump` area.** Expected: PASS.
- [ ] **Step 5: Check the crate is Servo-free.** `cargo tree -p rustron-electron | grep -c servo` → `0`.
- [ ] **Step 6: Commit.** `feat(electron): rustron-electron crate, UI protocol and fake UI`.

> **As built.** `UiCommand`/`UiEvent` are `serde` enums (`#[serde(tag = "type")]`) converted through a JSON tree (`protocol.rs`); bytes in a `protocolResponse` travel as arrays of numbers there, which Task 10 may replace if it shows in the IPC numbers. `_harness.js` inlines the page script in a `data:` URL, so the page needs no file or origin of its own. `run_main_process` (reads `package.json`) and `run_script` (a lone script, app named `Electron`, as `electron file.js`) both exist. A case may carry `// app-dir: <dir>` to run as `electron <dir>` (a fixture app whose `main` is the case); `tools/electron-ref` and `electron_suite` both honour it. Minimal `app.js` (ready, exit) lived here; Task 3 grew it.

### Task 3: `app`

**Files:**
- Create: `js/electron/app.js`, `src/ops/app.rs`, `tests/electron/app/*`

**Interfaces:**
- Consumes: Task 2's pump and `AppSpec`.
- Produces, matching Electron 44.8.0:
  - Lifecycle: `whenReady()`, `isReady()`, events `ready`, `before-quit`, `will-quit`, `quit`, `window-all-closed`, `browser-window-created`, `browser-window-focus`, `browser-window-blur`, `activate` (never emitted off macOS), `second-instance` (Task 8).
  - `quit()` (emits `before-quit`, closes windows, then `will-quit`, then `quit`; any `preventDefault` stops it), `exit(code)` (no events), the default "quit when all windows close" applies only when nothing listens to `window-all-closed`.
  - `getPath(name)` for `home`, `appData`, `userData`, `sessionData`, `temp`, `exe`, `module`, `desktop`, `documents`, `downloads`, `logs`, `crashDumps`; `setPath`. `appData` is `$XDG_CONFIG_HOME` or `~/.config` on Linux, `%APPDATA%` on Windows; `userData` is `appData/<name>`, where `name` is `package.json` `productName` or `name`.
  - `getName()`, `setName()`, `getVersion()` (from `package.json`), `getAppPath()` (= `app_dir`), `isPackaged` (`false` when run as `rustron-host <app-dir>`; M6 sets it), `getLocale()`, `setAppUserModelId()` (Windows: stored; elsewhere no-op), `dock` (`undefined` off macOS).
  - `process.type === 'browser'`, `process.versions.electron === '44.8.0'`, `process.versions.rustron`, `process.resourcesPath` (`<exe dir>/resources`), `process.argv` = `[execPath, app_dir, ...args]` as with `electron <app-dir>`.

- [ ] **Step 1: Write the failing tests** and generate their `.out` with Electron: `app/paths.js` prints `getPath('userData')` relative to `getPath('appData')`, `getName()`, `getVersion()` for a fixture `package.json` (`tests/electron/app/fixture-app/`), and `isPackaged`; `app/quit-order.js` opens a window with the harness, listens to every quit event, closes the window, and expects `window-all-closed`, then (calling `app.quit()`) `before-quit`, `will-quit`, `quit`; `app/quit-prevented.js` prevents the first `before-quit` and quits on the second; `app/process.js` prints `process.type` and `typeof process.versions.electron`.
- [ ] **Step 2: Run `cargo test -p rustron-electron --test electron_suite app`.** Expected: FAIL.
- [ ] **Step 3: Implement `app.js` and `ops/app.rs`** (paths, `package.json` reading, locale from `LANG`/`GetUserDefaultLocaleName`).
- [ ] **Step 4: Run the `app` area.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(electron): app lifecycle, paths and metadata`.

> **As built.** Plan corrections from the Electron 44.8.0 runs: (1) `quit-order` has **no window** here (`BrowserWindow` is Task 6); the window-closing variant moves to Task 6 as `window/quit-last-window.js`. (2) Electron emits the process `exit` event **before** the app `quit` event (`will-quit`, `process exit 0`, `quit 0`); `app.js` does the same. (3) Name, version and `userData` come from `package.json` only in app-directory mode (`electron <dir>`); `electron file.js` gives name `Electron` and version `44.8.0`. `app/paths` and `app/process` therefore use `// app-dir:` fixtures. (4) `process.argv` in Electron carries switches (`--no-sandbox`); Rustron's is `[execPath, app_dir, ...args]` as planned; the tests don't print it. (5) `getPath('temp')` honours `TMPDIR`. Added `app/quit-prevented` and `app/exit-no-events`.

### Task 4: The IPC codec

**Files:**
- Create: `crates/rustron-electron/js/shared/codec.js`, `crates/rustron-electron/tests/codec_suite.rs`, `crates/rustron-electron/tests/codec/{corpus.js,check-node.mjs}`

**Interfaces:**
- Produces: `codec.js` exports `encode(value) -> string` and `decode(text) -> value`.
  - Wire format: JSON of `{ v: 1, root: <node>, refs: [<node>…] }`. A node is a JSON primitive (`null`, boolean, finite number other than `-0`, string), or a tagged array: `["u"]` undefined, `["n", "NaN"|"Infinity"|"-Infinity"|"-0"]`, `["b", "<decimal>"]` BigInt, `["r", i]` reference to `refs[i]` (every object is stored once in `refs`, so cycles and shared references survive). Refs: `["o", [[key, node]…]]` plain object (own enumerable string keys), `["a", length, [[index, node]…]]` array (holes kept), `["d", ms]` Date, `["x", source, flags]` RegExp, `["m", [[k, v]…]]` Map, `["s", [v…]]` Set, `["ab", base64]` ArrayBuffer, `["t", "<Uint8Array|Int16Array|…|DataView>", base64, byteOffset, length]` view (a Node `Buffer` arrives as `Uint8Array`, as in Electron), `["e", name, message, stack?, cause?]` Error.
  - A function, symbol, `WeakMap`, `Promise` or host object throws an `Error` with message `An object could not be cloned.` (Electron's), naming nothing else.
- [ ] **Step 1: Write the corpus and the failing test.** `corpus.js` exports ~40 named values covering every tag, a self-cycle, a shared sub-object, a sparse array, an object with a `__proto__` own key, a 1 MB `Uint8Array`, a typed-array view with a non-zero offset, lone surrogates in strings, and the error cases. `check-node.mjs` (run by `codec_suite.rs` when `node` is on PATH) asserts for each value that `decode(encode(x))` is deep-equal (`util.isDeepStrictEqual`, plus identity checks for cycles) to `structuredClone(x)`, and that the error cases throw where `structuredClone` throws. `codec_suite.rs` also runs the same checks on `rustron-node`.
- [ ] **Step 2: Run `cargo test -p rustron-electron --test codec_suite`.** Expected: FAIL.
- [ ] **Step 3: Implement `codec.js`.** It must use only captured built-ins (it runs in pages that may have replaced globals): take `JSON`, `Object.keys`, `Array.isArray`, `Map.prototype.forEach` etc. once at load.
- [ ] **Step 4: Run it.** Expected: PASS on Node and `rustron-node`.
- [ ] **Step 5: Commit.** `feat(electron): structured-clone IPC codec`.

> **As built.** Wire details that differ from the sketch above: array and object entries are `[key, node]` with string keys (arrays keep their other own enumerable keys, as `structuredClone` does); views hold a `["r", i]` reference to their `ArrayBuffer` (so views of one buffer keep sharing it, and a Node `Buffer` still arrives as `Uint8Array`) instead of base64 bytes of their own; `["w", kind, node]` encodes `Number`/`String`/`Boolean`/`BigInt` wrapper objects; a Date holds a node (so an invalid date survives). `codec_suite.rs` runs the check on `rustron_js::Runtime` in-process (a bin of another package has no `CARGO_BIN_EXE_` variable) and on `node`. 51 values and 5 refused cases match `structuredClone`. A Proxy cannot be detected from JS and is cloned as its target.

### Task 5: Renderer runtime, preload, `contextBridge` and IPC

**Files:**
- Create: `js/renderer/{runtime.js,ipc_renderer.js,context_bridge.js,preload_require.js}`, `js/electron/ipc_main.js`, `tests/electron/ipc/*`, `tests/electron/preload/*`
- Modify: `src/lib.rs` (export the renderer script builder), `src/fake/renderer.rs`

**Interfaces:**
- Consumes: Task 4's codec, Task 2's `ipc`/`ipcSend`.
- Produces:
  - `pub fn renderer_user_script(cfg: &RendererConfig) -> String`, `pub struct RendererConfig { pub nonce: String, pub web_contents_id: u32, pub preload: Option<(PathBuf, String)>, pub platform: &'static str }`. The script: does nothing unless `window.top === window` (no preload in subframes, as Electron's default); captures `console.log`, `JSON` and the codec before anything else; sets up `ipcRenderer`, `contextBridge`, `webUtils`; then runs the preload source as CommonJS with `preload_require` (`electron` → `{ ipcRenderer, contextBridge, webUtils }`, `events`, `timers`, `url`; anything else throws `module not found: <name> (Rustron preload sandbox)`) and a sandbox `process` (`platform`, `arch`, `type: 'renderer'`, `versions`, `env: {}`, `argv: []`).
  - **Transport hooks** (D3), set by the host or the fake renderer: outbound `__rustronPost(text)` = captured `console.log('\u0001rustron:' + nonce + ':' + text)`; inbound `window.__rustronDeliver(nonce, text)` is a non-enumerable, non-configurable global that ignores calls with the wrong nonce. Message text is `codec.encode({ k, ... })` with kinds `invoke {id, channel, args}`, `send {channel, args}`, `reply {id, ok, value|error}` (inbound), `event {channel, args}` (inbound), `drag {}` / `toggleMaximize {}` (Task 11; handled by the host, never reach JS).
  - `ipcRenderer`: `invoke`, `send`, `on`, `once`, `off`, `removeListener`, `removeAllListeners`. Listeners get `(event, ...args)` where `event` is `{ sender: ipcRenderer, senderId: 0 }`. `sendSync` throws `ipcRenderer.sendSync is not supported by Rustron`.
  - `contextBridge.exposeInMainWorld(key, api)` (and `exposeInIsolatedWorld` → throws): defines `window[key]` non-writable, non-configurable; objects are copied (functions wrapped so arguments and results are copied through the codec's clone rules, promises passed through), frozen; primitives as is. A second expose of the same key throws as Electron does.
  - `webUtils.getPathForFile(file)` returns `''` (D10).
  - Main side `ipcMain`: `handle`, `handleOnce`, `removeHandler`, `on`, `once`, `off`, `removeListener`, `removeAllListeners`. The event object: `{ sender: WebContents, senderFrame, processId, frameId, reply(channel, ...args), returnValue }`, with `senderFrame === sender.mainFrame` for the top frame. A second `handle` on a channel throws `Attempted to register a second handler for '<channel>'`. An `invoke` with no handler rejects with `No handler registered for '<channel>'` (both with Electron's `Error invoking remote method '<channel>': ` prefix).
  - `WebContents.send(channel, ...args)` encodes once and sends `ipcSend`. Messages sent before the page's runtime exists are queued in the UI per webContents and delivered, in order, right after the user script runs.

- [ ] **Step 1: Write the failing tests** (each with preload and page siblings) and generate their `.out` with Electron:
  - `ipc/invoke.js`: handler returns `{ n: 1, when: new Date(0), bytes: Uint8Array.of(1,2), m: new Map([[1,'a']]) }`; the page prints the result's types and values.
  - `ipc/invoke-errors.js`: handlers that throw `new Error('boom')`, throw a string, return a rejected promise, plus an unregistered channel; the page prints each `e.message` (Review Focus 2).
  - `ipc/send-order.js`: main sends 100 numbered events in one tick from `did-finish-load`; the page prints `in order: true` (Review Focus 3).
  - `ipc/send-on-did-finish-load.js`: a preload holding early events like HML's (`MAX_EARLY_EVENTS` pattern) receives an event sent during `did-finish-load` and replays it to a page subscriber added later.
  - `ipc/sender-frame.js`: the handler prints `e.senderFrame === e.sender.mainFrame` and `BrowserWindow.fromWebContents(e.sender) === win`.
  - `ipc/clone-errors.js`: the page invokes with a function argument; prints the rejection message.
  - `preload/expose.js`: `exposeInMainWorld('api', { f, n: 1, nested: { g } })`; the page prints `Object.isFrozen(window.api)`, the result of `api.f(2)`, that `window.api = 1` doesn't replace it, and `typeof ipcRenderer` on `window` (`undefined`).
  - `preload/runs-first.js`: the page's first line prints `typeof window.api` → `object`.
  - `preload/require-sandbox.js`: the preload requires `fs`; the page prints the error message (`// rustron-only:` because Electron's text differs; the check is that it throws).
- [ ] **Step 2: Run `cargo test -p rustron-electron --test electron_suite ipc preload`.** Expected: FAIL.
- [ ] **Step 3: Implement the renderer runtime, `ipcMain` and the fake renderer's transport** (the fake renderer calls `__rustronDeliver` directly and turns `__rustronPost` output into `ipc` events, so the same parsing code runs as in the host).
- [ ] **Step 4: Run both areas.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(electron): renderer runtime, contextBridge and IPC`.

> **As built.** `renderer_user_script` bundles `shared/codec`, `renderer/{emitter,ipc_renderer,context_bridge,preload_require,runtime}` and the preload (as a function body) in one IIFE with a mini `require`; `arch`, `versions` and `preloadPath` come from the config it builds. `transport_text(message, nonce)` and `deliver_script(nonce, text)` are public for the host. The fake renderer is a second `Runtime` per page (`fake/renderer.rs`, `js/fake/renderer_setup.js`): it removes `process`, `Buffer` and `global` from the page, runs the user script and the page's inline `<script>`s (from a `data:text/html` URL), then emits `DomReady`, `DidFinishLoad`, `FirstFrame`. `ipcSend` payloads for a web contents with no page yet are queued and delivered first. Deviation: Task 5's tests need windows, so a minimal `browser_window.js`/`web_contents.js` (creation, `loadURL`, `send`, statics, `console-message`, load events) landed here; Task 6 completes them. `ipc/sender-frame.page.js` waits 200 ms (the earlier version raced the main script's `win` assignment, and Electron failed it too). `preload/expose` also prints `Object.isFrozen`. Local builds need `LIBRARY_PATH=~/.cache/rustron-libs`.

### Task 6: `BrowserWindow` and `webContents`

**Files:**
- Create: `js/electron/{browser_window.js,web_contents.js}`, `tests/electron/window/*`

**Interfaces:**
- Consumes: Tasks 2, 3, 5.
- Produces, matching Electron 44.8.0 for what HML and `@electron-toolkit/utils` use:
  - `new BrowserWindow(options)`: `width`, `height`, `minWidth`, `minHeight`, `x`, `y`, `show`, `frame`, `titleBarStyle`, `backgroundColor`, `title`, `icon`, `parent`, `resizable`, `autoHideMenuBar` (ignored), `webPreferences.{preload, contextIsolation, nodeIntegration, sandbox, partition}`. `titleBarStyle: 'hidden'` or `frame: false` → no system frame on Windows/Linux. `nodeIntegration: true` or `contextIsolation: false` throws `Rustron requires contextIsolation and no nodeIntegration` (none of the 22 apps use them).
  - Statics: `getAllWindows()`, `getFocusedWindow()`, `fromWebContents(wc)`, `fromId(id)`. Ids count from 1; `webContents.id` has its own counter from 1.
  - Methods: `loadURL`, `loadFile` (Task 9 maps it), `show`, `hide`, `focus`, `blur`, `close`, `destroy`, `isDestroyed`, `minimize`, `maximize`, `unmaximize`, `restore`, `isMinimized`, `isMaximized`, `isFullScreen`, `setFullScreen`, `isFocused`, `isVisible`, `setTitle`, `getTitle`, `getBounds`, `setBounds`, `setMinimumSize`, `getMinimumSize`. Getters read the mirror kept by `windowState`; setters update the mirror at once and send the command.
  - Events: `ready-to-show` (first `firstFrame`, or `didFinishLoad` if no frame arrived — Review Focus 1), `show`, `hide`, `focus`, `blur`, `maximize`, `unmaximize`, `minimize`, `restore`, `enter-full-screen`, `leave-full-screen`, `resize`, `move`, `close` (cancellable; `closeRequested` → `close` → `destroy` unless prevented), `closed`, `page-title-updated` (default sets the title unless prevented).
  - `webContents`: `id`, `send`, `loadURL`, `getURL`, `getTitle`, `isDestroyed`, `isLoading`, `reload`, `mainFrame`, `cut`/`copy`/`paste`/`selectAll` (→ `editCommand`), `setWindowOpenHandler`, `isDevToolsOpened()` (`false`), `openDevTools`/`closeDevTools` (warn once: not supported), `getOSProcessId()` (Task 12). Events: `did-start-loading`, `dom-ready`, `did-finish-load`, `will-navigate` (cancellable; answered with `navigationReply`), `will-frame-navigate`, `before-input-event` (emitted after the key reached the page; `preventDefault()` has no effect, documented — the host has no default shortcuts to suppress), `console-message`, `render-process-gone` (`(event, { reason, exitCode })`), `did-create-window`. `setWindowOpenHandler` decides `windowOpen` requests: `deny` → `windowOpenReply {allow:false}`; `allow` → a new `BrowserWindow` with `overrideBrowserWindowOptions`.
  - Destroyed windows throw `Object has been destroyed` from every method except `isDestroyed`, as Electron does.

- [ ] **Step 1: Write the failing tests** and generate their `.out` with Electron:
  - `window/ready-to-show-hidden.js`: `show:false`, prints `ready-to-show` then `isVisible` before and after `show()` (Review Focus 1).
  - `window/state.js`: maximize, unmaximize, fullscreen on/off, minimize, restore; prints each event and the getter after it (Electron reference: run with a window manager; the fake UI applies commands at once).
  - `window/close-prevented.js`: first `close` prevented, second goes through; prints `closed` and `isDestroyed()`, then that `getTitle()` throws `Object has been destroyed`.
  - `window/statics.js`: two windows; prints `getAllWindows().length`, `fromWebContents(w2.webContents) === w2`, ids.
  - `window/open-handler.js`: the page calls `window.open('https://example.com')`; the handler logs the URL and denies; no window is created.
  - `window/will-navigate.js`: the page sets `location.href = 'https://example.com'`; the handler prevents it; prints the URL.
  - `window/title.js`: page sets `document.title`; prints `page-title-updated` and `getTitle()`.
- [ ] **Step 2: Run `cargo test -p rustron-electron --test electron_suite window`.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the `window` area** and all earlier areas. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(electron): BrowserWindow and webContents`.

> **As built.** `win.close()` emits `close` synchronously (as Electron does, found in the reference run) and destroys the window unless prevented; `destroy()` and a prevented-then-repeated `close()` mark the window destroyed at once, send `windowOp destroy`, then emit `closed` (so `getAllWindows()` is already shorter). Getters read `_state`; `_ui` is what the UI last reported and is what events are diffed against, so a setter never swallows the event. `window/last-window-quit.js` (Review Focus 5) and `window/close-prevented.js` (which needs a `window-all-closed` listener, or Electron quits first) were added. The cases trigger page actions from page timers rather than `executeJavaScript` (not in the plan's API list). The fake page gets `document.title` (setter sends `titleChanged`), `location.href` (sends `navigation`) and `window.open` (sends `windowOpen`, returns `null`); navigation and open replies are not awaited. `getOSProcessId()` returns 0 until Task 12. `sandbox: true` warns once and is ignored (D2). The `window.open` allow-path (a new `BrowserWindow`) is implemented but has no test (the fake UI can't load `https:`).

### Task 7: `protocol`, `session`, `shell`, `dialog`, `nativeImage`, `Notification`, `safeStorage`

**Files:**
- Create: `js/electron/{protocol.js,session.js,shell.js,dialog.js,native_image.js,notification.js,safe_storage.js}`, `src/ops/{shell.rs,native_image.rs}`, `tests/electron/{protocol,shell,image,stubs}/*`

**Interfaces:**
- Consumes: Task 2's `registerSchemes`, `protocolRequest`/`protocolResponse`, `showDialog`/`dialogResult`.
- Produces:
  - `protocol.registerSchemesAsPrivileged(list)` before `ready` (after `ready` it throws as Electron does); the list is sent with `registerSchemes` before `start`. `protocol.handle(scheme, handler)`, `unhandle`, `isProtocolHandled`. A `protocolRequest` builds a `Request` (the M2 fetch global), calls the handler, awaits the `Response`, and replies with status, headers and body bytes. A throwing or rejecting handler replies 500 and prints the error.
  - `session.defaultSession`, `session.fromPartition(name)` → a `Session` with `protocol` (the same object), `on`/`once` (`will-download` never fires, D10), `setUserAgent`/`getUserAgent`, `clearCache()` (resolves). Partitions share the default session's storage, with a one-time warning.
  - `shell.openExternal(url)` (http, https, mailto only, else rejects) and `shell.openPath(path)` (resolves `''` or the error text): Linux spawns `xdg-open` detached; Windows calls `ShellExecuteW`. `shell.showItemInFolder(path)`.
  - `dialog.showOpenDialog([win], options)` and `showSaveDialog([win], options)` → `{ canceled, filePaths }` / `{ canceled, filePath }`, through `showDialog` (the UI thread owns the parent window; Task 11 implements it with `rfd`). `dialog.showMessageBox` / `showErrorBox` print to stderr and resolve `{ response: 0 }` (not used by HML).
  - `nativeImage.createFromBuffer(buf)`, `createFromPath`, `createEmpty`, with `isEmpty()`, `getSize()`, `resize({ width, height?, quality? })` (keeps aspect ratio when one side is given), `toBitmap()` (BGRA, as Electron), `toPNG()`, `toDataURL()`. Decoding uses the `image` crate (PNG, JPEG, WebP, ICO); data that doesn't decode gives an empty image.
  - `Notification.isSupported()` → `false`; `new Notification()` works but `show()` does nothing (D10).
  - `safeStorage.isEncryptionAvailable()` → `false`; `getSelectedStorageBackend()` → `'basic_text'` on Linux; `encryptString`/`decryptString` throw `Error while encrypting the text provided to safeStorage.encryptString. Encryption is not available.` (Electron's text) (D10, M5).
- [ ] **Step 1: Write the failing tests** and generate their `.out` with Electron:
  - `protocol/handle.js`: registers a privileged `test-art` scheme, handles it with `new Response(bytes, { headers: { 'content-type': 'image/png' } })`; the page loads `<img src="test-art://x/1.png">` and prints its `naturalWidth`; a second path makes the handler throw and the page prints the image's `error` event.
  - `protocol/after-ready.js`: `registerSchemesAsPrivileged` after ready; prints the error message.
  - `image/decode.js`: decodes a 2×1 PNG fixture; prints `getSize()`, `toBitmap()` bytes, and the size after `resize({ width: 1 })`; `createFromBuffer(Buffer.from('nope')).isEmpty()` → `true`.
  - `shell/reject.js`: `openExternal('file:///etc/passwd')` rejects (`// rustron-only:` Electron would open it; Rustron refuses non-web schemes like HML's own allow-list does).
  - `stubs/safe-storage.js`, `stubs/notification.js`: print what the stubs return (`// rustron-only: D10`).
- [ ] **Step 2: Run the four areas.** Expected: FAIL.
- [ ] **Step 3: Implement.** The fake UI answers `showDialog` from a `RUSTRON_FAKE_DIALOG` env var (JSON) so dialog plumbing is testable; add `dialog/fake.js` (`// rustron-only:`) for it.
- [ ] **Step 4: Run the areas.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(electron): protocol, session, shell, dialog, nativeImage and stubs`.

> **As built.** Deviations: (1) `protocol/handle.js` loads the art with `fetch()` from the page instead of an `<img>`: the fake page has no DOM. Electron's reference output (a throwing handler makes the fetch fail) and Rustron's (500) both print `boom ok: false`. The fake page's `fetch` sends non-web schemes to the UI as `protocolRequest` and gets the `protocolResponse` back (request ids come from a process-wide counter in the fake). (2) `shell` opens with `rundll32 url.dll,FileProtocolHandler` on Windows and `explorer /select,` for `showItemInFolder`, not `ShellExecuteW`: plain `std::process`, so no `windows-sys` code that can't be compiled on this machine; Task 14 checks it on Windows. (3) `session/basic.js` is `// rustron-only` (Electron's partitions have their own `protocol`). (4) The suite runner got a `// env: KEY=VALUE` header, used by `dialog/fake.js`. (5) `protocol.handle` of an already handled scheme throws `The scheme '<s>' has been registered`; `isProtocolHandled` returns a boolean (Electron 44.8.0 does, from the reference run).

### Task 8: Single-instance lock, `second-instance` and deep links

**Files:**
- Create: `src/ops/{single_instance.rs,deep_link.rs}`, `tests/electron/instance/*`
- Modify: `js/electron/app.js`

**Interfaces:**
- Produces:
  - `app.requestSingleInstanceLock(additionalData?) -> boolean`, `hasSingleInstanceLock()`, `releaseSingleInstanceLock()`. The lock is an endpoint derived from `userData`: a Unix socket `<userData>/RustronSingleton` on Linux; a named pipe `\\.\pipe\rustron-<sha256(userData) first 16 hex>` on Windows. The first instance listens; a later instance connects, sends `{ argv, cwd, additionalData }` as JSON, waits for the ack, and gets `false`. A stale socket file (nobody listening) is removed and taken. The first instance emits `second-instance (event, argv, workingDirectory, additionalData)`.
  - `app.setAsDefaultProtocolClient(scheme[, path, args])`, `isDefaultProtocolClient`, `removeAsDefaultProtocolClient`. Windows: `HKCU\Software\Classes\<scheme>` with `URL Protocol` and `shell\open\command` = `"<exe>" [args] "%1"`, as Electron writes it. Linux: return `false` (Electron needs a desktop file; HML does its own `xdg-mime` work).
- [ ] **Step 1: Write the failing tests** and generate their `.out` with Electron where possible:
  - `instance/lock.js`: takes the lock, spawns `process.execPath` with the same app dir and an argument `nxm://test/1` (a child that calls `requestSingleInstanceLock()`, prints its result and quits), prints the `second-instance` argv's last element, then exits. `.out`: `child lock: false`, `second-instance: nxm://test/1`. (`// rustron-only:` for the fake UI if spawning `rustron-electron-test` can't mirror Electron's argv; then the Electron output is checked by hand once and recorded in the task report.)
  - `instance/stale.js` (`// rustron-only:`): creates a stale socket file at the lock path (Linux) and checks the lock is still taken.
  - `instance/protocol-client.js` (`// rustron-only:`, Windows only, skipped elsewhere): registers `rustron-test-scheme`, checks `isDefaultProtocolClient`, removes it.
- [ ] **Step 2: Run `cargo test -p rustron-electron --test electron_suite instance`.** Expected: FAIL.
- [ ] **Step 3: Implement** on Tokio (`UnixListener` / `named_pipe::ServerOptions`), ref'd until released or quit.
- [ ] **Step 4: Run the area** on Linux; Windows runs it in CI. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(electron): single-instance lock and protocol client`.

> **As built.** The lock is `src/ops/single_instance.rs` (Tokio: `UnixListener` / `named_pipe`), with JS naming the endpoint (`<userData>/RustronSingleton`, or `\\.\pipe\rustron-<sha256(userData)[:16]>`). `instanceLock` is synchronous (bind, or connect-and-send, with a stale socket file removed and retaken); `instanceAccept` is a weak async op, so the lock alone doesn't hold the process open; `app.exit()` releases it. `second-instance` carries the *second* instance's `argv`, `cwd` and `additionalData` (checked against Electron 44.8.0). Protocol-client registration (`src/ops/deep_link.rs`) uses `reg.exe` (plain `std::process`, `raw_arg` for the quoted value) instead of `windows-sys`, for the reason given under Task 7; elsewhere it returns `false`. A Rustron app is started as `rustron-host <app-dir>`, so the default command line adds the app directory. The Windows halves of both files are not compiled on this machine; CI's windows job checks them. The test runner skips `*.child.js` (second-instance helper) like `.preload.js`/`.page.js`.

### Task 9: The host launches apps: JS thread, multiprocess Servo, windows

**Files:**
- Create: `crates/rustron-host/src/{launcher.rs,engine/mod.rs,engine/servo.rs,ui/mod.rs,ui/window.rs}`, `crates/rustron-host/tests/e2e.rs`
- Modify: `crates/rustron-host/{Cargo.toml,src/main.rs,src/lib.rs,src/app_protocol.rs}`, `src/servo_window.rs` (keep `run_headless*` for M1's tests and the bench; window code moves to `ui/`)

**Interfaces:**
- Consumes: `rustron_electron::{channel, run_main_process, AppSpec, UiCommand, UiEvent}`.
- Produces:
  - CLI: `rustron-host <app-dir> [app args…]`, `rustron-host --headless <app-dir> …` (software rendering, no display; windows are offscreen), and Servo's `rustron-host --content-process <token>`, which `main` checks **first** and hands to `servo::run_content_process`. M1's `--app-dir/--url` form stays for the bench.
  - `trait WebEngine` (in `engine/mod.rs`): `create_webview(&mut self, id: u32, window: &WindowTarget, cfg: WebviewConfig)`, `load(&mut self, id, url)`, `eval(&mut self, id, script)`, `paint(&mut self, id)`, `resize(&mut self, id, size)`, `input(&mut self, id, ev)`, `edit(&mut self, id, cmd)`, `close(&mut self, id)`. `ServoEngine` implements it. Nothing outside `engine/servo.rs` names a Servo type.
  - Startup order: the JS thread runs the main script's top level; `registerSchemes` (if any) and then `start` arrive; the UI thread builds Servo with `Opts { multiprocess: true, sandbox: false, hard_fail: false, config_dir: Some(<userData>/Rustron) }`, registers `app` plus each privileged scheme as fetchable (secure if asked), and sends `ready`.
  - `loadFile(path)` (D6): `app://app/<path relative to app dir, percent-encoded>`; a path outside the app dir rejects with `ERR_FILE_NOT_FOUND`-style error text. `AppProtocol` gains `rewrite_csp(html: &str) -> String`, which adds ` app:` after each `'self'` in `<meta http-equiv="Content-Security-Policy">` contents only.
  - Windows: one winit window + one `WindowRenderingContext` (or a `SoftwareRenderingContext` in headless mode) + one Servo webview per `createWindow`. Close of the last window doesn't exit; `quit {code}` does: the UI thread closes webviews, drops Servo, joins the JS thread (whose `Runtime` drops there), and exits with the code.
  - `e2e.rs` runs listed `tests/electron` cases as `rustron-host --headless <generated app dir>` (the harness case becomes a temporary app with a `package.json` whose `main` is the case file) and compares stdout with the `.out`.

- [ ] **Step 1: Write the failing e2e tests.** List in `e2e.rs`: `pump/ready`, `app/paths`, `app/quit-order`, `window/ready-to-show-hidden`, `window/statics`, `window/title`. Add `csp/self.js` (+ page) with a fixture `index.html` carrying HML's exact CSP and a module script that prints `module ran`; it passes only if the rewrite works. Add a unit test in `tests/app_protocol.rs`: `rewrite_csp` on HML's CSP string gives `default-src 'self' app:; script-src 'self' app:; style-src 'self' app: 'unsafe-inline'; img-src 'self' app: data: hml-art: https:`, and leaves non-meta text alone.
- [ ] **Step 2: Run `nice -n 19 taskset -c 0-3 cargo test -p rustron-host --test e2e -j 4`.** Expected: FAIL.
- [ ] **Step 3: Implement the launcher, engine and window management.** Check after building that two windows of the same app run in two content processes (count `--content-process` children with `rustron-bench`'s `proc_tree`); if Servo shares one, record it and add a one-line follow-up for the Servo fork (one event loop per webview) rather than blocking.
- [ ] **Step 4: Run the e2e tests and the M1 headless tests** (`--test headless`). Expected: PASS.
- [ ] **Step 5: Commit.** `feat(host): launch Electron apps with main-process JS and multiprocess Servo`.

> **As built (Task 9).** `launcher.rs` runs main-process JS on a `main-js` thread; `ui/mod.rs` is the UI core (windows, commands, engine events) with two drivers: winit (`launcher::run_headed`) and a 10 ms loop for `--headless` (software rendering, windows are state mirrors plus a `SoftwareRenderingContext`). `engine/servo.rs` implements `WebEngine`; Servo needed the `multiprocess` and `clipboard` features added in `rustron-host/Cargo.toml`. Deviations: (1) **a page is created with its first URL.** `WebView::load` right after creating a webview is dropped by Servo (the constellation ignores it until the initial about:blank document is complete; it also made the blank document fire `did-finish-load`/first frame early). The host holds the webview until the first `loadUrl` (or 150 ms) and builds it with `.url()`. (2) `loadFile` builds its `file:` URL by hand (`node/url` needs the `querystring` built-in, which `rustron-js` lacks); the host maps `file:` URLs inside the app dir to `app://app/...` and prints an `ERR_FILE_NOT_FOUND` line for others (no `did-fail-load` event exists in the protocol yet). (3) `csp/self` and `window/app-region` run only on the host (`// host-only:` header, skipped by `electron_suite`); `<name>.rustron.out` replaces `<name>.out` in `e2e.rs` where the host knowingly differs. (4) Two windows run in two content processes (checked by counting `--content-process` children). (5) Privileged schemes are registered fetchable and secure per `secure`; `standard` has no Servo hook. (6) `backgroundColor` is not applied (no clear-colour API). (7) The user-data dir for Servo is `<config home>/<productName|name>/Rustron`. Local builds also need `CXX=~/.cache/rustron-libs/bin/g++` (Homebrew `g++-16`; Bazzite has no `g++`); `env.sh` sets it.

### Task 10: Host IPC transport, preload injection and `protocol.handle`

**Files:**
- Create: `crates/rustron-host/src/transport.rs`
- Modify: `src/engine/servo.rs`, `src/ui/mod.rs`, `tests/e2e.rs`

**Interfaces:**
- Consumes: `rustron_electron::renderer_user_script`, Task 9's engine.
- Produces:
  - `trait Transport { fn user_script(&self, cfg: &RendererConfig) -> String; fn parse_console(&self, webview: u32, message: &str) -> Option<String>; fn deliver_script(&self, nonce: &str, texts: &[String]) -> String }` with `ConsoleTransport` (D3). The nonce is 32 random hex chars per webview, made at `createWindow`.
  - Each webview gets its own `UserContentManager` with one `UserScript` (the runtime + preload). The console delegate strips IPC messages (they are never printed or sent as `consoleMessage`) and forwards the rest. Messages whose nonce doesn't match are dropped and counted.
  - Outbound `ipcSend`s are queued per webview until its user script has run (the runtime's first post is a `hello`), then sent in order; sends in the same UI turn are batched into one `evaluate_javascript`.
  - `protocolRequest`: `load_web_resource` for a privileged scheme holds the `WebResourceLoad` in a map keyed by `requestId`, sends the event, and answers on `protocolResponse`.
  - Check that user scripts run before page scripts (Servo runs them as a delayed task once `<head>` is bound, `script/dom/userscripts.rs`). `preload/runs-first` covers it with a classic `<script>` in `<head>` and a module script. If it fails, the fix goes into the Servo fork as a patch that runs user scripts when the document's global is created.
- [ ] **Step 1: Write the failing tests.** Add to `e2e.rs`: every `ipc/*` and `preload/*` case, `protocol/handle`. Add `ipc/forged.js` (`// rustron-only:`): the page calls `console.log('\u0001rustron:wrongnonce:…')` and `window.__rustronDeliver('wrong', …)`; main prints that no handler ran, and the renderer prints that no listener ran.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run all e2e tests.** Expected: PASS.
- [ ] **Step 5: Measure IPC latency for Task 15.** Add `bench/ipc/` (a tiny app: 1000 sequential `invoke` round trips of a 1 KB object, printing median and p95 ms) and run it on Rustron and Electron 44.8.0. Record both numbers in the task report.
- [ ] **Step 6: Commit.** `feat(host): IPC transport, preload injection and custom protocols`.

> **As built (Task 10).** `transport.rs` (`ConsoleTransport`) is as planned; the runtime's first post is the plain-text `hello` (also `drag`, `toggleMaximize`), which the host consumes and `web_contents.js` ignores when a UI passes it on. Outbound `ipcSend`s wait per window until `hello`, then go as one `evaluate_javascript` per turn. Forged lines (right prefix, wrong nonce) are dropped and counted. `preload/runs-first` passes with Servo's user-script timing, so no Servo patch is needed. **IPC latency** (`bench/ipc`, 1000 sequential `invoke`s of a 966 B object, after 100 warm-up): Rustron debug build, headless: median 0.890 ms, p95 1.270 ms; Rustron debug build, windowed (Wayland): median 0.870 ms, p95 1.180 ms; Electron 44.8.0 (`--ozone-platform=headless`): median 0.100 ms, p95 0.200 ms. The Rustron figures are from an unoptimised Servo build (a release build is for Task 15); D3's patch is not triggered, the numbers are for the owner. `ipc/forged` is host-only.

### Task 11: Host input, editing, frameless windows and dialogs

**Files:**
- Create: `crates/rustron-host/src/ui/{input.rs,frame.rs,dialog.rs}`, `crates/rustron-electron/js/renderer/app_region.js`
- Modify: `crates/rustron-host/Cargo.toml` (servo `clipboard` feature, `rfd`), `src/app_protocol.rs`, `src/ui/{mod.rs,window.rs}`, `src/engine/servo.rs`

**Interfaces:**
- Produces:
  - **Keyboard and IME** (the host forwards none today): winit `KeyboardInput` → Servo `InputEvent::Keyboard` (key, code, location, modifiers, repeat), `Ime` events → `InputEvent::Ime`, `ModifiersChanged` tracked; each key also becomes a `beforeInput` event with Electron's `input` shape (`type: 'keyDown'|'keyUp'`, `key`, `code`, `control`, `shift`, `alt`, `meta`, `isAutoRepeat`).
  - **Editing:** `editCommand` → `InputEvent::EditingAction(ClipboardAction::{Cut,Copy,Paste})`; `selectAll` → the Ctrl/Cmd+A key pair. Servo's `clipboard` feature (arboard) is on.
  - **Cursor and window state:** `notify_cursor_changed` → `window.set_cursor`; winit `Focused`, `Resized`, `Moved`, `Occluded` and maximize/fullscreen state → `windowState` whenever a field changes; `minWidth`/`minHeight` → `set_min_inner_size`; `backgroundColor` clears the surface before the first frame.
  - **Frameless (D8):** `AppProtocol` adds `--rustron-app-region: drag|no-drag` next to every `-webkit-app-region` / `app-region` declaration in served CSS and in `<style>` blocks (`rewrite_app_region(css: &str) -> String`). `app_region.js` (part of the renderer runtime, on in frameless windows only) listens to primary-button `mousedown` in the capture phase: if `getComputedStyle(target).getPropertyValue('--rustron-app-region').trim() === 'drag'`, it posts `drag` (single click) or `toggleMaximize` (`detail === 2`). The host answers `drag` with `window.drag_window()`. Within 6 logical px of an edge of a resizable frameless window, the host sets resize cursors and calls `drag_resize_window(direction)` on press, without passing the press to the page.
  - **Dialogs (D12):** `showDialog` runs `rfd::AsyncFileDialog` with the parent window (`set_parent`), `title`, `defaultPath`, `filters`, and `properties` `openFile`/`openDirectory`/`multiSelections`; the result comes back as `dialogResult`. The UI thread polls the future from its event loop; it never blocks.
  - **Navigation and new windows:** `request_navigation` for a top-level page-initiated navigation → `navigation` (held until `navigationReply`); programmatic `loadURL` isn't reported, as in Electron. `request_create_new` → `windowOpen` (held until `windowOpenReply`).
- [ ] **Step 1: Write the failing tests.** Unit tests in `tests/app_protocol.rs`: `rewrite_app_region` on Tailwind's output for `[-webkit-app-region:drag]` and `[-webkit-app-region:no-drag]` adds the custom property in the same rule; on CSS with no app-region it returns the input unchanged. E2e: `window/open-handler`, `window/will-navigate`, `dialog/fake` (the host honours `RUSTRON_FAKE_DIALOG` like the fake UI). Add `input/keys.js` (`// rustron-only: synthetic input`): main listens to `before-input-event`; the host's hidden `--test-input <json>` flag injects `KeyA` with Ctrl after load; the page prints the `keydown` it received, main prints the `before-input-event` input.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run all e2e tests.** Expected: PASS.
- [ ] **Step 5: Check by hand** on Linux Wayland with `tests/electron/manual/frameless/` (a frameless app with a Tailwind-like drag bar, a no-drag button, a text input and a file button): typing (including a dead key and an IME composition if available), Ctrl+C/Ctrl+V between the input and another app, dragging the bar, double-click maximize, resizing from each edge, and the open dialog with a filter. Write the results into the task report.
- [ ] **Step 6: Commit.** `feat(host): keyboard, editing, frameless windows and file dialogs`.

> **As built (Task 11).** Keyboard (key/code/location/modifiers/repeat; the W3C names come from winit's `Debug` output), IME, cursor, `windowState` diffs, `minWidth`/`minHeight`, frameless edge resizing (`ui/frame.rs`), `drag`/`toggleMaximize` posts, `rfd` dialogs polled from the loop (`RUSTRON_FAKE_DIALOG` honoured in both modes; headless without it cancels) and navigation requests are in. `app_region.js` is part of the runtime and on only when `RendererConfig.frameless` (new field). `input/keys` uses the hidden `--test-input <json>` flag (an `// host-args:` header in `e2e.rs`). Gaps: (1) **`setWindowOpenHandler` gets `details.url === ''`**: at the pinned Servo, `CreateNewWebViewRequest` carries no URL (the new context navigates afterwards), so `window/open-handler` has an `open-handler.rustron.out`; the Servo fork (Task 12) should add the URL to the request. An allowed `window.open` returns `null` to the page and main-process JS opens its own `BrowserWindow`. (2) `before-input-event` follows Electron's documented-here limitation: after the key reached the page. (3) Servo's `<select>` popups, colour pickers and context menus (`show_embedder_control`) are not shown; only input methods are. (4) The by-hand check (Step 5) needs a person: the frameless fixture is in `tests/electron/manual/frameless/` and starts and runs headed without errors; typing, copy/paste, dragging, edge resizing and the dialog are unchecked. `window/app-region` does check, headless, that the CSS rewrite reaches computed styles.

### Task 12: Servo patch fork and `render-process-gone`

**Files:**
- Create: fork `darkharasho/servo`, branch `rustron/75d20deef` (D7); `docs/servo-patches.md` (each patch, why, upstream status)
- Modify: workspace `Cargo.toml` (`[patch."https://github.com/servo/servo"]` → the fork), `Cargo.lock`, `crates/rustron-host/src/engine/servo.rs`, `tests/e2e.rs`

**Interfaces:**
- Produces:
  - Patch 1, in `components/constellation/constellation.rs`: `Request::RemoveProcess(index)` also runs `handle_panic(Some(event_loop_id), "content process exited".into(), None)` for the event loop that process hosted, unless the constellation is shutting down or closed that event loop itself. The process manager records which event loop each process hosts.
  - `notify_crashed(webview, reason, _)` → `rendererGone { webContentsId, reason: 'crashed' | 'killed', exitCode }` (`'killed'` when the reason is the exit patch's text and the exit status was a signal / `TerminateProcess`), and the host stops painting that webview until the app reloads or closes it. Servo then shows its crash page; `webContents.reload()` loads the URL again in a new process.
  - `webContents.getOSProcessId()` returns the content process pid (the fork exposes it through a `WebView::content_process_id()` accessor if needed: patch 2).
- [ ] **Step 1: Write the failing tests.** E2e `crash/kill.js` (`// rustron-only: kills the renderer`): opens a window, prints `getOSProcessId() > 0`, kills that pid (`process.kill(pid, 'SIGKILL')` on Linux; `taskkill /F /PID` on Windows through `child_process`), prints the `render-process-gone` reason, then reloads, waits for `did-finish-load`, prints `reloaded` and quits. `crash/no-orphans.js`: two windows, kill one renderer, quit; the e2e harness then checks with `proc_tree` that no `--content-process` child of the host is alive (Review Focus 5). (`process.kill` is missing from `rustron-node`, M2 README: add it here, test-first, as `tests/js/process/kill.js` in `rustron-js`.)
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Make the fork, write the patch with a Servo-style unit or WPT-free test if the constellation has a test harness for it (otherwise the e2e test is the test), wire `[patch]`, implement the host side.** Rebuild Servo once (`nice -n 19 taskset -c 0-3 cargo build -p rustron-host --release -j 4`).
- [ ] **Step 4: Run all e2e tests and M1's headless tests.** Expected: PASS.
- [ ] **Step 5: Commit** (fork first, then this repo). `feat(host): render-process-gone through a patched Servo`.

### Task 13: Linux X11 and XWayland

**Files:**
- Modify: whatever the root cause needs (`crates/rustron-host/src/ui/window.rs`, or a patch in the Servo fork for `surfman`), `docs/servo-patches.md` if patched

- [ ] **Step 1: Reproduce.** Run `rustron-host tests/electron/manual/frameless` with `WAYLAND_DISPLAY= DISPLAY=:0` (XWayland) and capture the panic (`surfman` `egl/surface.rs:173`, M1 Linux results) with `RUST_BACKTRACE=1`.
- [ ] **Step 2: Find the cause** with `superpowers:systematic-debugging` (start from how the X11 window handle reaches `WindowRenderingContext::new`, and whether surfman's EGL path is chosen on X11 where GLX/EGL-X11 differs). Write the cause into the task report before fixing.
- [ ] **Step 3: Fix it**, in the host if possible, otherwise as the next fork patch.
- [ ] **Step 4: Check by hand** on X11 (XWayland) and native Wayland with the manual frameless app: the window paints, resizes, drags, and closes cleanly. Run the e2e suite again. If the Steam Deck is at hand, run in Gaming Mode once; otherwise note it for M7.
- [ ] **Step 5: Commit.** `fix(host): run under X11 and XWayland`.

### Task 14: Windows checkpoint

**Files:**
- Modify: `.github/workflows/ci.yml` (Windows job runs `cargo test -p rustron-electron` and the host `e2e` test; the zip keeps ANGLE's DLLs beside `rustron-host.exe`), any Windows fixes (each test-first)

- [ ] **Step 1: Push and read the Windows CI run.** Expected: the `rustron-electron` suite and `e2e` pass on `windows-latest` (headless rendering), including `instance/*` (named pipe, registry) and `crash/*` (`taskkill`).
- [ ] **Step 2: Fix failures test-first** (`fix(host|electron): <what>` each).
- [ ] **Step 3: Check a zip install by hand on the Windows machine (r3x).** Unzip the CI artifact into a fresh folder with no Rust toolchain on PATH, run `rustron-host.exe <app>` on the manual frameless app: the window paints, two windows show two `rustron-host.exe --content-process` children in Task Manager, keyboard/drag/resize/dialog work, and killing a child gives `render-process-gone`. Record the results.
- [ ] **Step 4: Commit.** `ci: M3 tests on Windows`.

### Task 15: HML's real build on Rustron (the exit test)

**Files:**
- Create: `docs/results/2026-12-m3-hml.md`
- Modify: `README.md` (a "Running an Electron app" section and the gaps list), whatever the failures point to (each fix test-first in the owning crate)

- [ ] **Step 1: Build HML.** In `~/Documents/GitHub/hml` at 634a969 or later: `npx electron-vite build` (the committed `out/` is older than the source). Don't commit or change anything in HML.
- [ ] **Step 2: Run it.** `nice -n 19 target/release/rustron-host ~/Documents/GitHub/hml`. Record stderr. Every failure becomes a reduced `tests/electron` case first, then a fix, then a commit.
- [ ] **Step 3: Work through the checklist by hand,** on Linux Wayland, Linux X11, and Windows (r3x), and fill the table in the results doc (pass / fail / gap):
  - The window appears (Review Focus 1), titlebar buttons minimize, maximize/restore (icon follows), close; drag and double-click on the titlebar.
  - The game grid loads with covers (`hml-art://`), search by typing filters it, scrolling is smooth.
  - Open a game; create, rename, duplicate and delete a profile.
  - Install a mod from a file through the open dialog; enable/disable it; uninstall it.
  - Browse Thunderstore and install a mod with its dependencies; check for updates.
  - Settings persist across a restart (`userData`), and the theme accent survives a reload (localStorage).
  - A read-only `hml --cli` command (from HML's CLI help) against the running instance works (HML's CLI socket), and a second launch with an `nxm://` argument focuses the first window and hands over the link (`second-instance`).
  - Launch a game from HML and see the launch watch stop when the game exits.
  - Known gaps, checked to fail the documented way: GitHub token storage (D10 `safeStorage` message), drag-and-drop install, update notifications, Nexus manual downloads.
- [ ] **Step 4: Measure.** Re-run the M1 bench rows (launch, scroll, typing, memory) with HML's real build on Rustron vs Electron 44.8.0, and add Task 10's IPC latency (Rustron vs Electron median and p95). These are informational for M3; regressions against M1's numbers are listed for M4/M7.
- [ ] **Step 5: Write `docs/results/2026-12-m3-hml.md`**: versions (HML, Rustron, Servo fork commit, OS), the checklist table per platform, the gaps (D10) and differences (D5 isolation, D6 `app:` URLs, `before-input-event` not cancellable), the measurements, and follow-ups by milestone. Update the README. Grep both for the real name; commit `docs: M3 HML results`.
- [ ] **Step 6: Merge and release.** Push, wait for green CI on both OSes, merge to `main`, tag `v0.3.0-m3`. The signed Windows zip's verify step lists the same files as before.
