'use strict';
// `electron.app`: the lifecycle (this file grows through M3's Task 3).

const EventEmitter = require('node/events');
const pump = require('electron/pump');

class App extends EventEmitter {
  constructor() {
    super();
    this._ready = false;
    this._readyPromise = new Promise((resolve) => {
      this._resolveReady = resolve;
    });
  }

  whenReady() {
    return this._readyPromise;
  }

  isReady() {
    return this._ready;
  }

  // Ends the process at once, without `before-quit` or `will-quit`.
  exit(code = 0) {
    pump.send({ type: 'quit', code });
    process.exit(code);
  }

  _markReady() {
    this._ready = true;
    this.emit('ready', {}, {});
    this._resolveReady();
  }
}

const app = new App();
pump.on('ready', () => app._markReady());

module.exports = { app };
