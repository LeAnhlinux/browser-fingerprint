// Chạy bằng Electron: tạo bản mã safeStorage thật để kiểm tra bản Rust giải đúng.
const { app, safeStorage } = require('electron');
const fs = require('fs');
const fail = (msg) => { console.error(msg); app.exit(1); };
process.on('uncaughtException', (e) => fail(`golden-secrets lỗi: ${e && e.stack || e}`));
app.setName(process.env.GOLDEN_APP_NAME || 'BF Golden Test');
if (process.env.GOLDEN_USER_DATA) app.setPath('userData', process.env.GOLDEN_USER_DATA);
app.whenReady().then(() => {
  if (!safeStorage.isEncryptionAvailable()) return fail('safeStorage không khả dụng');
  const plain = 'Mật khẩu proxy: p@ss:1/xin chào';
  fs.writeFileSync(process.env.GOLDEN_OUT, JSON.stringify({ plain, cipherB64: safeStorage.encryptString(plain).toString('base64') }));
  app.quit();
}).catch((e) => fail(`golden-secrets lỗi: ${e && e.stack || e}`));
