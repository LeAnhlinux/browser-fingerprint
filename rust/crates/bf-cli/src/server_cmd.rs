//! `bf server run | set-password | token`: máy chủ Browser Fingerprint không giao diện cho Linux.
// Trên hệ khác Linux module vẫn được biên dịch (để kiểm tra kiểu) nhưng không được gọi.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
use bf_api::server_config::ServerConfig;
use bf_api::token::{read_token, token_path};
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
enum Cmd {
    Run { config: Option<PathBuf> },
    SetPassword { config: Option<PathBuf> },
    Token { show: bool, config: Option<PathBuf> },
}

const USAGE: &str = "Cách dùng: bf server run [--config <file>] | set-password [--config <file>] | token [--show] [--config <file>]";

fn parse(args: &[String]) -> Result<Cmd, String> {
    let sub = args.first().ok_or(USAGE)?;
    let (mut config, mut show) = (None, false);
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => config = Some(PathBuf::from(it.next().ok_or("--config cần một đường dẫn")?)),
            "--show" if sub == "token" => show = true,
            other => return Err(format!("Tham số không hợp lệ: {other}. {USAGE}")),
        }
    }
    match sub.as_str() {
        "run" => Ok(Cmd::Run { config }),
        "set-password" => Ok(Cmd::SetPassword { config }),
        "token" => Ok(Cmd::Token { show, config }),
        other => Err(format!("Lệnh server không hợp lệ: {other}. {USAGE}")),
    }
}

fn load_config(path: &Option<PathBuf>) -> Result<ServerConfig, String> {
    ServerConfig::load(path.as_deref(), &|k| std::env::var(k).ok())
}

/// Trả mã thoát: 0 thành công, 1 lỗi, 2 sai cách dùng.
pub fn main(args: &[String]) -> i32 {
    let cmd = match parse(args) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(std::io::stderr().lock(), "Lỗi: {e}");
            return 2;
        }
    };
    let res = match cmd {
        Cmd::Run { config } => load_config(&config).and_then(|cfg| {
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())?;
            rt.block_on(run(cfg))
        }),
        Cmd::SetPassword { config } => load_config(&config).and_then(|cfg| set_password(&cfg)),
        Cmd::Token { show, config } => load_config(&config).and_then(|cfg| token(&cfg, show)),
    };
    match res {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(std::io::stderr().lock(), "Lỗi: {e}");
            1
        }
    }
}

fn token(cfg: &ServerConfig, show: bool) -> Result<(), String> {
    let path = token_path(&cfg.data_dir);
    let line = if show { read_token(&path)? } else { path.display().to_string() };
    let _ = writeln!(std::io::stdout().lock(), "{line}");
    Ok(())
}

/// Con trỏ tới termios gốc cho trình xử lý tín hiệu (chỉ dùng thao tác async-signal-safe).
static SAVED_TERMIOS: AtomicPtr<libc::termios> = AtomicPtr::new(std::ptr::null_mut());

extern "C" fn restore_and_reraise(sig: libc::c_int) {
    let p = SAVED_TERMIOS.load(Ordering::SeqCst);
    // SAFETY: chỉ gọi tcsetattr/write/signal/raise (async-signal-safe); p trỏ tới termios còn sống cho tới khi guard drop.
    unsafe {
        if !p.is_null() {
            libc::tcsetattr(0, libc::TCSANOW, p);
        }
        libc::write(2, b"\n".as_ptr().cast(), 1);
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

/// Tắt echo của TTY; khôi phục khi drop và cả khi nhận SIGINT/SIGTERM (xử lý rồi bắn lại tín hiệu).
struct NoEcho {
    old_int: libc::sighandler_t,
    old_term: libc::sighandler_t,
}

impl NoEcho {
    fn new() -> Option<NoEcho> {
        // SAFETY: termios là struct thuần C; tcgetattr/tcsetattr chỉ ghi vào bộ nhớ ta cấp, fd 0 là stdin.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) != 0 {
                return None;
            }
            let saved = Box::into_raw(Box::new(t));
            SAVED_TERMIOS.store(saved, Ordering::SeqCst);
            let h = restore_and_reraise as extern "C" fn(libc::c_int) as libc::sighandler_t;
            let guard = NoEcho { old_int: libc::signal(libc::SIGINT, h), old_term: libc::signal(libc::SIGTERM, h) };
            t.c_lflag &= !libc::ECHO;
            if libc::tcsetattr(0, libc::TCSANOW, &t) != 0 {
                return None; // guard drop khôi phục handler và giải phóng bộ nhớ
            }
            Some(guard)
        }
    }
}

impl Drop for NoEcho {
    fn drop(&mut self) {
        // SAFETY: p do NoEcho::new cấp bằng Box::into_raw; đặt lại null trước khi giải phóng.
        unsafe {
            let p = SAVED_TERMIOS.swap(std::ptr::null_mut(), Ordering::SeqCst);
            if !p.is_null() {
                libc::tcsetattr(0, libc::TCSANOW, p);
                drop(Box::from_raw(p));
            }
            libc::signal(libc::SIGINT, self.old_int);
            libc::signal(libc::SIGTERM, self.old_term);
        }
    }
}

/// Đọc một dòng từ stdin; nếu là TTY thì tắt echo trong lúc nhập.
fn read_secret_line(prompt: &str, tty: bool) -> Result<String, String> {
    let stdin = std::io::stdin();
    let mut line = String::new();
    let read = if tty {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        let guard = NoEcho::new();
        let r = stdin.lock().read_line(&mut line);
        drop(guard);
        eprintln!();
        r
    } else {
        stdin.lock().read_line(&mut line)
    };
    read.map_err(|e| format!("Không đọc được mật khẩu: {e}"))?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

fn set_password(cfg: &ServerConfig) -> Result<(), String> {
    std::fs::create_dir_all(&cfg.data_dir).map_err(|e| e.to_string())?;
    let tty = std::io::stdin().is_terminal();
    let pw = read_secret_line("Mật khẩu mới: ", tty)?;
    if tty {
        let again = read_secret_line("Nhập lại mật khẩu: ", tty)?;
        if pw != again {
            return Err("Hai lần nhập mật khẩu không khớp".into());
        }
    }
    bf_api::webauth::set_password(&cfg.data_dir, &pw)?;
    eprintln!("Đã đặt mật khẩu giao diện web");
    Ok(())
}

async fn run(cfg: ServerConfig) -> Result<(), String> {
    // Đăng ký tín hiệu trước khi dựng Core: SIGTERM lúc khởi động được giữ lại và xử lý bằng tắt gọn bên dưới.
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let mut int = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&cfg.data_dir).map_err(|e| e.to_string())?;
    let secrets = bf_core::secrets::OsCrypt::for_app("Browser Fingerprint", &cfg.data_dir, true).map_err(|e| e.to_string())?;
    let mut opts = bf_core::facade::CoreOptions::new(cfg.data_dir.clone(), Arc::new(secrets));
    opts.force_headless = true;
    let core = bf_core::Core::new(opts).map_err(|e| e.to_string())?;
    core.init().await;
    let token = match bf_api::token::load_or_create_token(&token_path(&cfg.data_dir)) {
        Ok(t) => t,
        Err(e) => {
            core.shutdown().await;
            return Err(e);
        }
    };
    let server = match bf_api::web::start_web_server(bf_api::web::WebServerOptions {
        core: core.clone(),
        token,
        port: Some(cfg.port),
        public_host: cfg.public_host.clone(),
        data_dir: cfg.data_dir.clone(),
        assets: assets(),
    })
    .await
    {
        Ok(s) => s,
        Err(e) => {
            core.shutdown().await;
            return Err(e);
        }
    };
    eprintln!(
        "Browser Fingerprint Server đang chạy ở http://127.0.0.1:{}{}",
        server.port,
        cfg.public_host.as_ref().map(|h| format!(" (công khai: https://{h})")).unwrap_or_default()
    );
    if !bf_api::webauth::password_set(&cfg.data_dir) {
        eprintln!("Chưa đặt mật khẩu giao diện web: chạy `bf server set-password`");
    }
    tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
    server.close().await;
    core.shutdown().await;
    Ok(())
}

#[cfg(not(feature = "embed-ui"))]
fn assets() -> Arc<dyn bf_api::web::WebAssets> {
    Arc::new(bf_api::web::NoAssets)
}

#[cfg(feature = "embed-ui")]
fn assets() -> Arc<dyn bf_api::web::WebAssets> {
    Arc::new(Embedded)
}

#[cfg(feature = "embed-ui")]
#[derive(rust_embed::RustEmbed)]
#[folder = "../../../packages/ui/dist-web"]
struct Ui;

#[cfg(feature = "embed-ui")]
struct Embedded;

#[cfg(feature = "embed-ui")]
impl bf_api::web::WebAssets for Embedded {
    fn get(&self, path: &str) -> Option<(std::borrow::Cow<'static, [u8]>, &'static str)> {
        let p = if path.is_empty() { "index.html" } else { path };
        Ui::get(p).map(|f| (f.data, mime(p)))
    }
}

/// Content-type theo đuôi file (không phân biệt hoa thường).
#[cfg_attr(not(feature = "embed-ui"), allow(dead_code))]
fn mime(p: &str) -> &'static str {
    match p.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "json" | "map" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mime_by_extension() {
        assert_eq!(mime("a/b.JS"), "text/javascript; charset=utf-8");
        assert_eq!(mime("x.woff"), "font/woff");
        assert_eq!(mime("x.jpeg"), "image/jpeg");
        assert_eq!(mime("x.wasm"), "application/wasm");
        assert_eq!(mime("x.bin"), "application/octet-stream");
        assert_eq!(mime("noext"), "application/octet-stream");
    }

    #[test]
    fn parse_args() {
        assert_eq!(parse(&["run".into()]).unwrap(), Cmd::Run { config: None });
        assert_eq!(parse(&["run".into(), "--config".into(), "/x.toml".into()]).unwrap(), Cmd::Run { config: Some("/x.toml".into()) });
        assert_eq!(parse(&["set-password".into()]).unwrap(), Cmd::SetPassword { config: None });
        assert_eq!(parse(&["token".into(), "--show".into()]).unwrap(), Cmd::Token { show: true, config: None });
        assert!(parse(&[]).is_err());
        assert!(parse(&["run".into(), "--bad".into()]).is_err());
        assert!(parse(&["run".into(), "--show".into()]).is_err());
        assert!(parse(&["run".into(), "--config".into()]).is_err());
    }
}
