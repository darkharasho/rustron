// Evaluated as a function expression and called by the engine with:
//   ops     - the ops, `ops.<name>(...args)` (async ones return a Promise), plus the engine
//             primitives `ops.compileFunction(source, filename, params)` and the module ones
//             (src/engine/modules.rs);
//   sources - every embedded file under js/, keyed by path (`internal/console.js`).
// It returns the hooks the runtime calls:
//   runMain({ kind, filename, source, cwd, windows })
//                                            - runs the main script (`kind` 'file') or `-e` code
//                                              (`kind` 'eval'); `windows` says whether paths are
//                                              Windows paths;
//   runTimer(id), runImmediate(id)           - called by the event loop (internal/timers.js);
//   processTicksAndRejections()              - the checkpoint after each of those;
//   emitBeforeExit(), emitExit()             - when the loop is empty; emitExit returns the exit
//                                              code (internal/process.js);
//   onUncaughtException(error)               - an exception a hook threw (internal/process.js);
//   importModule(specifier, referrer),
//   importMeta(module, meta)                 - the module hooks (internal/loader.js).
(function bootstrap(ops, sources) {
  'use strict';

  const uncurryThis = (fn) => (thisArg, ...args) => Reflect.apply(fn, thisArg, args);

  // Built-ins captured before user code can replace them.
  const primordials = Object.freeze({
    ObjectKeys: Object.keys,
    ObjectPrototypeHasOwnProperty: uncurryThis(Object.prototype.hasOwnProperty),
    JSONParse: JSON.parse,
    JSONStringify: JSON.stringify,
    // SpiderMonkey's (non-standard) internal error class.
    InternalError: globalThis.InternalError,
  });

  // What internal modules and built-ins get as `internal`.
  const internal = { ops, errors: undefined, primordials };

  const cache = new Map();

  // Internal modules are CommonJS-shaped: (exports, require, module, internal).
  function internalRequire(id) {
    const cached = cache.get(id);
    if (cached) return cached.exports;
    const source = sources[`${id}.js`];
    if (typeof source !== 'string') throw new Error(`No such built-in module: ${id}`);
    const module = { id, exports: {} };
    cache.set(id, module);
    const fn = ops.compileFunction(source, `node:${id}`, ['exports', 'require', 'module', 'internal']);
    fn.call(module.exports, module.exports, internalRequire, module, internal);
    return module.exports;
  }

  internal.errors = internalRequire('internal/errors');

  // The globals, with Node's property attributes.
  function defineValue(name, value, enumerable) {
    Object.defineProperty(globalThis, name, { value, writable: true, enumerable, configurable: true });
  }
  // An accessor whose setter replaces it with a plain value, as Node's `process` and `Buffer`.
  function defineAccessor(name, get, enumerable) {
    Object.defineProperty(globalThis, name, {
      get,
      set(value) {
        Object.defineProperty(globalThis, name, { value, writable: true, enumerable, configurable: true });
      },
      enumerable,
      configurable: true,
    });
  }

  defineValue('console', internalRequire('internal/console').console, false);

  // Writable, enumerable and configurable, as in Node, so fake-timer libraries can replace them.
  const timers = internalRequire('internal/timers');
  for (const [name, value] of Object.entries(timers.globals)) defineValue(name, value, true);

  const proc = internalRequire('internal/process');
  defineAccessor('process', () => proc.process, false);

  const loader = internalRequire('internal/loader');
  // Loaded on first use: built-ins need the loader initialised by runMain.
  defineAccessor('Buffer', () => loader.requireBuiltin('buffer').Buffer, false);

  const web = {
    text: internalRequire('internal/web/text'),
    url: internalRequire('internal/web/url'),
    events: internalRequire('internal/web/event_target'),
    abort: internalRequire('internal/web/abort'),
    base64: internalRequire('internal/web/base64'),
  };
  defineValue('TextEncoder', web.text.TextEncoder, false);
  defineValue('TextDecoder', web.text.TextDecoder, false);
  defineValue('URL', web.url.URL, false);
  defineValue('URLSearchParams', web.url.URLSearchParams, false);
  defineValue('Event', web.events.Event, false);
  defineValue('EventTarget', web.events.EventTarget, false);
  defineValue('AbortController', web.abort.AbortController, false);
  defineValue('AbortSignal', web.abort.AbortSignal, false);
  defineValue('DOMException', internalRequire('internal/web/dom_exception').DOMException, false);
  defineValue('atob', web.base64.atob, true);
  defineValue('btoa', web.base64.btoa, true);
  defineValue('structuredClone', internalRequire('internal/web/structured_clone').structuredClone, true);
  const { performance } = internalRequire('internal/web/performance');
  defineAccessor('performance', () => performance, true);
  const { crypto } = internalRequire('internal/web/crypto');
  Object.defineProperty(globalThis, 'crypto', { get: () => crypto, enumerable: true, configurable: true });

  function runMain({ kind, filename, source, cwd, windows }) {
    loader.init({ sources, internalRequire, cwd, windows });
    if (kind === 'eval') {
      loader.runEval(source);
    } else {
      proc.setMainFilename(filename);
      loader.runMain(filename);
    }
  }

  return {
    runMain,
    runTimer: timers.runTimer,
    runImmediate: timers.runImmediate,
    processTicksAndRejections: proc.processTicksAndRejections,
    emitBeforeExit: proc.emitBeforeExit,
    emitExit: () => proc.emitExit(loader.unsettledMain()),
    onUncaughtException: (error) => proc.triggerUncaughtException(error, false),
    importModule: loader.importModule,
    importMeta: loader.importMeta,
  };
});
