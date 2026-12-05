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

module.exports = { fromOpError, formatStack };
