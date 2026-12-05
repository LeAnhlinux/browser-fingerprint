# Kiểm thử Playwright cho `bf server`

Chạy bộ kiểm thử `playwright-core` (`connectOverCDP`) trên một hồ sơ headless, qua hai đường:
`direct` (`cdpUrl` do `/v1/profiles/:id/start` trả về) và `proxy` (`ws://127.0.0.1:47800/v1/profiles/<id>/cdp` kèm header token).

```bash
pnpm install --ignore-workspace --frozen-lockfile
BF_TOKEN="$(sudo -u bf bf server token --show)" node run.mjs
```

Biến môi trường: `BF_TOKEN` (bắt buộc), `BF_API` (mặc định `http://127.0.0.1:47800`),
`BF_KNOWN_LIMITS` (danh sách `route:tên kiểm thử` phân cách bằng dấu phẩy, chấp nhận FAIL; mặc định rỗng).
Thoát mã khác 0 nếu có kiểm thử FAIL ngoài danh sách giới hạn. Engine phải được cài sẵn.
