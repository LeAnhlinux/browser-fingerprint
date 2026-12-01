//! Lệnh `bf`: điều khiển app Browser Fingerprint đang mở qua API cục bộ. `bf mcp` chạy máy chủ MCP qua stdio.
use bf_api::cli::{run_cli, write_private_file, CliIo};
use bf_api::client::client_from_env;
use std::io::Write;

struct StdIo;

#[async_trait::async_trait]
impl CliIo for StdIo {
    fn out(&self, line: &str) {
        // Ống đã đóng (`bf list | head`): bỏ qua lỗi ghi, không panic.
        let _ = writeln!(std::io::stdout().lock(), "{line}");
    }
    fn err(&self, line: &str) {
        let _ = writeln!(std::io::stderr().lock(), "{line}");
    }
    async fn read_file(&self, path: &str) -> std::io::Result<String> {
        tokio::fs::read_to_string(path).await
    }
    // File cookie chứa phiên đăng nhập: luôn 0600, kể cả khi ghi đè file cũ.
    async fn write_file(&self, path: &str, data: &str) -> std::io::Result<()> {
        let (p, d) = (std::path::PathBuf::from(path), data.to_string());
        tokio::task::spawn_blocking(move || write_private_file(&p, &d)).await.map_err(std::io::Error::other)?
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let env = |k: &str| std::env::var(k).ok();
    if argv.first().map(String::as_str) == Some("mcp") {
        std::process::exit(bf_api::mcp::main_stdio(&env).await);
    }
    let client = match client_from_env(&env) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(std::io::stderr().lock(), "Lỗi: {e}");
            std::process::exit(2);
        }
    };
    std::process::exit(run_cli(&argv, &client, &StdIo).await);
}
