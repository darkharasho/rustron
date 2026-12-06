// ChildProcess#spawn with no options.args spawns the file with no arguments, as Node does.
'use strict';
const { ChildProcess } = require('child_process');

const child = new ChildProcess();
child.on('error', (err) => {
  console.log('error', err.code, err.syscall, err.path, JSON.stringify(err.spawnargs));
});
child.on('exit', (code) => console.log('exit', code));
const result = child.spawn({ file: 'rustron-no-such-command-for-spawn' });
console.log('spawn returned', result === undefined ? 'undefined' : typeof result);
console.log('spawnfile', child.spawnfile, 'spawnargs', JSON.stringify(child.spawnargs));
