# Browser Fingerprint Server (Linux)

Chạy Browser Fingerprint không màn hình trên VPS: giao diện web, API `/v1` và CDP từ xa cho Playwright/Puppeteer.

## Yêu cầu

- Debian 12 hoặc Ubuntu 22.04+ (x86_64), có systemd, quyền root.
- Từ 2 GB RAM. Đo trên CI: server rảnh khoảng 10 MB; 1 hồ sơ headless đang mở khoảng 850 MB (chủ yếu là Chromium).
- Đã kiểm tự động trên Ubuntu 24.04 (GitHub Actions) và chạy thử trên một VPS Ubuntu 24.04 thật qua SSH tunnel; đường Caddy/tên miền chưa thử thật. Debian 12 và Ubuntu 22.04 là mục tiêu hỗ trợ nhưng chưa được kiểm.
- Nếu dùng tên miền: bản ghi A trỏ về IP của VPS.

## Cài đặt

Giải nén gói rồi chạy:

```bash
tar -xzf Browser-Fingerprint-*-linux-x64.tar.gz
sudo ./install.sh --domain bf.example.com      # có HTTPS qua Caddy, cổng công khai mặc định 9443
sudo ./install.sh                              # không tên miền: chỉ nghe 127.0.0.1:47800
```

Tuỳ chọn: `--port P` (cổng công khai, mặc định 9443), `--skip-password` (bỏ qua bước đặt mật khẩu).

- `--port 443` được hỗ trợ: địa chỉ là `https://<domain>` (không có số cổng), chỉ cần mở cổng 80 và 443.
- Caddy: site được ghi vào `/etc/caddy/bf-server.caddy` và `/etc/caddy/Caddyfile` chỉ được thêm một dòng `import /etc/caddy/bf-server.caddy` (Caddyfile cũ được sao lưu thành `Caddyfile.bak-bf`). `--uninstall` gỡ cả hai.
- Nếu nhân báo "error while loading shared libraries" hoặc "Nhân trình duyệt không chạy được", máy thiếu thư viện hệ thống: chạy lại `install.sh`.

Trên Ubuntu 24.04+ (chặn user namespace cho user thường), script ghi profile AppArmor `/etc/apparmor.d/bf-chrome` để sandbox của Chromium vẫn bật cho nhân của `bf`; gỡ cài đặt sẽ xoá profile này.

Script cài thư viện hệ thống và font, tạo user `bf`, dịch vụ systemd `bf-server`, và (khi có `--domain`) Caddy lấy chứng chỉ Let's Encrypt.

## Mở cổng

Với `--domain`, mở cổng **80** (Let's Encrypt) và **9443** (hoặc cổng bạn chọn):

```bash
sudo ufw allow 80/tcp
sudo ufw allow 9443/tcp
```

Nhớ mở cả ở firewall của nhà cung cấp VPS. Cổng 47800 chỉ nghe trên 127.0.0.1, không mở ra ngoài.

## Đăng nhập web

- Có tên miền: mở `https://<domain>:9443`, nhập mật khẩu đã đặt lúc cài.
- Không tên miền: `ssh -L 47800:127.0.0.1:47800 <vps>` (giữ cổng local 47800) rồi mở `http://127.0.0.1:47800`.
- Đổi mật khẩu: `sudo -u bf bf server set-password`.
- Lần đầu vào web, bấm cài nhân Chromium (tải khoảng 146 MB).

## Token API

```bash
runuser -u bf -- bf server token --show   # hoặc: sudo -u bf bf server token --show
```

Token cũng nằm ở `/var/lib/browser-fingerprint/api-token`.

Dùng làm `Authorization: Bearer <token>` cho API `/v1`. Không chia sẻ token.

## Playwright từ xa

`remoteCdpUrl` được trả về khi khởi chạy hồ sơ (`POST /v1/profiles/<id>/start`, khi đã cấu hình tên miền). Lấy nó rồi kết nối kèm token:

```js
const browser = await chromium.connectOverCDP(remoteCdpUrl, {
  headers: { Authorization: `Bearer ${token}` },
});
const context = browser.contexts()[0];   // chính là hồ sơ (cookie, vân tay)
```

Dùng `browser.contexts()[0]`, không dùng `browser.newContext()` (ngữ cảnh ẩn danh, không có dữ liệu hồ sơ). `browser.close()` chỉ ngắt kết nối, hồ sơ vẫn chạy cho tới khi dừng bằng API/giao diện.

Đã kiểm với Playwright 1.65.2: goto, gõ/bấm, evaluate, ảnh chụp, pdf, cookie, `page.route`, tab mới, `setInputFiles`, múi giờ/ngôn ngữ. **Giới hạn:** `download.saveAs()`/`download.path()` không dùng được (trình duyệt trên server không ghi được vào thư mục phía script); đọc file bằng `fetch` trong trang (`page.evaluate`) hoặc `context.request.get(url)` rồi tự ghi. `recordVideo`/`recordHar` không đặt được trên context của hồ sơ.

Hồ sơ mới mặc định theo hệ điều hành của máy chủ (Linux). Giả Windows/macOS dễ lộ qua font vì VPS chỉ có font Linux.

## Sao lưu

Toàn bộ dữ liệu (hồ sơ, khoá mã hoá `secret.key`, mật khẩu, token, nhân) nằm ở `/var/lib/browser-fingerprint`. Dừng dịch vụ rồi sao chép thư mục này:

```bash
sudo systemctl stop bf-server
sudo tar -czf bf-backup.tar.gz -C /var/lib browser-fingerprint
sudo systemctl start bf-server
```

Cấu hình nằm ở `/etc/browser-fingerprint/server.toml` (`data_dir`, `port`, `public_host`).

## Gỡ cài đặt

```bash
sudo ./install.sh --uninstall            # giữ dữ liệu
sudo ./install.sh --uninstall --purge    # xoá luôn dữ liệu, cấu hình và user bf
```
