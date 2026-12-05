// Evaluated as a function expression and called by the engine with:
//   ops     - the ops, `ops.<name>(...args)` (async ones return a Promise), plus the engine
//             primitives `ops.compileFunction(source, filename, params)` and the module ones
//             (src/engine/modules.rs);
//   sources - every embedded file under js/, keyed by path (`internal/console.js`).
// It returns the hooks the runtime calls:
//   runMain({ kind, filename, source, cwd, windows })
//                                            - runs the main script (`kind` 'file') or `-e` code
//                                              (`kind` 'eval') and returns the exit code;
//                                              `windows` says whether paths are Windows paths;
//   runTimer(id), runImmediate(id)           - called by the event loop (internal/timers.js);
//   importModule(specifier, referrer),
//   importMeta(module, meta)                 - the module hooks (internal/loader.js).
// Uncaught exceptions propagate to the engine, which prints them and exits 1.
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

  Object.defineProperty(globalThis, 'console', {
    value: internalRequire('internal/console'),
    writable: true,
    configurable: true,
    enumerable: false,
  });

  // Writable, enumerable and configurable, as in Node, so fake-timer libraries can replace them.
  const timers = internalRequire('internal/timers');
  for (const [name, value] of Object.entries(timers.globals)) {
    Object.defineProperty(globalThis, name, { value, writable: true, enumerable: true, configurable: true });
  }

  const loader = internalRequire('internal/loader');

  function runMain({ kind, filename, source, cwd, windows }) {
    loader.init({ sources, internalRequire, cwd, windows });
    if (kind === 'eval') {
      loader.runEval(source);
    } else {
      loader.runMain(filename);
    }
    timers.runNextTicks();
    return 0;
  }

  return {
    runMain,
    runTimer: timers.runTimer,
    runImmediate: timers.runImmediate,
    importModule: loader.importModule,
    importMeta: loader.importMeta,
  };
});
