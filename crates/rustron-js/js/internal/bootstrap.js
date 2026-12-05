// Evaluated as a function expression and called by the engine with:
//   ops     - the sync ops, `ops.<name>(...args)`, plus the engine primitive
//             `ops.compileFunction(source, filename, params)`;
//   sources - every embedded file under js/, keyed by path (`internal/console.js`).
// It returns `runMain({ kind, filename, source })`, which runs the main script and returns the
// exit code. Uncaught exceptions propagate to the engine, which prints them and exits 1.
(function bootstrap(ops, sources) {
  'use strict';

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
    fn.call(module.exports, module.exports, internalRequire, module, { ops });
    return module.exports;
  }

  Object.defineProperty(globalThis, 'console', {
    value: internalRequire('internal/console'),
    writable: true,
    configurable: true,
    enumerable: false,
  });

  function dirname(filename) {
    const i = Math.max(filename.lastIndexOf('/'), filename.lastIndexOf('\\'));
    if (i < 0) return '.';
    // Keep the root: `/` or `C:\`.
    if (i === 0 || (i === 2 && filename[1] === ':')) return filename.slice(0, i + 1);
    return filename.slice(0, i);
  }

  return function runMain({ kind, filename, source }) {
    if (kind === 'eval') {
      ops.compileFunction(source, filename, []).call(globalThis);
      return 0;
    }
    // A CommonJS-style wrapper; `require` arrives with the module loader.
    const module = { exports: {}, filename };
    const body = source.startsWith('#!') ? source.replace(/^#!.*/, '') : source;
    const fn = ops.compileFunction(body, filename, ['exports', 'module', '__filename', '__dirname']);
    fn.call(module.exports, module.exports, module, filename, dirname(filename));
    return 0;
  };
});
