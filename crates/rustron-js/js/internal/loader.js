'use strict';

// Node 24's module loader: CommonJS `require`, ES modules, and the built-ins under js/node/.
//
// Exports:
//   resolve(specifier, parentPath, mode)  - { kind: 'builtin' | 'cjs' | 'esm' | 'json', path };
//                                           mode is 'require' or 'import'
//   requireBuiltin(name)                  - the exports of js/node/<file>
//   registerBuiltin(name, file)           - adds a built-in (file is relative to js/)
//   Module                                - the CommonJS module class (`require('module')`)
//   runMain(filename), runEval(source)    - the entry points
//   importModule, importMeta              - the engine's module hooks (src/engine/modules.rs)
//
// A built-in is CommonJS, `(exports, require, module, internal)` with `internal` being
// `{ ops, errors, primordials }`, and is listed in BUILTINS. Its `require` reaches other built-ins
// and `internal/*` modules.
//
// ES modules are compiled by the engine. ESM importing CommonJS (or JSON, or a built-in) gets a
// facade: a small generated module whose default export is `module.exports` and whose named
// exports are the own enumerable identifier keys of the exports when it is first imported, plus
// 'module.exports' as in Node.

const { ops, errors, primordials } = internal;
const { fromOpError } = errors;
const { ObjectKeys, ObjectPrototypeHasOwnProperty, JSONParse, JSONStringify } = primordials;

// name -> file under js/. Every name is found with or without `node:`, except PREFIX_ONLY ones.
const BUILTINS = {
  module: 'node/module.js',
};
// Built-ins that need the `node:` prefix, as in Node.
const PREFIX_ONLY = new Set(['sea', 'sqlite', 'test', 'test/reporters']);

let sources;
let internalRequire;
let cwd;
let windows;
let sep;

// Called once by the bootstrap.
function init(options) {
  sources = options.sources;
  internalRequire = options.internalRequire;
  cwd = options.cwd;
  windows = /^[A-Za-z]:[\\/]|^\\\\/.test(cwd);
  sep = windows ? '\\' : '/';
}

function codedError(Ctor, code, message) {
  const err = new Ctor(message);
  err.code = code;
  return err;
}

// --- paths (both separators on Windows) ---------------------------------------------------------

function isSep(ch) {
  return ch === '/' || (windows && ch === '\\');
}

// The root of an absolute path (`/`, `C:\`, `\\server\share\`), or '' for a relative one.
function rootOf(p) {
  if (!windows) return p[0] === '/' ? '/' : '';
  if (/^[A-Za-z]:[\\/]/.test(p)) return `${p.slice(0, 2)}\\`;
  const unc = /^[\\/]{2}[^\\/]+[\\/][^\\/]+/.exec(p);
  if (unc) return `${unc[0].replace(/\//g, '\\')}\\`;
  return isSep(p[0]) ? '\\' : '';
}

function isAbsolute(p) {
  return rootOf(p) !== '';
}

// `path.resolve(base, p)`: absolute and normalised.
function resolvePath(base, p) {
  const full = isAbsolute(p) ? p : `${base}${sep}${p}`;
  const root = rootOf(full);
  const parts = [];
  for (const part of full.slice(root.length).split(windows ? /[\\/]/ : '/')) {
    if (part === '' || part === '.') continue;
    if (part === '..') parts.pop();
    else parts.push(part);
  }
  return root + parts.join(sep);
}

function dirname(p) {
  const root = rootOf(p);
  let end = p.length;
  while (end > root.length && isSep(p[end - 1])) end--;
  while (end > root.length && !isSep(p[end - 1])) end--;
  while (end > root.length && isSep(p[end - 1])) end--;
  return end <= root.length ? root || '.' : p.slice(0, end);
}

function basename(p) {
  const parts = p.split(windows ? /[\\/]/ : '/').filter(Boolean);
  return parts.length ? parts[parts.length - 1] : '';
}

function extname(p) {
  const base = basename(p);
  const dot = base.lastIndexOf('.');
  return dot > 0 ? base.slice(dot) : '';
}

function pathToFileURL(p) {
  let pathname = p;
  let host = '';
  if (windows) {
    pathname = p.replace(/\\/g, '/');
    const unc = /^\/\/([^/]+)(\/.*)$/.exec(pathname);
    if (unc) [, host, pathname] = unc;
    else pathname = `/${pathname}`;
  }
  const encoded = encodeURI(pathname)
    .replace(/[?#]/g, encodeURIComponent)
    .replace(/%5B/g, '[')
    .replace(/%5D/g, ']');
  return `file://${host}${encoded}`;
}

function fileURLToPath(url) {
  const match = /^file:\/\/([^/]*)(\/[^?#]*)/i.exec(url);
  if (!match) throw codedError(TypeError, 'ERR_INVALID_URL', `Invalid URL: ${url}`);
  const [, host, pathname] = match;
  if (/%2f/i.test(pathname) || (windows && /%5c/i.test(pathname))) {
    throw codedError(TypeError, 'ERR_INVALID_FILE_URL_PATH', 'File URL path must not include encoded / characters');
  }
  const decoded = decodeURIComponent(pathname);
  if (!windows) return decoded;
  if (host && host !== 'localhost') return `\\\\${host}${decoded.replace(/\//g, '\\')}`;
  return decoded.slice(1).replace(/\//g, '\\');
}

// The directory relative specifiers are resolved against: the parent's, or the working directory.
function baseDir(parentPath) {
  return parentPath ? dirname(parentPath) : cwd;
}

// A referrer's script filename as a path: ESM filenames are file: URLs; anything else that is not
// an absolute path (`[eval]`, `node:internal/...`) has no directory.
function referrerPath(filename) {
  if (typeof filename !== 'string') return null;
  if (filename.startsWith('file:')) return fileURLToPath(filename);
  return isAbsolute(filename) ? filename : null;
}

// --- file system --------------------------------------------------------------------------------

function stat(p) {
  return ops.loaderStat(p);
}

function readFile(p) {
  try {
    return ops.loaderReadFile(p);
  } catch (raw) {
    throw fromOpError(raw);
  }
}

function realpath(p) {
  try {
    return ops.loaderRealpath(p);
  } catch {
    return p;
  }
}

function stripBOM(text) {
  return text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
}

// package.json contents by path, or null when there is none.
const packageJsonCache = new Map();

function readPackageJson(file) {
  if (packageJsonCache.has(file)) return packageJsonCache.get(file);
  let pkg = null;
  if (stat(file) === 'file') {
    try {
      pkg = JSONParse(stripBOM(readFile(file)));
    } catch (err) {
      throw codedError(Error, 'ERR_INVALID_PACKAGE_CONFIG', `Invalid package config ${file}: ${err.message}`);
    }
    if (pkg === null || typeof pkg !== 'object') pkg = {};
  }
  packageJsonCache.set(file, pkg);
  return pkg;
}

// The nearest package.json's `type` for a file, as Node decides how to run `.js`.
function packageType(file) {
  let dir = dirname(file);
  for (;;) {
    if (basename(dir) !== 'node_modules') {
      const pkg = readPackageJson(`${dir}${sep}package.json`);
      if (pkg) return pkg.type === 'module' ? 'module' : 'commonjs';
    }
    const parent = dirname(dir);
    if (parent === dir) return 'commonjs';
    dir = parent;
  }
}

function kindOf(file) {
  switch (extname(file)) {
    case '.mjs':
      return 'esm';
    case '.cjs':
      return 'cjs';
    case '.json':
      return 'json';
    case '.js':
      return packageType(file) === 'module' ? 'esm' : 'cjs';
    default:
      return 'cjs';
  }
}

// --- resolution ---------------------------------------------------------------------------------

const EXTENSIONS = ['.js', '.json', '.node'];

function builtinName(specifier) {
  if (specifier.startsWith('node:')) {
    const name = specifier.slice(5);
    return ObjectPrototypeHasOwnProperty(BUILTINS, name) ? name : null;
  }
  return ObjectPrototypeHasOwnProperty(BUILTINS, specifier) && !PREFIX_ONLY.has(specifier) ? specifier : null;
}

function isRelative(specifier) {
  return (
    specifier === '.' ||
    specifier === '..' ||
    specifier.startsWith('./') ||
    specifier.startsWith('../') ||
    (windows && (specifier.startsWith('.\\') || specifier.startsWith('..\\')))
  );
}

function tryFile(p) {
  return stat(p) === 'file' ? p : null;
}

// LOAD_AS_FILE: X, then X.js, X.json, X.node.
function tryExtensions(p) {
  if (tryFile(p)) return p;
  for (const ext of EXTENSIONS) {
    if (tryFile(p + ext)) return p + ext;
  }
  return null;
}

// LOAD_INDEX
function tryIndex(dir) {
  for (const ext of EXTENSIONS) {
    const file = `${dir}${sep}index${ext}`;
    if (tryFile(file)) return file;
  }
  return null;
}

// LOAD_AS_DIRECTORY: package.json `main` (as a file, then as a directory), then index.*.
function tryDirectory(dir) {
  if (stat(dir) !== 'dir') return null;
  const pkg = readPackageJson(`${dir}${sep}package.json`);
  if (pkg && typeof pkg.main === 'string' && pkg.main !== '') {
    const main = resolvePath(dir, pkg.main);
    const found = tryExtensions(main) || tryIndex(main);
    if (found) return found;
  }
  return tryIndex(dir);
}

// `@scope/name/sub` -> ['@scope/name', './sub']
function splitPackage(specifier) {
  const parts = specifier.split('/');
  const nameParts = specifier.startsWith('@') ? 2 : 1;
  if (parts.length < nameParts || parts.slice(0, nameParts).some((p) => p === '')) return null;
  const name = parts.slice(0, nameParts).join('/');
  const rest = parts.slice(nameParts).join('/');
  return [name, rest ? `./${rest}` : '.'];
}

function nodeModulesPaths(from) {
  const paths = [];
  let dir = from;
  for (;;) {
    if (basename(dir) !== 'node_modules') paths.push(`${dir}${sep}node_modules`);
    const parent = dirname(dir);
    if (parent === dir) return paths;
    dir = parent;
  }
}

function notExported(pkgDir, subpath) {
  const where = `${pkgDir}${sep}package.json`;
  const message =
    subpath === '.'
      ? `No "exports" main defined in ${where}`
      : `Package subpath '${subpath}' is not defined by "exports" in ${where}`;
  return codedError(Error, 'ERR_PACKAGE_PATH_NOT_EXPORTED', message);
}

function invalidTarget(pkgDir, key, target) {
  return codedError(
    Error,
    'ERR_INVALID_PACKAGE_TARGET',
    `Invalid "exports" target ${JSONStringify(target)} defined for '${key}' in the package config ${pkgDir}${sep}package.json`,
  );
}

// PACKAGE_TARGET_RESOLVE: a path, null (excluded), or undefined (no condition matched).
function resolveTarget(pkgDir, key, target, match, conditions) {
  if (typeof target === 'string') {
    if (!target.startsWith('./')) throw invalidTarget(pkgDir, key, target);
    const replaced = match === null ? target : target.replace(/\*/g, () => match);
    const resolved = resolvePath(pkgDir, replaced);
    if (resolved !== pkgDir && !resolved.startsWith(pkgDir + sep)) throw invalidTarget(pkgDir, key, target);
    return resolved;
  }
  if (Array.isArray(target)) {
    let lastError;
    for (const item of target) {
      try {
        const resolved = resolveTarget(pkgDir, key, item, match, conditions);
        if (resolved != null) return resolved;
      } catch (err) {
        if (err.code !== 'ERR_INVALID_PACKAGE_TARGET') throw err;
        lastError = err;
      }
    }
    if (lastError) throw lastError;
    return null;
  }
  if (target !== null && typeof target === 'object') {
    for (const condition of ObjectKeys(target)) {
      if (condition === 'default' || conditions.includes(condition)) {
        const resolved = resolveTarget(pkgDir, key, target[condition], match, conditions);
        if (resolved !== undefined) return resolved;
      }
    }
    return undefined;
  }
  return null;
}

// Which of two pattern keys is more specific (Node's PATTERN_KEY_COMPARE): negative if `a` is.
function comparePatternKeys(a, b) {
  const baseA = a.indexOf('*');
  const baseB = b.indexOf('*');
  const lengthA = baseA === -1 ? a.length : baseA + 1;
  const lengthB = baseB === -1 ? b.length : baseB + 1;
  if (lengthA !== lengthB) return lengthB - lengthA;
  return b.length - a.length;
}

// PACKAGE_EXPORTS_RESOLVE
function resolveExports(pkgDir, exports, subpath, mode) {
  // Node 24's conditions; `module-sync` is matched in both modes, as require() loads ES modules.
  const conditions = ['node', mode === 'import' ? 'import' : 'require', 'module-sync'];
  const keys = exports !== null && typeof exports === 'object' && !Array.isArray(exports) ? ObjectKeys(exports) : [];
  const hasSubpaths = keys.length > 0 && keys[0].startsWith('.');
  const map = hasSubpaths ? exports : { '.': exports };

  let resolved;
  if (ObjectPrototypeHasOwnProperty(map, subpath) && !subpath.includes('*')) {
    resolved = resolveTarget(pkgDir, subpath, map[subpath], null, conditions);
  } else {
    let bestKey = null;
    let bestMatch = null;
    for (const key of ObjectKeys(map)) {
      const star = key.indexOf('*');
      if (star === -1 || key.lastIndexOf('*') !== star) continue;
      const prefix = key.slice(0, star);
      const trailer = key.slice(star + 1);
      if (
        subpath.startsWith(prefix) &&
        subpath.length >= key.length &&
        subpath.endsWith(trailer) &&
        (bestKey === null || comparePatternKeys(key, bestKey) < 0)
      ) {
        bestKey = key;
        bestMatch = subpath.slice(star, subpath.length - trailer.length);
      }
    }
    if (bestKey !== null) resolved = resolveTarget(pkgDir, bestKey, map[bestKey], bestMatch, conditions);
  }
  if (resolved == null) throw notExported(pkgDir, subpath);
  return resolved;
}

function notFound(specifier, parentPath, mode, isPackage) {
  if (mode === 'import') {
    const from = parentPath || cwd;
    const message = isPackage
      ? `Cannot find package '${specifier}' imported from ${from}`
      : `Cannot find module '${specifier}' imported from ${from}`;
    return codedError(Error, 'ERR_MODULE_NOT_FOUND', message);
  }
  const err = codedError(Error, 'MODULE_NOT_FOUND', `Cannot find module '${specifier}'`);
  return err;
}

// A bare specifier through node_modules, from the parent's directory upwards.
function resolvePackage(specifier, parentPath, mode) {
  const split = splitPackage(specifier);
  if (!split) {
    throw codedError(TypeError, 'ERR_INVALID_MODULE_SPECIFIER', `Invalid module "${specifier}" imported from ${parentPath || cwd}`);
  }
  const [name, subpath] = split;
  for (const nodeModules of nodeModulesPaths(baseDir(parentPath))) {
    const pkgDir = `${nodeModules}${sep}${name.replace(/\//g, sep)}`;
    if (stat(pkgDir) !== 'dir') continue;
    const pkg = readPackageJson(`${pkgDir}${sep}package.json`);
    if (pkg && pkg.exports !== undefined && pkg.exports !== null) {
      const file = resolveExports(pkgDir, pkg.exports, subpath, mode);
      if (tryFile(file)) return file;
      throw notFound(mode === 'import' ? file : specifier, parentPath, mode, false);
    }
    const target = subpath === '.' ? pkgDir : resolvePath(pkgDir, subpath);
    const found =
      mode === 'import' && subpath !== '.' ? tryFile(target) : tryExtensions(target) || tryDirectory(target);
    if (found) return found;
    if (mode === 'import') throw notFound(subpath === '.' ? specifier : target, parentPath, mode, subpath === '.');
  }
  throw notFound(mode === 'import' ? name : specifier, parentPath, mode, mode === 'import');
}

function resolveFile(specifier, parentPath, mode) {
  if (mode === 'import') {
    let p = specifier;
    if (p.startsWith('file:')) {
      p = fileURLToPath(p);
    } else {
      p = decodeURIComponent(p.replace(/[?#].*$/, ''));
      p = resolvePath(baseDir(parentPath), p);
    }
    const kind = stat(p);
    if (kind === 'file') return p;
    if (kind === 'dir') {
      throw codedError(
        Error,
        'ERR_UNSUPPORTED_DIR_IMPORT',
        `Directory import '${p}' is not supported resolving ES modules imported from ${parentPath || cwd}`,
      );
    }
    throw notFound(p, parentPath, mode, false);
  }
  const p = resolvePath(baseDir(parentPath), specifier);
  const found = tryExtensions(p) || tryDirectory(p);
  if (!found) throw notFound(specifier, parentPath, mode, false);
  return found;
}

// resolve(specifier, parentPath, mode) -> { kind, path }. `path` is the built-in's name for a
// built-in, else the file's real path.
function resolve(specifier, parentPath, mode) {
  if (typeof specifier !== 'string') throw errors.invalidArgType('id', 'string', specifier);
  if (specifier === '') {
    throw codedError(TypeError, 'ERR_INVALID_ARG_VALUE', "The argument 'id' must be a non-empty string. Received ''");
  }
  if (specifier.startsWith('node:')) {
    const name = builtinName(specifier);
    if (name === null) {
      const err = codedError(Error, 'ERR_UNKNOWN_BUILTIN_MODULE', `No such built-in module: ${specifier}`);
      throw err;
    }
    return { kind: 'builtin', path: name };
  }
  let file;
  if (isRelative(specifier) || isAbsolute(specifier) || (mode === 'import' && specifier.startsWith('file:'))) {
    file = resolveFile(specifier, parentPath, mode);
  } else {
    // Node looks for built-ins before node_modules, so a package cannot shadow one.
    const name = builtinName(specifier);
    if (name !== null) return { kind: 'builtin', path: name };
    file = resolvePackage(specifier, parentPath, mode);
  }
  const path = realpath(file);
  return { kind: kindOf(path), path };
}

// --- built-ins ----------------------------------------------------------------------------------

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

// --- CommonJS -----------------------------------------------------------------------------------

function Module(id = '', parent) {
  this.id = id;
  this.path = dirname(id);
  this.exports = {};
  this.filename = null;
  this.loaded = false;
  this.children = [];
  this.paths = [];
  if (parent) parent.children.push(this);
}

Module._cache = Object.create(null);
Module.Module = Module;
Module.isBuiltin = isBuiltin;
Object.defineProperty(Module, 'builtinModules', { get: builtinModules, enumerable: true });

// The require stack Node puts in MODULE_NOT_FOUND errors: the parent, its parent, ...
function requireStack(parent) {
  const stack = [];
  for (let m = parent; m && m.filename; m = m.parent) stack.push(m.filename);
  return stack;
}

function withRequireStack(err, parent) {
  if (err.code === 'MODULE_NOT_FOUND' && !err.requireStack) {
    const stack = requireStack(parent);
    if (stack.length) err.message += `\nRequire stack:\n- ${stack.join('\n- ')}`;
    err.requireStack = stack;
  }
  return err;
}

function resolveFilename(request, parent) {
  try {
    return resolve(request, parent ? parent.filename : null, 'require');
  } catch (err) {
    throw withRequireStack(err, parent);
  }
}

function loadRequest(request, parent) {
  const { kind, path } = resolveFilename(request, parent);
  if (kind === 'builtin') return requireBuiltin(path);
  if (kind === 'esm') return requireESM(path, parent);
  const cached = Module._cache[path];
  if (cached) {
    if (parent && !parent.children.includes(cached)) parent.children.push(cached);
    return cached.exports;
  }
  return loadCJS(path, kind, parent).exports;
}

function loadCJS(path, kind, parent) {
  const module = new Module(path, parent);
  Object.defineProperty(module, 'parent', { value: parent, writable: true, enumerable: false, configurable: true });
  Module._cache[path] = module;
  try {
    module.load(path, kind);
  } catch (err) {
    delete Module._cache[path];
    if (parent) {
      const i = parent.children.indexOf(module);
      if (i >= 0) parent.children.splice(i, 1);
    }
    throw err;
  }
  return module;
}

Module.prototype.load = function moduleLoad(filename, kind) {
  this.filename = filename;
  this.paths = nodeModulesPaths(dirname(filename));
  if (kind === 'json') {
    try {
      this.exports = JSONParse(stripBOM(readFile(filename)));
    } catch (err) {
      err.message = `${filename}: ${err.message}`;
      throw err;
    }
  } else if (extname(filename) === '.node') {
    throw codedError(Error, 'ERR_DLOPEN_FAILED', 'ERR_DLOPEN_FAILED: Node-API addons arrive in stage 2');
  } else {
    this._compile(readFile(filename), filename);
  }
  this.loaded = true;
};

Module.prototype._compile = function moduleCompile(source, filename) {
  let body = stripBOM(source);
  if (body.startsWith('#!')) body = body.replace(/^#!.*/, '');
  const wrapper = ops.compileFunction(body, filename, ['exports', 'require', 'module', '__filename', '__dirname']);
  const require = makeRequire(this);
  return wrapper.call(this.exports, this.exports, require, this, filename, dirname(filename));
};

Module.prototype.require = function moduleRequire(id) {
  if (typeof id !== 'string') throw errors.invalidArgType('id', 'string', id);
  return loadRequest(id, this);
};

let mainModule;

function makeRequire(module) {
  const require = (id) => module.require(id);
  function resolveRequest(request) {
    const { kind, path } = resolveFilename(request, module);
    return kind === 'builtin' ? (request.startsWith('node:') ? request : path) : path;
  }
  resolveRequest.paths = (request) => {
    if (builtinName(request) !== null) return null;
    if (isRelative(request)) return [module.path];
    return module.paths.length ? module.paths.slice() : nodeModulesPaths(cwd);
  };
  require.resolve = resolveRequest;
  require.main = mainModule;
  require.cache = Module._cache;
  return require;
}

// createRequire(filename | file URL)
function createRequire(filename) {
  const path = typeof filename === 'string' && filename.startsWith('file:') ? fileURLToPath(filename) : String(filename);
  if (!isAbsolute(path)) {
    throw codedError(
      TypeError,
      'ERR_INVALID_ARG_VALUE',
      `The argument 'filename' must be a file URL object, file URL string, or absolute path string. Received ${JSONStringify(filename)}`,
    );
  }
  const module = new Module(path, null);
  module.filename = path;
  module.paths = nodeModulesPaths(dirname(path));
  return makeRequire(module);
}
Module.createRequire = createRequire;

// --- ES modules ---------------------------------------------------------------------------------

// Module record -> { url, path, exports? (for facades) }
const recordInfo = new WeakMap();
// File path -> ES module record, and path or 'node:<name>' -> facade record.
const esmRecords = new Map();
const facades = new Map();
// File path -> what require() of that ES module returns.
const requiredESM = new Map();

// The paths of ES modules whose graph is being loaded or linked. require() of one is a cycle.
const inProgress = new Set();
// One list per graph load on the stack: the paths it compiled, which it clears when it ends.
const loads = [];

// Runs `fn`, a graph load; the modules it compiles are in progress until it returns.
function withLoad(fn) {
  const compiled = [];
  loads.push(compiled);
  try {
    return fn();
  } finally {
    loads.pop();
    for (const path of compiled) inProgress.delete(path);
  }
}

function compileESM(path) {
  let record = esmRecords.get(path);
  if (record) return record;
  const url = pathToFileURL(path);
  record = ops.compileModule(stripBOM(readFile(path)), url);
  recordInfo.set(record, { url, path });
  esmRecords.set(path, record);
  inProgress.add(path);
  if (loads.length) loads[loads.length - 1].push(path);
  return record;
}

// A root module (the main one, or one require()d): compiled, loaded and linked.
function linkESM(path) {
  return withLoad(() => {
    const record = compileESM(path);
    ops.moduleLink(record);
    return record;
  });
}

const IDENTIFIER = /^[A-Za-z_$][A-Za-z0-9_$]*$/;

// A module whose default export is `exports`, with a named export for each own enumerable key
// that is an identifier (as read now), plus 'module.exports'.
function facade(key, url, exports, named) {
  let record = facades.get(key);
  if (record) return record;
  // A CommonJS module still loading (in a cycle) gets a facade of its exports so far, which is
  // not kept: the next import sees the finished exports.
  const loading = Module._cache[key];
  const keep = !(loading && !loading.loaded);
  const names =
    named && exports !== null && (typeof exports === 'object' || typeof exports === 'function')
      ? ObjectKeys(exports).filter((name) => IDENTIFIER.test(name) && name !== 'default')
      : [];
  let source = 'const exports = import.meta.exports;\nexport default exports;\n';
  source += "export { exports as 'module.exports' };\n";
  names.forEach((name, i) => {
    source += `const e${i} = exports[${JSONStringify(name)}];\nexport { e${i} as ${JSONStringify(name)} };\n`;
  });
  record = ops.compileModule(source, url);
  recordInfo.set(record, { url, path: null, exports });
  if (keep) facades.set(key, record);
  return record;
}

// The engine's load hook: the module record for `import specifier` in the script `referrer`.
// For import() (`dynamic`), the record's graph is loaded here too.
function importModule(specifier, referrer, dynamic) {
  if (!dynamic) return importRecord(specifier, referrer);
  return withLoad(() => {
    const record = importRecord(specifier, referrer);
    ops.moduleLoad(record);
    return record;
  });
}

function importRecord(specifier, referrer) {
  const parentPath = referrerPath(referrer);
  const { kind, path } = resolve(specifier, parentPath, 'import');
  switch (kind) {
    case 'builtin':
      return facade(`node:${path}`, `node:${path}`, requireBuiltin(path), true);
    case 'esm':
      return compileESM(path);
    case 'json': {
      let record = esmRecords.get(path);
      if (!record) {
        const url = pathToFileURL(path);
        record = ops.compileJsonModule(stripBOM(readFile(path)), url);
        recordInfo.set(record, { url, path });
        esmRecords.set(path, record);
      }
      return record;
    }
    default: {
      const cached = Module._cache[path];
      const exports = cached ? cached.exports : loadCJS(path, kind, null).exports;
      return facade(path, pathToFileURL(path), exports, true);
    }
  }
}

// The engine's import.meta hook.
function importMeta(record, meta) {
  const info = recordInfo.get(record);
  if (!info) return;
  if (info.path === null) {
    meta.exports = info.exports;
    return;
  }
  meta.dirname = dirname(info.path);
  meta.filename = info.path;
  meta.resolve = (specifier) => {
    const { kind, path } = resolve(String(specifier), info.path, 'import');
    return kind === 'builtin' ? `node:${path}` : pathToFileURL(path);
  };
  meta.url = info.url;
}

function requireCycleError(path, parent) {
  const from = parent && parent.filename ? parent.filename : 'unknown';
  return codedError(
    Error,
    'ERR_REQUIRE_CYCLE_MODULE',
    `Cannot require() ES Module ${path} in a cycle. (from ${from}) A cycle involving require(esm) is not ` +
      'allowed to maintain invariants mandated by the ECMAScript specification. Try making at least part of ' +
      'the dependency in the graph lazily loaded.',
  );
}

// What SpiderMonkey throws when asked to link or evaluate a module that is evaluating (its own
// code, or code it runs, require()s it). SpiderMonkey has no public way to ask a module's status.
function isEvaluatingError(err) {
  return err instanceof InternalError && /unexpected status: Evaluating$/.test(err.message);
}

function requireAsyncError(path, parent) {
  const stack = requireStack(parent);
  let message =
    'require() cannot be used on an ESM graph with top-level await. Use import() instead. To see where the' +
    ' top-level await comes from, use --experimental-print-required-tla.';
  message += `\nRequired module: ${path}`;
  if (stack.length) message += `\nRequire stack:\n- ${stack.join('\n- ')}`;
  return codedError(Error, 'ERR_REQUIRE_ASYNC_MODULE', message);
}

// require() of an ES module: evaluated synchronously, which fails for a graph with top-level
// await. Returns the namespace; one with a default export and no __esModule export gets
// `__esModule: true` (through a re-exporting module, as Node does), and a 'module.exports' export
// replaces it.
function requireESM(path, parent) {
  if (requiredESM.has(path)) return requiredESM.get(path);
  // Loading or linking (an import of it led here), or evaluating (its code, or code it runs,
  // require()s it).
  if (inProgress.has(path)) throw requireCycleError(path, parent);
  let record;
  let promise;
  try {
    record = linkESM(path);
    promise = ops.moduleEvaluate(record);
  } catch (err) {
    throw isEvaluatingError(err) ? requireCycleError(path, parent) : err;
  }
  const state = ops.promiseState(promise);
  // Pending means top-level await. SpiderMonkey cannot tell before evaluating, so unlike in Node
  // the module has run up to its first await and the rest still runs; the promise is left
  // unhandled so an error it throws later is fatal, not lost.
  if (state === 'pending') throw requireAsyncError(path, parent);
  if (state === 'rejected') {
    // Thrown here instead, so not also an unhandled rejection.
    ops.promiseMarkHandled(promise);
    throw ops.promiseResult(promise);
  }
  const namespace = ops.moduleNamespace(record);
  let result = namespace;
  if (ObjectPrototypeHasOwnProperty(namespace, 'module.exports')) {
    result = namespace['module.exports'];
  } else if (ObjectPrototypeHasOwnProperty(namespace, 'default') && !ObjectPrototypeHasOwnProperty(namespace, '__esModule')) {
    const url = JSONStringify(recordInfo.get(record).url);
    const wrapper = ops.compileModule(
      `export * from ${url};\nexport { default } from ${url};\nexport const __esModule = true;\n`,
      `${recordInfo.get(record).url}#require`,
    );
    ops.moduleLink(wrapper);
    ops.moduleEvaluate(wrapper);
    result = ops.moduleNamespace(wrapper);
  }
  requiredESM.set(path, result);
  return result;
}

// --- entry points -------------------------------------------------------------------------------

// Runs the main script: `.mjs`, or `.js` under `"type": "module"`, as ESM; anything else as
// CommonJS. Throws what it throws; an ESM main's rejected evaluation is an unhandled rejection.
function runMain(filename) {
  let resolved;
  try {
    resolved = resolve(filename, null, 'require');
  } catch (err) {
    if (err.code === 'MODULE_NOT_FOUND') err.requireStack = [];
    throw err;
  }
  const { kind, path } = resolved;
  if (kind === 'esm') {
    ops.moduleEvaluate(linkESM(path));
    return;
  }
  const module = new Module('.', null);
  module.path = dirname(path);
  Object.defineProperty(module, 'parent', { value: null, writable: true, enumerable: false, configurable: true });
  mainModule = module;
  Module._cache[path] = module;
  try {
    module.load(path, kind);
  } catch (err) {
    delete Module._cache[path];
    throw err;
  }
}

// `-e <code>`: CommonJS-style, with require() relative to the working directory.
function runEval(source) {
  const module = new Module('[eval]', null);
  module.filename = `${cwd}${sep}[eval]`;
  module.paths = nodeModulesPaths(cwd);
  const wrapper = ops.compileFunction(source, '[eval]', ['exports', 'require', 'module', '__filename', '__dirname']);
  wrapper.call(globalThis, module.exports, makeRequire(module), module, '[eval]', '.');
}

module.exports = {
  init,
  resolve,
  requireBuiltin,
  registerBuiltin,
  Module,
  runMain,
  runEval,
  importModule,
  importMeta,
};
