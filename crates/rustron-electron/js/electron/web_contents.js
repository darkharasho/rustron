'use strict';
// `webContents`: one per window. Events come from the UI (`pump.on`), commands go back through
// `pump.send`. IPC messages from the page arrive as `ipc` events carrying codec text.

const EventEmitter = require('node/events');
const pump = require('electron/pump');
const codec = require('shared/codec');

const registry = new Map();
let nextId = 1;

class WebContents extends EventEmitter {
  constructor() {
    super();
    this.id = nextId++;
    this._url = '';
    this._title = '';
    this._loading = false;
    this._destroyed = false;
    // The one frame of a window (subframes are not tracked).
    this.mainFrame = Object.freeze({ processId: 1, routingId: this.id, frameTreeNodeId: this.id });
    registry.set(this.id, this);
  }

  _check() {
    if (this._destroyed) throw new Error('Object has been destroyed');
  }

  isDestroyed() {
    return this._destroyed;
  }

  _destroy() {
    this._destroyed = true;
    registry.delete(this.id);
  }

  getURL() {
    this._check();
    return this._url;
  }

  getTitle() {
    this._check();
    return this._title;
  }

  isLoading() {
    this._check();
    return this._loading;
  }

  // Resolves when the page has finished loading.
  loadURL(url) {
    this._check();
    this._url = String(url);
    const done = new Promise((resolve) => this.once('did-finish-load', resolve));
    pump.send({ type: 'loadUrl', webContentsId: this.id, url: this._url });
    return done;
  }

  // `send(channel, ...args)`: the page's `ipcRenderer.on(channel, ...)`.
  send(channel, ...args) {
    this._check();
    const payload = codec.encode({ k: 'event', channel: String(channel), args });
    pump.send({ type: 'ipcSend', webContentsId: this.id, payload });
  }

  // Sends a codec message (a reply) without checking arguments.
  _post(message) {
    if (this._destroyed) return;
    pump.send({ type: 'ipcSend', webContentsId: this.id, payload: codec.encode(message) });
  }
}

function fromId(id) {
  return registry.get(id);
}

pump.on('didStartLoading', (e) => {
  const wc = registry.get(e.webContentsId);
  if (!wc) return;
  wc._loading = true;
  wc.emit('did-start-loading');
});
pump.on('domReady', (e) => registry.get(e.webContentsId)?.emit('dom-ready'));
pump.on('didFinishLoad', (e) => {
  const wc = registry.get(e.webContentsId);
  if (!wc) return;
  wc._loading = false;
  wc.emit('did-finish-load');
});
pump.on('consoleMessage', (e) => {
  const wc = registry.get(e.webContentsId);
  if (!wc) return;
  // Electron 35+: one event object carrying the message.
  wc.emit('console-message', { level: e.level, message: e.message, lineNumber: 0, sourceId: '' });
});
pump.on('ipc', (e) => {
  const wc = registry.get(e.webContentsId);
  if (!wc) return;
  let message;
  try {
    message = codec.decode(e.payload);
  } catch (err) {
    process.emitWarning(`dropped an undecodable IPC message from webContents ${wc.id}`);
    return;
  }
  require('electron/ipc_main').ipcMain._dispatch(wc, message);
});

module.exports = { WebContents, fromId };
