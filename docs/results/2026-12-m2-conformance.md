# M2 conformance: Node's own tests on rustron-node

A subset of Node v24.22.3's `test/parallel`, vendored in `tests/node-parallel/` and run on
`rustron-node` by `tests/node-parallel/run.mjs`. CI runs it on Linux and Windows after
`cargo test -p rustron-js`. It complements the M2 exit test,
[HML's main-process tests](2026-12-m2-hml-tests.md), which pass as they do on Node.

## What is run

- **Candidates.** The `test/parallel` files of Node `v24.22.3` matching `test-path-*`, `test-url-*`,
  `test-event-emitter-*`, `test-util-format*`, `test-util-promisify*`, `test-buffer-*`, `test-fs-*`,
  `test-crypto-hash*`, `test-crypto-random*`, `test-crypto-hmac*`, `test-child-process-spawn*`,
  `test-child-process-exec-file*`, `test-zlib-*`, `test-net-*`, `test-http-server*`, `test-timers-*`
  and `test-process-*`: 967 files. Two readings of the patterns:
  - `test-child-process-exec-file*` matches nothing in v24.22.3; Node names these
    `test-child-process-execfile*` (and one `execFile`), so those 4 files are the candidates.
  - `test-path.js` (the main path test) is counted with `test-path-*`.
- **`common/`.** Rustron's own small `test/common`: `mustCall`, `mustCallAtLeast`, `mustNotCall`,
  `mustSucceed`, `expectsError`, `isWindows`, `isLinux`, `tmpdir.path`, `tmpdir.refresh()` and
  `fixtures.path()`. Reading any other helper throws `rustron common shim: missing helper <name>`,
  so a test that needs more fails and is excluded (`common: <helper>`), never shimmed.
- **Sorting.** Every candidate is in `list.txt` (it passes) or in `excluded.txt` with a one-line
  reason. Only the listed files, the 6 fixtures they read and Node's `LICENSE` are vendored.
- **Running.** `run.mjs` runs each listed file as `<runtime> parallel/<file>` from
  `tests/node-parallel/`, 4 at a time, each with its own temp dir (`TEST_SERIAL_ID`), and passes a
  file if it exits 0 within 60 s. A test's `// Flags:` line is not passed on (rustron-node takes no
  Node options).

```sh
nice -n 19 cargo build --release -p rustron-js -j 4
node tests/node-parallel/run.mjs --runtime target/release/rustron-node
# every vendored file in parallel/, with a guess at why each failure failed:
node tests/node-parallel/run.mjs --runtime target/release/rustron-node --all-candidates
```

## Results

217 files listed; all pass on Linux and Windows.

| Built-in | Listed | Candidates | Bar | Bar met |
| --- | ---: | ---: | ---: | --- |
| path | 13 | 17 | 20 | no (see below) |
| url | 5 | 15 | 5 | yes |
| events | 25 | 26 | 20 | yes |
| util | 0 | 3 | 5 | no (see below) |
| buffer | 35 | 69 | 20 | yes |
| fs | 32 | 371 | 20 | yes |
| crypto | 0 | 9 | 5 | no (see below) |
| child_process | 7 | 24 | 5 | yes |
| zlib | 5 | 65 | 5 | yes |
| net | 44 | 160 | 5 | yes |
| http (server) | 1 | 53 | 5 | no (see below) |
| timers | 30 | 58 | 20 | yes |
| process | 20 | 97 | 5 | yes |

| | Linux | Windows |
| --- | --- | --- |
| Where | local, Bazzite (Fedora 45), Linux 7.3.5, x86_64 | CI `windows-latest` (run 47586109534); also a Windows 11 machine, `rustron-node.exe` from CI run 47585037204 |
| rustron-node | `m2-main-js` 44053d2 (Windows 11 machine: 3a71139, same runtime sources), release build | the same commit, CI release build |
| `run.mjs` | 217 passed, 0 failed | 217 passed, 0 failed (CI and the Windows 11 machine) |
| Repeat runs | 3 runs at 8 jobs + 1 pinned to one CPU (`taskset -c 0`), all 217 passed 3 runs + 1 pinned to one CPU (`start /affinity 1`) on the Windows 11 machine, all 217 passed |

On Linux, `node run.mjs --runtime node` (Node v24.22.3) passes 215 of the 217: the other two,
`test-buffer-zero-fill-cli.js` and `test-process-emitwarning.js`, need their `// Flags:`
(`--zero-fill-buffers`, `--no-warnings`) under Node; rustron-node passes them without.

### The four bars that are not met

None of them can be met by fixing Rustron within M2's scope and the brief's `common/`:

- **path (20):** the patterns give only 17 candidates. Of the 4 not listed, `test-path-dirname.js`
  expects to sit in a directory named `test/parallel`, `test-path-parse-format.js` needs
  `common.invalidArgTypeHelper`, `test-path-win32-normalize-device-names.js` needs `common.skip`,
  and `test-path-glob.js` needs `path.matchesGlob` (not in M2). Node itself passes 14 with this
  `common/`.
- **util (5):** only 3 candidates (`test-util-format.js`, `test-util-promisify.js`,
  `test-util-promisify-custom-names.mjs`). The second needs `--expose-internals`, the third
  `common/index.mjs`; `test-util-format.js` is a known bug (below).
- **crypto (5):** 9 candidates, and every one needs `common.hasCrypto`, `common/crypto` or another
  missing helper. Node passes none of them with this `common/`.
- **http (5):** 53 `test-http-server*` candidates, but 16 use the http client (`http.get`,
  `http.request`), which is not in M2, and most others need helpers (`platformTimeout`) or
  server internals M2 leaves out (`req.socket`, `'clientError'`, the timeouts).

How far a bigger `common/` would go (not committed; measured once on Linux): adding `hasCrypto`,
`hasIntl`, the `is<OS>` flags, `platformTimeout`, `skip`, `invalidArgTypeHelper`,
`mustNotMutateObjectDeep`, `tmpdir.resolve`, `fixtures.readSync` and `common/index.mjs` takes the
passing candidates from 222 to 257 on Rustron (682 on Node), but path stays at 14, util and crypto
at 0 and http at 2.

## Why the other 750 are excluded

| Reason | Files |
| --- | ---: |
| `common: <helper>` (a helper or `common/` module the shim doesn't have) | 415 |
| `out of scope: <api>` (an API M2 doesn't provide) | 254 |
| `internals` (`--expose-internals` or `internalBinding`) | 65 |
| `bug: <what>` (known Rustron bugs, below) | 6 |
| `engine: <what>` (V8-specific behaviour) | 4 |
| `layout: <what>` (needs Node's source tree) | 3 |
| `platform: <what>` (cannot pass on Windows) | 3 |

The `engine`, `layout` and `platform` reasons are not among the brief's three; each is a test
that cannot pass on any runtime but V8-based Node from Node's own checkout:

- `engine`: `test-buffer-constants.js` (V8's `Invalid string length` message),
  `test-buffer-sharedarraybuffer.js` (no `SharedArrayBuffer` in Rustron's realm),
  `test-fs-readdir-stack-overflow.js` (SpiderMonkey's stack overflow is an `InternalError`),
  `test-process-exit-code-validation.js` (V8's message for deleting a non-configurable property).
- `layout`: `test-path-dirname.js`, `test-fs-realpath-native.js`, `test-process-versions.js`.
- `platform`: `test-child-process-spawn-event.js` and `test-child-process-execfile-maxbuf.js`
  run `echo`, which Windows has only inside `cmd.exe`; Node fails them on Windows too.
  `test-net-error-twice.js` passes on Linux, but on Windows the server side reads the client's
  FIN (an `'end'`) before the RST that Node's libuv reports as `read ECONNRESET`, and the test
  expects exactly one `'error'`. Both are valid TCP outcomes; Node gets the RST every time there,
  rustron-node the FIN (CI run 47585037204, and 3 runs each on a Windows 11 machine).

Most common missing helpers: `common/index.mjs` (103, every ES-module test), `tmpdir.resolve` (87),
`platformTimeout` (28), `isIBMi` (23), `invalidArgTypeHelper` (18), `expectWarning` (18), `skip`
(16, plus 2 that skip only on Windows), `hasCrypto` (10), `isAIX` (10), `localhostIPv4` (10).

Most common out-of-scope APIs: zlib streams (26), fs streams (16, plus the 4 `writeFile`/`appendFile`
tests that pass a stream as data), the http client (16), `worker_threads` (15), `node:test` (10),
`cluster` (6), `socket.setTimeout` (6), `socket.resetAndDestroy` (6),
`process.getActiveResourcesInfo` (6), brotli (6) and zstd (4). `excluded.txt` names the API for
every file.

## Bugs found and fixed

Each fix has a `crates/rustron-js/tests/js` case whose expected output came from Node v24.22.3; it
failed before the fix and passes after (`cargo test -p rustron-js --test js_suite <area>`).

| Fix | Test | Node tests it unblocked |
| --- | --- | --- |
| `pathToFileURL` throws `ERR_INVALID_URL` for a UNC host name with a forbidden character | `std/url-unc-host.js` | `test-url-pathtofileurl.js` |
| `zlib.codes`, read-only `zlib.constants`, `maxOutputLength` and `buffer.kMaxLength` (`ERR_BUFFER_TOO_LARGE`) | `sys/zlib-limits.js` | `test-zlib-const.js`, `test-zlib-kmaxlength-rangeerror.js` |
| `zlib.unzip` and `unzipSync` | `sys/zlib-unzip.js` | `test-zlib-from-string.js` |
| `net.Socket`, `net.Server` and `http.Server` work without `new`; servers check `options` | `net/callable-ctors.js` | `test-net-binary.js`, `test-net-server-try-ports.js`, `test-net-server-options.js` |
| `server.listen(callback)` takes a random port | `net/listen-callback-only.js` | `test-net-end-destroyed.js`, `test-net-remote-address.js` and others |
| A write after the other side ended fails with `EPIPE` | `net/write-after-fin.js` | `test-net-write-after-end-nt.js`, `test-net-socket-no-halfopen-enforcer.js` |
| Timers: duration warnings, whole-millisecond delays, `ref`/`unref` on a foreign `this`, callbacks with their own `apply` | `loop/timer-edge.js` | 8 `test-timers-*` files |
| `child_process` converts non-string arguments with `String()` | `child_process/non-string-args.js` | 2 `test-child-process-*` files |
| fs callbacks for calls without a result get only `err` | `fs/callback-args.js` | `test-fs-close.js` |
| `readFile`/`writeFile`/`appendFile` on a path reject when the signal aborts mid-call | `fs/abort-signal.js` | (Node's tests also pass streams as data, out of scope) |
| `fs.read`/`readSync` check `buffer`, `length` and `position` as Node does | `fs/read-args.js` | `test-fs-read-type.js` |
| **A host name that doesn't resolve panicked** (`net.connect` and `fetch`); now `ENOTFOUND` | `net/dns-error.js`, unit test `known_covers_the_codes_ops_raise` | (the Node tests also need the `'lookup'` event) |
| Windows: `readdir` of a file is `ENOTDIR` | `fs/readdir-file.js` | `test-fs-readdir.js` on Windows |
| Windows: symlinks to targets longer than `MAX_PATH` | `fs/symlink-longpath.js` | `test-fs-symlink-longpath.js` on Windows |
| A write queued before connect fails with `ERR_SOCKET_CLOSED_BEFORE_CONNECTION` if the socket is destroyed; `options.path` must be a string | `net/connect-edge.js` | 2 `test-net-*` files |
| Closing a server is one more loop turn, so `'beforeExit'` comes again | `net/before-exit-close.js` | `test-process-beforeexit.js` |
| A closed `net.Socket` can `connect()` again | `net/reconnect.js` | `test-net-reconnect.js` |
| Buffer number `read*`/`write*` (Node's code), `alloc`, `compare`, `equals` and `copy` check arguments as Node does | `globals/buffer-checks.js` | 13 `test-buffer-*` files |

HML's tests still pass after the fixes: 1139 passed, 0 failed on Linux (`tools/hml-tests`).

## Known bugs, not fixed

Listed in `excluded.txt` as `bug:`:

- `Buffer()` called as a function (deprecated, DEP0005) keeps the buffer package's checks:
  `test-buffer-new.js`, `test-buffer-no-negative-allocation.js`, `test-buffer-over-max-length.js`.
- `Buffer.from` and `Buffer()` keep the package's checks for ArrayBuffer arguments (an object
  that only looks like an ArrayBuffer, an offset or length past its end):
  `test-buffer-arraybuffer.js`.
- A paused client socket keeps the process alive; a paused libuv handle doesn't:
  `test-net-connect-paused-connection.js`.
- `util.inspect` differs from Node in edge cases (the constructor name of a null-prototype
  object, `showHidden` on functions): `test-util-format.js`.
