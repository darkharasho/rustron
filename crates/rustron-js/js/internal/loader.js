'use strict';

// Node 24's module loader: CommonJS `require`, ES modules, and the built-ins under js/node/.
// Resolution is in internal/modules/resolve.js, CommonJS in internal/modules/cjs.js and ES modules
// in internal/modules/esm.js; this file holds the built-ins and the entry points.
//
// Exports:
//   resolve(specifier, parentPath, mode)  - { kind: 'builtin' | 'cjs' | 'esm' | 'json', path };
//                                           mode is 'require' or 'import'
//   requireBuiltin(name)                  - the exports of js/node/<file>
//   registerBuiltin(name, file)           - adds a built-in (file is relative to js/)
//   builtinName(specifier), isBuiltin(name), builtinModules()
//   Module                                - the CommonJS module class (`require('module')`)
//   init(options)                         - { sources, internalRequire, cwd, windows }
//   runMain(filename), runEval(source)    - the entry points
//   importModule, importMeta              - the engine's module hooks (src/engine/modules.rs)
//
// A built-in is CommonJS, `(exports, require, module, internal)` with `internal` being
// `{ ops, errors, primordials }`, and is listed in BUILTINS. Its `require` reaches other built-ins
// and `internal/*` modules.

const { ops, primordials } = internal;
const { ObjectKeys, ObjectPrototypeHasOwnProperty } = primordials;

// Set before the modules below load, as they require this one back.
Object.assign(module.exports, {
  init,
  resolve: (specifier, parentPath, mode) => resolution.resolve(specifier, parentPath, mode),
  requireBuiltin,
  registerBuiltin,
  builtinName,
  isBuiltin,
  builtinModules,
  runMain,
  runEval,
  importModule: (specifier, referrer, dynamic) => esm.importModule(specifier, referrer, dynamic),
  importMeta: (record, meta) => esm.importMeta(record, meta),
});

const resolution = require('internal/modules/resolve');
const cjs = require('internal/modules/cjs');
const esm = require('internal/modules/esm');

module.exports.Module = cjs.Module;

const { codedError } = resolution;

// name -> file under js/. Every name is found with or without `node:`, except PREFIX_ONLY ones.
const BUILTINS = {
  module: 'node/module.js',
};
// Built-ins that need the `node:` prefix, as in Node.
const PREFIX_ONLY = new Set(['sea', 'sqlite', 'test', 'test/reporters']);

let sources;
let internalRequire;

// Called once by the bootstrap, before anything loads.
function init(options) {
  sources = options.sources;
  internalRequire = options.internalRequire;
  resolution.configure(options);
}

// The built-in a specifier names, or null.
function builtinName(specifier) {
  if (specifier.startsWith('node:')) {
    const name = specifier.slice(5);
    return ObjectPrototypeHasOwnProperty(BUILTINS, name) ? name : null;
  }
  return ObjectPrototypeHasOwnProperty(BUILTINS, specifier) && !PREFIX_ONLY.has(specifier) ? specifier : null;
}

const builtinCache = new Map();

function registerBuiltin(name, file) {
  BUILTINS[name] = file;
}

function builtinRequire(id) {
  if (id.startsWith('internal/')) return internalRequire(id);
  const name = builtinName(id);
  if (name === null) throw codedError(Error, 'ERR_UNKNOWN_BUILTIN_MODULE', `No such built-in module: ${id}`);
  return requireBuiltin(name);
}

function requireBuiltin(name) {
  const cached = builtinCache.get(name);
  if (cached) return cached.exports;
  const file = BUILTINS[name];
  const source = file === undefined ? undefined : sources[file];
  if (typeof source !== 'string') throw codedError(Error, 'ERR_UNKNOWN_BUILTIN_MODULE', `No such built-in module: ${name}`);
  const module = { id: name, exports: {}, loaded: false };
  builtinCache.set(name, module);
  try {
    const fn = ops.compileFunction(source, `node:${name}`, ['exports', 'require', 'module', 'internal']);
    fn.call(module.exports, module.exports, builtinRequire, module, internal);
  } catch (err) {
    builtinCache.delete(name);
    throw err;
  }
  module.loaded = true;
  return module.exports;
}

function builtinModules() {
  return ObjectKeys(BUILTINS)
    .filter((name) => !name.startsWith('_') && !PREFIX_ONLY.has(name))
    .sort();
}

function isBuiltin(name) {
  return typeof name === 'string' && builtinName(name) !== null;
}

// Runs the main script: `.mjs`, or `.js` under `"type": "module"`, as ESM; anything else as
// CommonJS. Throws what it throws; an ESM main's rejected evaluation is an unhandled rejection.
function runMain(filename) {
  let resolved;
  try {
    resolved = resolution.resolve(filename, null, 'require');
  } catch (err) {
    if (err.code === 'MODULE_NOT_FOUND') err.requireStack = [];
    throw err;
  }
  const { kind, path } = resolved;
  if (kind === 'esm') esm.runMain(path);
  else cjs.runMain(path, kind);
}

// `-e <code>`: CommonJS-style, with require() relative to the working directory.
function runEval(source) {
  cjs.runEval(source);
}
