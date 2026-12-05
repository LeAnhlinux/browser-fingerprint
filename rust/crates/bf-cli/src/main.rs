//! Lệnh `bf`: điều khiển app Browser Fingerprint đang mở qua API cục bộ. `bf mcp` chạy máy chủ MCP qua stdio.
use bf_api::cli::{run_cli, write_private_file, CliIo};
use bf_api::client::client_from_env;
use std::io::Write;

#[cfg(all(feature = "server", unix))]
mod server_cmd;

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

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // `bf server` cần runtime đa luồng và tự dựng runtime riêng; các lệnh còn lại giữ current_thread như cũ.
    if argv.first().map(String::as_str) == Some("server") {
        #[cfg(all(feature = "server", target_os = "linux"))]
        std::process::exit(server_cmd::main(&argv[1..]));
        #[cfg(not(all(feature = "server", target_os = "linux")))]
        {
            let _ = writeln!(std::io::stderr().lock(), "Lệnh server chỉ có trong bản Browser Fingerprint Server cho Linux");
            std::process::exit(2);
        }
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("không dựng được runtime");
    rt.block_on(client_main(argv));
}

async fn client_main(argv: Vec<String>) {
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
