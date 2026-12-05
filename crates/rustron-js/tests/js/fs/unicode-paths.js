'use strict';

// Non-ASCII directory and file names through writeFile, readdir, realpath and rename.

const fs = require('fs');
const path = require('path');
const { makeTmp } = require('./_tmp');

const dir = makeTmp('unicode');
const nested = path.join(dir, 'é', '日本 dir');
fs.mkdirSync(nested, { recursive: true });
const file = path.join(nested, 'naïve.txt');
fs.writeFileSync(file, 'ünïcödé 日本');

console.log('readdir:', fs.readdirSync(path.join(dir, 'é')), fs.readdirSync(nested));
console.log('read:', fs.readFileSync(file, 'utf8'));
const real = fs.realpathSync(file);
console.log('realpath:', path.relative(fs.realpathSync(dir), real).split(path.sep).join('/'));
fs.realpath(file, (err, cbReal) => {
  console.log('realpath cb:', err, cbReal === real);
  fs.promises.realpath(file).then((pReal) => {
    console.log('realpath promise:', pReal === real);
    const renamed = path.join(nested, 'café ☕.txt');
    fs.renameSync(file, renamed);
    console.log('rename:', fs.readdirSync(nested), fs.existsSync(file), fs.readFileSync(renamed, 'utf8'));
    fs.rename(renamed, file, (err) => {
      console.log('rename cb:', err, fs.readdirSync(nested));
      console.log('stat:', fs.statSync(file).size);
    });
  });
});
