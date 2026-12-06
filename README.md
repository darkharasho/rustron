# Rustron

Rustron is a drop-in replacement for Electron with a Rust host and the Servo web engine. See the [design spec](docs/superpowers/specs/2026-11-08-rustron-design.md). Status: pre-alpha.

## rustron-node

`rustron-node` runs Node-style JavaScript on SpiderMonkey (the engine Servo uses) with a Tokio event
loop. It is the main-process runtime that Rustron embeds, built as a standalone CLI (crate
`crates/rustron-js`) so it can be tested on its own. It ships no V8, Node or Deno.

```sh
nice -n 19 cargo build --release -p rustron-js -j 4
target/release/rustron-node app.js [args...]   # or app.mjs
target/release/rustron-node -e "console.log(process.version)"
```

It follows Node v24.22.3 (`process.version` is `v24.22.3`; `rustron-node --version` prints
`v24.22.3-rustron.0`), on Linux and Windows:

- Modules: CommonJS and ES modules, `require` of ES modules, package.json `exports` and `"type"`.
- Built-ins: `path`, `url`, `events`, `util`, `assert`, `buffer`, `string_decoder`, `querystring`,
  `fs` and `fs/promises`, `os`, `crypto` (hashes, HMAC, random), `zlib` (whole-buffer deflate,
  gzip and their inverses), `child_process`, `stream`, `net` (TCP, Unix sockets, Windows named
  pipes) and the `http` server.
- Globals: timers, `process`, `Buffer`, `fetch` with `Headers`/`Request`/`Response`, web streams,
  `URL`, `TextEncoder`/`TextDecoder`, `AbortController`, `EventTarget`, `structuredClone`.

Not yet: Node-API addons, `worker_threads`, the `http` client (use `fetch`), `https`/`tls`, `dns`,
zlib streams, brotli and zstd, fs streams and watchers, and Node's command-line options. Also
missing: streaming `http` responses (`res.write` is buffered and sent at `res.end()`),
`req.socket` (it is `null`), `net.Socket#setTimeout`, `process.kill` and `process.stdin`.

How close it is to Node is measured two ways:

- **HML's main-process tests** pass as they do on Node:
  [docs/results/2026-12-m2-hml-tests.md](docs/results/2026-12-m2-hml-tests.md).
- **Node's own tests**: a subset of Node's `test/parallel` runs in CI on both platforms
  (`node tests/node-parallel/run.mjs --runtime target/release/rustron-node`); what is in and why
  the rest is out is in
  [docs/results/2026-12-m2-conformance.md](docs/results/2026-12-m2-conformance.md).
