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
  const cipherB64 = safeStorage.encryptString(plain).toString('base64');
  // Windows: khoá nằm trong Local State, ghi bất đồng bộ; chờ nó xuất hiện (macOS dùng Keychain nên bỏ qua).
  const waitKey = async () => {
    if (process.platform !== 'win32') return true;
    const file = require('path').join(app.getPath('userData'), 'Local State');
    for (let i = 0; i < 50; i++) {
      try { if (JSON.parse(fs.readFileSync(file, 'utf8')).os_crypt.encrypted_key) return true; } catch (e) { /* chưa có */ }
      await new Promise((r) => setTimeout(r, 200));
    }
    return false;
  };
  return waitKey().then((ok) => {
    if (!ok) return fail('Local State không có os_crypt.encrypted_key sau 10 giây');
    fs.writeFileSync(process.env.GOLDEN_OUT, JSON.stringify({ plain, cipherB64 }));
    app.quit();
  });
}).catch((e) => fail(`golden-secrets lỗi: ${e && e.stack || e}`));
