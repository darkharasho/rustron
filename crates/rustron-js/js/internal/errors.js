'use strict';

// Builds a Node-style error from the raw object an op throws:
// { code, errno, syscall, path, dest, message }. System errors (with a syscall) get Node's
// message `ENOENT: no such file or directory, open '<path>'`; others keep their message.
function fromOpError(raw) {
  let message = raw.message;
  if (raw.syscall !== undefined) {
    message = `${raw.code}: ${raw.message}, ${raw.syscall}`;
    if (raw.path !== undefined) message += ` '${raw.path}'`;
    if (raw.dest !== undefined) message += ` -> '${raw.dest}'`;
  }
  const err = new Error(message);
  // Node's property order: errno, code, syscall, path, dest.
  for (const key of ['errno', 'code', 'syscall', 'path', 'dest']) {
    if (raw[key] !== undefined) err[key] = raw[key];
  }
  return err;
}

// `Error: message\n    at fn (file:line:col)` from SpiderMonkey's `fn@file:line:col` stack.
function formatStack(err) {
  let head;
  try {
    head = String(err);
  } catch {
    head = '[unprintable error]';
  }
  const stack = typeof err.stack === 'string' ? err.stack : '';
  const frames = stack.split('\n').filter(Boolean).map((line) => {
    const at = line.indexOf('@');
    if (at < 0) return `    at ${line}`;
    const fn = line.slice(0, at);
    const location = line.slice(at + 1);
    return fn ? `    at ${fn} (${location})` : `    at ${location}`;
  });
  return [head, ...frames].join('\n');
}

// Node's description of the value a bad argument got: `Received type string ('x')`.
function describeReceived(value) {
  if (value == null) return ` Received ${value}`;
  if (typeof value === 'function') return ` Received function ${value.name}`;
  if (typeof value === 'object') {
    const name = value.constructor && value.constructor.name;
    return name ? ` Received an instance of ${name}` : ' Received [Object: null prototype]';
  }
  let shown;
  if (typeof value === 'string') {
    shown = `'${value.length > 28 ? `${value.slice(0, 25)}...` : value}'`;
  } else {
    if (typeof value === 'bigint') shown = `${value}n`;
    else if (Object.is(value, -0)) shown = '-0';
    else shown = String(value);
    if (shown.length > 28) shown = `${shown.slice(0, 25)}...`;
  }
  return ` Received type ${typeof value} (${shown})`;
}

function coded(Ctor, code, message) {
  const err = new Ctor(message);
  err.code = code;
  return err;
}

// Node's ERR_INVALID_ARG_TYPE for one expected type: `The "name" argument must be of type <type>.`
function invalidArgType(name, type, value) {
  return coded(TypeError, 'ERR_INVALID_ARG_TYPE', `The "${name}" argument must be of type ${type}.${describeReceived(value)}`);
}

// ERR_INVALID_ARG_TYPE for a class: `The "name" argument must be an instance of <Class>.`
function invalidArgInstance(name, className, value) {
  return coded(TypeError, 'ERR_INVALID_ARG_TYPE', `The "${name}" argument must be an instance of ${className}.${describeReceived(value)}`);
}

// Node's ERR_OUT_OF_RANGE: `The value of "name" is out of range. It must be <range>. Received <value>`
function outOfRange(name, range, value) {
  const received = typeof value === 'string' ? `'${value}'` : typeof value === 'bigint' ? `${value}n` : String(value);
  return coded(RangeError, 'ERR_OUT_OF_RANGE', `The value of "${name}" is out of range. It must be ${range}. Received ${received}`);
}

module.exports = { fromOpError, formatStack, coded, invalidArgType, invalidArgInstance, outOfRange };
