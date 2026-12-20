'use strict';
// Runs before the main script: starts the pump and, once the script's top level has run, asks the
// UI to start (after telling it about the privileged schemes).

const pump = require('electron/pump');
require('electron/app');

pump.start();
setImmediate(() => {
  if (pump.schemes.length > 0) pump.send({ type: 'registerSchemes', schemes: pump.schemes });
  pump.send({ type: 'start' });
});
