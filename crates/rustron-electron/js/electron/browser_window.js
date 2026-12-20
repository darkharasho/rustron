'use strict';
// `BrowserWindow`. Task 5 holds what IPC needs: creation, loading, the statics and the
// `webContents` link; Task 6 completes it.

const EventEmitter = require('node/events');
const pump = require('electron/pump');
const { WebContents } = require('electron/web_contents');

const windows = new Map();
let nextId = 1;

class BrowserWindow extends EventEmitter {
  constructor(options = {}) {
    super();
    this.id = nextId++;
    this._destroyed = false;
    this.webContents = new WebContents();
    windows.set(this.id, this);
    const prefs = options.webPreferences || {};
    pump.send({
      type: 'createWindow',
      id: this.id,
      webContentsId: this.webContents.id,
      options: { show: options.show, width: options.width, height: options.height, x: options.x, y: options.y },
      preload: typeof prefs.preload === 'string' ? prefs.preload : undefined,
    });
  }

  isDestroyed() {
    return this._destroyed;
  }

  loadURL(url) {
    return this.webContents.loadURL(url);
  }

  destroy() {
    if (this._destroyed) return;
    this._destroyed = true;
    this.webContents._destroy();
    windows.delete(this.id);
  }

  static getAllWindows() {
    return [...windows.values()];
  }

  static fromId(id) {
    return windows.get(id) || null;
  }

  static fromWebContents(wc) {
    for (const win of windows.values()) if (win.webContents === wc) return win;
    return null;
  }
}

module.exports = { BrowserWindow };
