# Bộ test hộp đen `contract/`

Chạy cùng một bộ test HTTP lên bất kỳ "target" nào (mặc định là bản Rust `bf-serve`).

## Giao thức target

Target được khởi chạy qua biến `BF_CONTRACT_TARGET`, là một câu lệnh có hai chỗ giữ chỗ `{dataDir}` và `{port}`.
Mặc định: `rust/target/debug/bf-serve --data-dir {dataDir} --port {port}`.

Mọi target phải:

- Nhận `--data-dir <thư mục>` và `--port <cổng>` (`0` = để hệ điều hành chọn).
- Từ chối chạy nếu không có biến môi trường `BF_TEST_SECRETS=1`.
- Từ chối chạy khi `--data-dir` trùng thư mục dữ liệu thật của app (lỗi `bf-serve không được chạy trên thư mục dữ liệu thật của app`); kiểm tra này diễn ra trước khi mở bất kỳ dữ liệu nào.
- Dùng SecretBox test: mã hoá = `t1:` + base64(utf8). Giải mã chuỗi có tiền tố khác thì lỗi "Không giải mã được".
- Ghi token (64 ký tự hex + xuống dòng) vào `<dataDir>/api-token`, quyền 0600 trên Unix, trước khi in `READY`.
- In đúng một dòng stdout `READY <port>` khi đã sẵn sàng (cổng thật đang nghe).
- Tôn trọng các biến môi trường `BF_ENGINES_DIR`, `BF_IP_LOOKUP_URL`, `BF_CAPMONSTER_BASE_URL`.
- Thoát với mã 0 khi nhận SIGTERM/SIGINT, sau khi đã đóng sạch.

## Cách chạy

- `pnpm contract` (build `bf-api`, `bf-cli` và example `seed_db` rồi chạy toàn bộ bộ test).
- `BF_CONTRACT_ENGINES_DIR=$PWD/.engines pnpm contract` để bật các ca dùng nhân thật (cần thư mục nhân đã tải).
- Cần `cargo` trong PATH: dữ liệu mẫu do `cargo run -p bf-core --example seed_db` ghi.

## Biến môi trường

- `BF_CONTRACT_TARGET`: lệnh khởi chạy `bf-serve` (xem trên).
- `BF_CONTRACT_CLI`: lệnh chạy CLI `bf` cho `test/cli.test.ts`. Mặc định `rust/target/debug/bf`.
- `BF_CONTRACT_MCP`: lệnh chạy máy chủ MCP stdio cho `test/mcp.test.ts`. Mặc định `rust/target/debug/bf mcp`.
