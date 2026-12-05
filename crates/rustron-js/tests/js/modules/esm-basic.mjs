// ESM: static imports, import.meta, dynamic import(), top-level await, a built-in.
import { value } from './fixtures/esm/lib.mjs';
import def from './fixtures/esm/lib.mjs';
import moduleDefault, { createRequire, isBuiltin, builtinModules } from 'node:module';
import { how } from './fixtures/typemod/esm.js';

console.log(value, def, how);
console.log(import.meta.url.startsWith('file:///'), import.meta.url.endsWith('/esm-basic.mjs'));
console.log(import.meta.filename.endsWith('esm-basic.mjs'), typeof import.meta.dirname);
console.log(import.meta.resolve('./fixtures/esm/lib.mjs').endsWith('/fixtures/esm/lib.mjs'));
console.log(typeof require, typeof module, typeof exports);

const dyn = await import('./fixtures/esm/dyn.mjs');
console.log(dyn.default);
await new Promise((resolve) => setTimeout(resolve, 5));
console.log('after top-level await');

console.log(typeof createRequire, moduleDefault.createRequire === createRequire);
console.log(isBuiltin('node:module'), isBuiltin('module'), isBuiltin('nope'), builtinModules.includes('module'));
const req = createRequire(import.meta.url);
console.log(req("./fixtures/cjs/data.json").answer);
