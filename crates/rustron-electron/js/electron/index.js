'use strict';
// `require('electron')`: each API is loaded when first read.

const lazy = {
  app: () => require('electron/app').app,
  ipcMain: () => require('electron/ipc_main').ipcMain,
  BrowserWindow: () => require('electron/browser_window').BrowserWindow,
};

for (const name of Object.keys(lazy)) {
  Object.defineProperty(module.exports, name, {
    enumerable: true,
    configurable: true,
    get() {
      const value = lazy[name]();
      Object.defineProperty(module.exports, name, { value, enumerable: true, configurable: true, writable: true });
      return value;
    },
  });
}
