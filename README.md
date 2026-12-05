# Browser Fingerprint

Trình quản lý hồ sơ trình duyệt tách biệt (antidetect) dùng cá nhân, chạy hoàn toàn trên máy bạn. Mỗi hồ sơ có thư mục dữ liệu riêng, seed dấu vân tay riêng và proxy riêng (tuỳ chọn).

**Người dùng: đọc [Hướng dẫn sử dụng](docs/HUONG-DAN.md)** (có ảnh chụp từng màn hình). README này dành cho việc build, chạy từ mã nguồn và lập trình với API.

## Yêu cầu

- Rust (rustup, toolchain stable)
- Node >= 22.12 và pnpm 10 (chỉ cho giao diện React trong `packages/ui` và bộ test hộp đen `contract/`)
- macOS chip Apple và Windows 10/11 64-bit (bản Windows chưa được thử trên máy thật).
- Linux x64 (server headless, xem [hướng dẫn](docs/HUONG-DAN.md#16-chạy-trên-server-linux)). Kiểm tự động trên Ubuntu 24.04 (GitHub Actions) và đã chạy thử trên một VPS Ubuntu 24.04 thật (qua SSH tunnel); đường Caddy/tên miền chưa thử thật.

Từ bản 2.0, app là Rust + Tauri (`rust/`), giao diện React nằm ở `packages/ui`. Các gói Node `packages/core`, `packages/api`, `packages/app` của bản 1.x (Electron) đã bị gỡ.

## Chạy khi phát triển

```sh
pnpm install
# chạy một trong hai lệnh dưới
pnpm --filter @bf/ui dev          # chỉ giao diện, tại http://localhost:5173
cd rust/crates/bf-app && pnpm tauri dev   # app đầy đủ (tự chạy giao diện ở trên)
```

Lần chạy đầu tiên, ứng dụng tải nhân fingerprint-chromium (khoảng 140 MB) từ GitHub Releases và kiểm tra SHA-256 trước khi dùng. Đặt biến môi trường `BF_ENGINES_DIR` để dùng lại một thư mục nhân đã có.

## Đóng gói bộ cài

```sh
CI=true pnpm app:build        # rust/target/release/bundle/dmg/Browser Fingerprint_2.0.0_aarch64.dmg
CI=true pnpm app:build:beta   # bản beta: app riêng "Browser Fingerprint Beta", dữ liệu và cổng riêng
```

- `CI=true` cần khi build trên máy cục bộ: không có nó, bước làm đẹp file dmg gọi Finder qua AppleScript và đứng chờ cấp quyền.
- Bộ cài khoảng 9 MB, không chứa nhân trình duyệt: app tải nhân ở lần mở đầu tiên. Chỉ có bản cho chip Apple vì nhân macOS chỉ phát hành bản arm64.
- App đã cài dùng thư mục dữ liệu `~/Library/Application Support/Browser Fingerprint`, cổng API 47800 và token của bản 1.x. Bản beta dùng thư mục `Browser Fingerprint Beta` và cổng 47801, không đụng tới dữ liệu chính.
- Bộ cài Windows (`Browser Fingerprint_2.0.0_x64-setup.exe`, NSIS) build trên máy Windows bằng `bash rust/tools/build-app.sh`, hoặc chạy workflow `windows-build` trên GitHub Actions (lấy file ở mục Artifacts của lần chạy).
- Bộ cài không có chữ ký số. Dmg bạn tự build trên máy mình mở được ngay; nếu chép sang máy khác, lần đầu bấm chuột phải vào app > Mở, hoặc vào Cài đặt hệ thống > Quyền riêng tư và bảo mật > Vẫn mở.
- Lệnh `bf` và MCP server nằm ngay trong app: `/Applications/Browser Fingerprint.app/Contents/MacOS/bf` (xem mục "API cục bộ, CLI và MCP" bên dưới).
- Đo thử bộ cài đã build: `bash rust/tools/smoke-app.sh <dmg|app>` (khởi động, gọi API, thoát) và `bash rust/tools/measure-ram.sh [--hidden] <dmg|app>` (đo RAM; `--hidden` đo khi cửa sổ đóng).

## Build trên Linux (server headless)

Chạy trên máy Linux x64, từ thư mục gốc của kho:

```sh
pnpm --filter @bf/ui build:web && (cd rust && cargo build --release -p bf-cli --features embed-ui)
```

Lệnh `bf server` (giao diện web, proxy CDP) chỉ biên dịch trên Linux với feature `server`; workflow `linux-server` (`.github/workflows/linux-server.yml`) build đúng cấu hình này, đóng gói `Browser-Fingerprint-<phiên bản>-linux-x64.tar.gz` cùng `install.sh` và đo thử trên Ubuntu 24.04. Cách cài và dùng: [hướng dẫn](docs/HUONG-DAN.md#16-chạy-trên-server-linux).

## Kiểm thử

Chạy trong thư mục `rust/`:

```sh
cargo test                                   # kiểm thử đơn vị và tích hợp
cargo clippy --all-targets -- -D warnings
# nhân thật, mở trình duyệt thật trong vài giây (cần một thư mục nhân đã tải):
BF_TEST_ENGINES_DIR=$PWD/../.engines cargo test -p bf-core --test core_real -- --ignored --test-threads=1
```

Từ thư mục gốc của kho, bộ test hộp đen `contract/` chạy HTTP, CLI và MCP lên các binary Rust (xem [contract/README.md](contract/README.md)):

```sh
pnpm contract                                       # không cần nhân
BF_CONTRACT_ENGINES_DIR=$PWD/.engines pnpm contract # bật thêm các ca dùng nhân thật
```

## Kiểm tra proxy và dịch vụ tra IP

Khi bấm "Kiểm tra" một proxy, app gửi đúng một request HTTP qua chính proxy đó tới dịch vụ tra IP để lấy IP đi ra, mã quốc gia và múi giờ. Mặc định là `http://ip-api.com/json/` (miễn phí cho mục đích phi thương mại, giới hạn khoảng 45 request mỗi phút). Request đi bằng HTTP thường nên nhà cung cấp proxy thấy được nội dung phản hồi.

Muốn dùng dịch vụ khác, đặt biến môi trường `BF_IP_LOOKUP_URL` trỏ tới một địa chỉ `http://` trả JSON. Địa chỉ không được chứa tên đăng nhập hay mật khẩu. Chỉ trường IP (`query` hoặc `ip`) là bắt buộc. Quốc gia (trong `countryCode` hoặc `country`) phải là mã 2 chữ cái, giá trị khác bị bỏ qua. `timezone` là tuỳ chọn và phải là tên IANA (ví dụ `Asia/Ho_Chi_Minh`).

Nếu proxy bị sửa trong lúc đang kiểm tra, lần kiểm tra đó thất bại với thông báo "Proxy đã thay đổi trong lúc kiểm tra, hãy kiểm tra lại"; bấm kiểm tra lại là được.

Khi dán danh sách proxy, dòng bắt đầu bằng `#` được coi là chú thích và bị bỏ qua; dòng dài hơn 2048 ký tự bị từ chối. Nếu dịch vụ tra IP trả HTTP 429 (giới hạn tốc độ), app báo đúng như vậy và không ghi đè kết quả kiểm tra trước đó của proxy.

## WebRTC và DNS khi dùng proxy

Nhân chặn mọi kết nối UDP không đi qua proxy, nên WebRTC thật không lộ được IP thật hay IP nội bộ. Để trang thấy giống Chrome thường đứng sau proxy, app tra IP ra ngoài của proxy lúc mở hồ sơ (cùng dịch vụ tra IP ở trên, hạn 5 giây, chạy song song lúc nhân khởi động; không tra được thì dùng IP của lần kiểm tra gần nhất), rồi qua kết nối CDP chèn một script vào mọi tab và iframe trước script của trang (`rust/crates/bf-core/src/webrtc_spoof.rs`). Script bọc `RTCPeerConnection`: trang thấy một ứng viên `host` dạng mDNS (`xxxx.local`), và khi có cấu hình máy chủ STUN/TURN thì thêm ứng viên `srflx` mang IP proxy; SDP của `localDescription` khớp theo. Các hàm bị bọc trả `toString()` như hàm gốc.

Giới hạn: không có kết nối WebRTC thật nào, nên gọi video P2P không chạy (dịch vụ có TURN qua TCP vẫn có thể chạy qua proxy); sự kiện ứng viên giả có `isTrusted` là `false`; `getStats()` không có ứng viên giả; trang thử kết nối STUN thật rồi chờ phản hồi có thể nhận ra.

DNS: nhân chuyển nguyên tên miền cho proxy, không tự phân giải (đã kiểm bằng net-log). Cầu proxy gửi địa chỉ dạng `socks5h://` cho proxy SOCKS5 để proxy tự phân giải cả với trang `http://`.

## Cookie và extension

**Nhập cookie.** Bấm nút "Cookie" trên dòng hồ sơ, rồi dán JSON (kiểu xuất của các extension quản lý cookie) hoặc nội dung Netscape `cookies.txt`, hoặc chọn file. Giới hạn 5 MB và 10.000 cookie mỗi lần nhập.

Nếu hồ sơ chưa chạy, app tự mở ẩn hồ sơ qua đúng proxy của nó, nhập xong rồi đóng lại. Proxy chết thì app báo lỗi chứ không bao giờ mở trực tiếp không qua proxy. Cookie phiên (không có hạn) chỉ nhập được khi hồ sơ đang chạy, vì đóng nhân là mất; khi hồ sơ chưa chạy, các cookie này bị bỏ qua và được báo trong kết quả.

**Xuất cookie.** Ra một file JSON, bạn tự chọn chỗ lưu. File này chứa phiên đăng nhập, ai có file là vào được tài khoản: hãy giữ như giữ mật khẩu.

**Extension.** Thêm từ thư mục đã giải nén hoặc từ file `.crx` / `.zip` trong "Nhóm, proxy, extension". Gán theo nhóm ngay tại đó, gán riêng cho từng hồ sơ trong form hồ sơ. Thay đổi có hiệu lực từ lần khởi động hồ sơ sau.

App sao chép extension vào thư mục dữ liệu của mình và không kiểm tra chữ ký của file `.crx`, nên chỉ thêm extension từ nguồn bạn tin. File `.crx` giữ nguyên ID gốc của extension, vì vậy dữ liệu (ví dụ ví tiền mã hoá) gắn theo ID không bị đổi.

**Cập nhật extension.** Nút "Cập nhật" ở trang Extension nhận file `.crx`/`.zip` hoặc thư mục bản mới và thay file ngay trong thư mục cũ của extension. Đường dẫn không đổi, và app gắn lại khoá (`key`) cũ vào manifest (hoặc bỏ khoá của bản mới nếu bản cũ không có), nên ID extension, dữ liệu của nó trong từng hồ sơ và việc gán đều giữ nguyên. File `.crx` mang khoá khác khoá cũ bị từ chối. Không cập nhật được khi có hồ sơ đang chạy dùng extension đó; trong lúc thay file, hồ sơ dùng nó chưa mở được.

Giới hạn: chưa tải extension thẳng từ Chrome Web Store, chưa tự kiểm tra bản mới của extension, chưa thử trên Windows.

## API cục bộ, CLI và MCP

**API.** API chạy ngay trong app, nên chỉ hoạt động khi app đang mở, tại `http://127.0.0.1:47800` (chỉ nghe trên máy bạn). Mọi request cần header `Authorization: Bearer <token>`. Token nằm ở file `api-token` trong thư mục dữ liệu của app (nút "Hiện file token" ở cuối cửa sổ). Ai đọc được file này là điều khiển được mọi hồ sơ và lấy được cookie: giữ như mật khẩu. Muốn đổi token, xoá file rồi mở lại app. API cũng từ chối request có `Host` hoặc `Origin` lạ.

| Phương thức và đường dẫn | Việc làm |
|---|---|
| `GET /v1/info` | Trạng thái nhân, phiên bản API |
| `GET /v1/profiles` (`?search=`, `?groupId=` hoặc `none`) | Liệt kê hồ sơ |
| `POST /v1/profiles` | Tạo hồ sơ |
| `GET /v1/profiles/:id` | Xem một hồ sơ |
| `PATCH /v1/profiles/:id` | Sửa hồ sơ |
| `DELETE /v1/profiles/:id` | Xoá hồ sơ (phải dừng trước) |
| `POST /v1/profiles/:id/start` | Khởi động, trả `cdpUrl`; thân `{"headless": true}` để chạy ẩn; đang chạy thì trả phiên hiện có |
| `POST /v1/profiles/:id/stop` | Dừng |
| `POST /v1/profiles/:id/fingerprint/measure` | Đo những gì trang web thấy (GPU, CPU, RAM, User-Agent…), mở ẩn nhân vài giây |
| `POST /v1/profiles/:id/fingerprint/regenerate` | Đổi seed: GPU, CPU, RAM và các nhiễu đổi theo |
| `GET /v1/profiles/:id/cookies` | Xuất cookie |
| `POST /v1/profiles/:id/cookies` | Nhập cookie (thân `{"text": "..."}` hoặc `{"cookies": [...]}`) |
| `GET /v1/groups`, `GET /v1/proxies` | Liệt kê nhóm, proxy |
| `POST /v1/proxies/:id/check` | Kiểm tra proxy |
| `GET /v1/captcha/balance` | Số dư CapMonster (key nhập trong app: Cài đặt → CapMonster) |
| `POST /v1/captcha/solve` | Giải captcha qua CapMonster: thân `{"task": {...}, "timeoutMs": 120000}`; trả `{taskId, solution, cost}` |

```sh
T=$(cat "$HOME/Library/Application Support/Browser Fingerprint/api-token")
curl -s -X POST -H "Authorization: Bearer $T" -H 'Content-Type: application/json' \
  -d '{"headless": true}' http://127.0.0.1:47800/v1/profiles/<mã>/start
# -> {"cdpUrl":"ws://127.0.0.1:.../devtools/browser/...", ...}
```

Nối Playwright vào trình duyệt đó:

```js
const browser = await chromium.connectOverCDP(cdpUrl);
```

**CLI.** Lệnh `bf` nằm sẵn trong app, không cần cài thêm (app phải đang mở):

```sh
BF="/Applications/Browser Fingerprint.app/Contents/MacOS/bf"
"$BF" list
```

Có thể đặt alias `alias bf='"/Applications/Browser Fingerprint.app/Contents/MacOS/bf"'`. Các lệnh:

- `info`, `list`, `show <mã>`, `create <tên>`, `update <mã>`, `delete <mã>`
- `start <mã> [--headless]` (in địa chỉ CDP), `stop <mã>`
- `cookies export <mã> [-o <file>]`, `cookies import <mã> <file>`. Không có `-o`, `cookies export` in phiên đăng nhập (cookie) ra terminal; nên dùng `-o` (file chỉ chủ máy đọc được, quyền 0600)
- `groups`, `proxies`, `proxy check <mã proxy>`
- `captcha balance`, `captcha solve '<task JSON>'|@file [--timeout <giây>]` (in lời giải)
- `--json` để in JSON, `--help` để xem đầy đủ tuỳ chọn

Khi chạy từ trong app bản beta, `bf` tự nhắm tới bản beta (cổng 47801 và token của nó), trừ khi bạn đặt `BF_API_PORT` hoặc `BF_API_TOKEN_FILE`.

```sh
CDP=$("$BF" start <mã> --headless)
```

**MCP.** Cho Claude Code dùng các thao tác trên qua MCP (stdio):

```sh
claude mcp add browser-fingerprint -- "/Applications/Browser Fingerprint.app/Contents/MacOS/bf" mcp
```

14 công cụ: `list_profiles`, `get_profile`, `create_profile`, `update_profile`, `delete_profile`, `start_profile`, `stop_profile`, `import_cookies`, `export_cookies`, `list_groups`, `list_proxies`, `check_proxy`, `captcha_balance`, `solve_captcha`. `delete_profile` xoá vĩnh viễn hồ sơ và dữ liệu của nó; `update_profile` đổi được cả `proxyId`. Cả hai nằm trong tầm tay của trợ lý nào bạn gắn MCP vào.

Về cookie và độ tin cậy: kết quả của công cụ MCP không bao giờ chứa giá trị cookie. Nhưng `cdpUrl` (do `list_profiles`, `get_profile`, `start_profile` trả về) cho phép ai cầm nó điều khiển hoàn toàn trình duyệt của hồ sơ đó và đọc cookie của nó, nên chỉ gắn MCP server này vào trợ lý bạn tin tưởng. Địa chỉ CDP của một hồ sơ đang chạy không có xác thực: mọi tiến trình trên máy đều nối được vào nó trong lúc hồ sơ chạy (điều này đúng từ giai đoạn 1, dù có dùng API hay không).

**Thư mục file của MCP.** `import_cookies` và `export_cookies` chỉ đọc và ghi trong một thư mục duy nhất, mặc định là `mcp-files` cạnh file token (ví dụ `~/Library/Application Support/Browser Fingerprint/mcp-files` trên macOS); đặt `BF_MCP_FILE_DIR` (đường dẫn tuyệt đối) để dùng thư mục khác. Thư mục được tạo khi dùng lần đầu với quyền 0700. Hai công cụ nhận một tên file (`fileName`: 1 đến 100 ký tự gồm chữ, số, `.`, `-`, `_`, không bắt đầu hoặc kết thúc bằng dấu chấm), không nhận đường dẫn. `export_cookies` tạo file mới (0600) và không bao giờ ghi đè; `import_cookies` không đọc file là liên kết (symlink). Muốn nhập một file cookie qua MCP, bạn tự chép file vào thư mục này trước rồi đưa tên file cho trợ lý.

**Biến môi trường.** `BF_API=0` tắt API khi mở app; `BF_API_PORT` đổi cổng (app, CLI và MCP phải dùng cùng cổng); `BF_API_TOKEN_FILE` trỏ CLI và MCP tới file token khác; `BF_MCP_FILE_DIR` đổi thư mục file của MCP. Nếu cổng đã bị chương trình khác dùng, app vẫn mở bình thường và báo lỗi ở cuối cửa sổ.

Giới hạn: không có HTTPS (chỉ nghe trên 127.0.0.1), một token cho mọi quyền, API không tạo, sửa, xoá nhóm, proxy hay extension, chưa thử trên Windows.

## CapMonster (giải captcha)

API key nhập ở trang Cài đặt, lưu mã hoá trong cơ sở dữ liệu của app; không route, lệnh hay công cụ nào trả key ra.

- **Trong hồ sơ:** nút "Cài extension" tải gói extension Chrome chính thức (`https://zenno.link/chrome-actual-build`, hiện dẫn tới Google Drive) vào thư viện extension. Extension được nhận ra theo nội dung (tên có "CapMonster" và có `defaultSettings.json`), nên gói thêm tay cũng được. Mỗi lần mở hồ sơ có gán extension này, app ghi key vào `clientKey` trong `defaultSettings.json` của nó (cách CapMonster hướng dẫn cho tự động hoá). Extension đọc file này mỗi lần khởi động, nhưng giá trị người dùng tự lưu trong popup (storage của hồ sơ) được ưu tiên hơn.
- **Cho script:** `solve` gọi `createTask`, rồi hỏi `getTaskResult` mỗi 3 giây, chờ mặc định 120 giây (10–280). `task` truyền nguyên theo [tài liệu API của CapMonster](https://docs.capmonster.cloud/docs/api/methods/create-task), ví dụ:

```sh
"$BF" captcha solve '{"type":"TurnstileTask","websiteURL":"https://example.com","websiteKey":"0x4AAAA..."}'
```

Giới hạn: lệnh gọi API CapMonster đi bằng IP thật của máy (không qua proxy của hồ sơ; task nào cần proxy thì tự điền các trường proxy trong task); key nằm dạng chữ trong `defaultSettings.json` trong thư mục extension của app (xoá key trong Cài đặt thì app xoá luôn ở đó); gói tải về chỉ được kiểm là zip có đúng tên và file cài đặt của CapMonster, không kiểm chữ ký hay mã băm; tối đa 10 lượt giải chạy cùng lúc; gói extension của CapMonster không nằm trong repo.

## Giới hạn đã biết

- Nhân là bản dựng của bên thứ ba, mã nguồn bản vá được công bố chậm khoảng một tháng. Không dùng các hồ sơ này cho ví tiền mã hoá giá trị cao.
- Bản Windows 2.0 được build và chạy test tự động trên GitHub Actions (`.github/workflows/windows-build.yml`) nhưng chưa được chạy thử trên máy Windows thật; nâng cấp từ 1.x có thể phải nhập lại mật khẩu proxy và key CapMonster.
- Giai đoạn 2 (tạo hồ sơ hàng loạt, nhập danh sách proxy, kiểm tra proxy, múi giờ và ngôn ngữ theo proxy) đã xây dựng xong. Giai đoạn 3 (nhập và xuất cookie, thư viện extension gán theo nhóm hoặc theo hồ sơ) và giai đoạn 4 (API cục bộ, CLI, MCP) cũng đã xong.

Việc tuân thủ điều khoản dịch vụ của từng nền tảng là trách nhiệm của người dùng.

## Giấy phép

Mã nguồn trong repo này phát hành theo giấy phép [MIT](LICENSE). Nhân trình duyệt (fingerprint-chromium) không nằm trong repo; app tải nó về từ nơi phát hành của tác giả nhân, và nó theo giấy phép riêng của dự án đó.
