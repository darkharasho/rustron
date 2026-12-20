// rustron-only: D10, safeStorage reports unavailable until M5
const { app, safeStorage } = require('electron');

app.whenReady().then(() => {
  console.log('available:', safeStorage.isEncryptionAvailable());
  console.log('backend:', safeStorage.getSelectedStorageBackend());
  try {
    safeStorage.encryptString('secret');
  } catch (err) {
    console.log('encrypt:', err.message);
  }
  try {
    safeStorage.decryptString(Buffer.from('x'));
  } catch (err) {
    console.log('decrypt:', err.message);
  }
  app.exit(0);
});
