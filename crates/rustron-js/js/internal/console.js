'use strict';

// A minimal console: a small `inspect` that matches Node's output for primitives, arrays, plain
// objects and errors. Task 5 replaces `inspect` with `util.inspect`.
//
// Exports `{ console, inspect }`; the bootstrap makes `console` the global.

const { ops } = internal;
const { formatStack } = require('internal/errors');

const BREAK_LENGTH = 80;
const DEPTH = 2;
const COMPACT = 3;
const KEY_IDENTIFIER = /^[a-zA-Z_][a-zA-Z_0-9]*$/;

const ESCAPES = { '\b': '\\b', '\t': '\\t', '\n': '\\n', '\f': '\\f', '\r': '\\r', '\\': '\\\\' };

// Node's quoting: single quotes unless the string has one, then double quotes, then backticks.
function quote(str) {
  let q = "'";
  if (str.includes("'")) {
    if (!str.includes('"')) q = '"';
    else if (!str.includes('`') && !str.includes('${')) q = '`';
  }
  let out = '';
  for (const ch of str) {
    const code = ch.charCodeAt(0);
    if (ch === q) out += `\\${q}`;
    else if (ESCAPES[ch]) out += ESCAPES[ch];
    else if (code < 0x20 || code === 0x7f) out += `\\x${code.toString(16).toUpperCase().padStart(2, '0')}`;
    else out += ch;
  }
  return `${q}${out}${q}`;
}

function formatKey(key) {
  return KEY_IDENTIFIER.test(key) ? key : quote(key);
}

function formatPrimitive(value) {
  switch (typeof value) {
    case 'string':
      return quote(value);
    case 'number':
      return Object.is(value, -0) ? '-0' : String(value);
    case 'bigint':
      return `${value}n`;
    default:
      return String(value);
  }
}

function constructorName(value) {
  const proto = Object.getPrototypeOf(value);
  if (proto === null) return null;
  const ctor = proto.constructor;
  return typeof ctor === 'function' && ctor.name ? ctor.name : '';
}

// Node's reduceToSingleString without array grouping.
function reduce(ctx, output, braces, recurseTimes) {
  if (ctx.currentDepth - recurseTimes < COMPACT) {
    const start = output.length + ctx.indentationLvl + braces[0].length + 10;
    let total = output.length + start;
    if (total + output.length <= BREAK_LENGTH) {
      for (const entry of output) total += entry.length;
      const joined = output.join(', ');
      if (total <= BREAK_LENGTH && !joined.includes('\n')) return `${braces[0]} ${joined} ${braces[1]}`;
    }
  }
  const indentation = `\n${' '.repeat(ctx.indentationLvl)}`;
  return `${braces[0]}${indentation}  ${output.join(`,${indentation}  `)}${indentation}${braces[1]}`;
}

function formatValue(ctx, value, recurseTimes) {
  if (value === null || (typeof value !== 'object' && typeof value !== 'function')) {
    return formatPrimitive(value);
  }
  if (typeof value === 'function') {
    const source = Function.prototype.toString.call(value);
    if (source.startsWith('class')) return `[class ${value.name || '(anonymous)'}]`;
    return value.name ? `[Function: ${value.name}]` : '[Function (anonymous)]';
  }
  if (ctx.seen.includes(value)) return '[Circular *1]';
  if (value instanceof Error) return formatError(ctx, value, recurseTimes);

  const isArray = Array.isArray(value);
  const name = constructorName(value);
  if (recurseTimes > DEPTH) return isArray ? '[Array]' : `[${name || 'Object'}]`;
  recurseTimes += 1;

  ctx.seen.push(value);
  ctx.currentDepth = recurseTimes;
  const output = [];
  ctx.indentationLvl += 2;
  if (isArray) {
    for (let i = 0; i < value.length; i++) output.push(formatValue(ctx, value[i], recurseTimes));
  } else {
    for (const key of Object.keys(value)) {
      output.push(`${formatKey(key)}: ${formatValue(ctx, value[key], recurseTimes)}`);
    }
  }
  ctx.indentationLvl -= 2;
  ctx.seen.pop();

  let prefix = '';
  if (name === null) prefix = isArray ? `[Array(${value.length}): null prototype] ` : '[Object: null prototype] ';
  else if (isArray && name !== 'Array') prefix = `${name}(${value.length}) `;
  else if (!isArray && name !== 'Object') prefix = `${name} `;
  const braces = isArray ? [`${prefix}[`, ']'] : [`${prefix}{`, '}'];
  if (output.length === 0) return `${braces[0]}${braces[1]}`;
  return reduce(ctx, output, braces, recurseTimes);
}

// The stack, then the error's own enumerable properties (`code`, ...) as Node shows them.
function formatError(ctx, err, recurseTimes) {
  const stack = formatStack(err);
  const keys = Object.keys(err).filter((key) => key !== 'stack' && key !== 'message');
  if (keys.length === 0 || recurseTimes > DEPTH) return stack;
  ctx.seen.push(err);
  ctx.indentationLvl += 2;
  const output = keys.map((key) => `${formatKey(key)}: ${formatValue(ctx, err[key], recurseTimes + 1)}`);
  ctx.indentationLvl -= 2;
  ctx.seen.pop();
  const indentation = `\n${' '.repeat(ctx.indentationLvl)}`;
  return `${stack} {${indentation}  ${output.join(`,${indentation}  `)}${indentation}}`;
}

function inspect(value) {
  return formatValue({ seen: [], indentationLvl: 0, currentDepth: 0 }, value, 0);
}

function format(args) {
  return args.map((arg) => (typeof arg === 'string' ? arg : inspect(arg))).join(' ');
}

function writer(fd) {
  return function (...args) {
    ops.writeStdio(fd, `${format(args)}\n`);
  };
}

module.exports = {
  console: {
    log: writer(1),
    info: writer(1),
    debug: writer(1),
    error: writer(2),
    warn: writer(2),
  },
  inspect,
};
