//! bf-serve: Core và API HTTP cho bộ test hộp đen contract/. Chỉ chạy với BF_TEST_SECRETS=1.
use bf_api::serve::serve;
use std::io::Write;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let data_dir = arg(&args, "--data-dir");
    let port = arg(&args, "--port").unwrap_or_else(|| "0".into()).parse::<u16>();
    let (Some(data_dir), Ok(port)) = (data_dir, port) else {
        eprintln!("Cách dùng: bf-serve --data-dir <thư mục> --port <cổng>");
        std::process::exit(2);
    };
    let env = |k: &str| std::env::var(k).ok();
    let h = match serve(std::path::Path::new(&data_dir), port, &env).await {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    println!("READY {}", h.port);
    let _ = std::io::stdout().flush();
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM");
        tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
    h.close().await;
    std::process::exit(0);
}
