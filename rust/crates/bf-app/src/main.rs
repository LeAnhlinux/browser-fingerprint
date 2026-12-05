// Không bật cửa sổ console trên Windows bản phát hành.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod beta;
mod commands;

use bf_api::core_impl::CoreApi;
use bf_api::server::{start_api_server, ApiServer, ApiServerOptions};
use bf_api::token::{load_or_create_token, token_path};
use bf_api::variant::Variant;
use bf_core::facade::CoreOptions;
use bf_core::secrets::OsCrypt;
use bf_core::Core;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

pub struct AppState {
    pub core: Arc<Core>,
    pub variant: Variant,
    pub data_dir: PathBuf,
    pub api: Mutex<commands::ApiStatus>,
    pub api_server: tokio::sync::Mutex<Option<ApiServer>>,
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

/// API cục bộ là phần thêm: hỏng thì app vẫn chạy và giao diện báo lý do.
async fn start_api(state: &AppState) {
    if env("BF_API").as_deref() == Some("0") {
        return;
    }
    let port = match env("BF_API_PORT") {
        None => Ok(state.variant.default_port()),
        Some(raw) => raw.parse::<u16>().ok().filter(|p| *p >= 1).ok_or_else(|| "BF_API_PORT không hợp lệ".to_string()),
    };
    let mut st = commands::ApiStatus { enabled: true, running: false, port: *port.as_ref().unwrap_or(&state.variant.default_port()), error: None };
    let result = async {
        let port = port?;
        let token = load_or_create_token(&token_path(&state.data_dir))?;
        let on_error: Arc<dyn Fn(bf_api::server::ErrorInfo) + Send + Sync> = Arc::new(|info| eprintln!("[api] 500 {} {} {}", info.method, info.route, info.name));
        start_api_server(ApiServerOptions { public_host: None, core: Arc::new(CoreApi(state.core.clone())), token, port: Some(port), on_error: Some(on_error) }).await
    }
    .await;
    match result {
        Ok(server) => {
            st.running = true;
            st.port = server.port;
            *state.api_server.lock().await = Some(server);
        }
        Err(e) => st.error = Some(e),
    }
    *state.api.lock().unwrap_or_else(|e| e.into_inner()) = st;
}

fn create_window(app: &tauri::AppHandle) -> tauri::Result<()> {
    // Reopen có thể chen vào giữa `manage` và lần tạo cửa sổ đã xếp hàng: cửa sổ có rồi thì thôi.
    if app.get_webview_window("main").is_some() {
        return Ok(());
    }
    let title = app.config().product_name.clone().unwrap_or_else(|| "Browser Fingerprint".into());
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title(title)
        .inner_size(1200.0, 780.0)
        .min_inner_size(980.0, 620.0)
        // Cửa sổ app không điều hướng ra ngoài; liên kết http(s) mở bằng trình duyệt hệ thống.
        .on_navigation(|url| {
            let own = matches!(url.scheme(), "tauri") || url.host_str() == Some("tauri.localhost") || (cfg!(debug_assertions) && url.host_str() == Some("localhost"));
            if !own && matches!(url.scheme(), "http" | "https") {
                let _ = tauri_plugin_opener::open_url(url.as_str(), None::<&str>);
            }
            own
        })
        .build()?;
    // macOS: đóng cửa sổ thì huỷ luôn WebView (giải phóng các tiến trình WebKit); app và hồ sơ vẫn chạy,
    // bấm Dock để dựng lại cửa sổ. Không còn prevent_close/hide.
    Ok(())
}

/// Chạy ngoài luồng chính (trong tác vụ async), nên hộp thoại dùng `show` không chặn:
/// luồng chính vẫn chạy vòng lặp sự kiện để vẽ hộp thoại, và app thoát khi người dùng bấm OK.
fn fatal(app: &tauri::AppHandle, msg: String) {
    let h = app.clone();
    app.dialog().message(format!("Không khởi động được lõi ứng dụng: {msg}")).title("Không thể khởi động").kind(MessageDialogKind::Error).show(move |_| h.exit(1));
}

async fn init_app(handle: tauri::AppHandle, variant: Variant, data_dir: PathBuf) {
    // BF_DATA_DIR chỉ dành cho test và đo đạc: không bao giờ hỏi chép dữ liệu bản chính vào thư mục thử,
    // và hộp thoại Có/Không sẽ chặn khởi động của các script chạy tự động.
    if variant == Variant::Beta && env("BF_DATA_DIR").is_none() {
        beta::first_run(&handle, &data_dir).await;
    }
    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        return fatal(&handle, e.to_string());
    }
    // Bản chính tạo khoá khi cần. Trên Windows khoá nằm trong `Local State` của chính thư mục dữ liệu của bản đang chạy
    // nên bản beta tạo khoá không bao giờ đụng tới bản chính. Trên macOS khoá nằm ở Keychain dùng chung: bản beta không
    // được tạo khoá khi bản chính đã có dữ liệu (db.sqlite); cài đặt chỉ có beta thì vẫn phải tự khởi động được.
    let create = cfg!(windows) || variant == Variant::Main || !Variant::Main.data_dir().join("db.sqlite").exists();
    let secrets = match OsCrypt::for_app("Browser Fingerprint", &data_dir, create) {
        Ok(s) => Arc::new(s),
        Err(e) => return fatal(&handle, e.to_string()),
    };
    let mut opts = CoreOptions::new(data_dir.clone(), secrets);
    opts.engines_dir = env("BF_ENGINES_DIR").map(PathBuf::from);
    opts.lookup_url = env("BF_IP_LOOKUP_URL");
    let core = match Core::new(opts) {
        Ok(c) => c,
        Err(e) => return fatal(&handle, e.to_string()),
    };
    core.init().await;
    let state = AppState { core: core.clone(), variant, data_dir, api: Mutex::new(commands::ApiStatus::default_for(variant)), api_server: tokio::sync::Mutex::new(None) };
    start_api(&state).await;
    handle.manage(state);
    // Mỗi thay đổi của lõi báo cho giao diện tải lại.
    let mut rx = core.subscribe();
    let h = handle.clone();
    tauri::async_runtime::spawn(async move {
        while let Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) = rx.recv().await {
            let _ = h.emit("bf-change", ());
        }
    });
    // Cửa sổ tạo sau khi đã `manage`, nên lệnh luôn thấy AppState.
    let h = handle.clone();
    // BF_START_HIDDEN=1 chỉ có tác dụng khi BF_DATA_DIR cũng được đặt (hợp đồng test/đo đạc): không tạo cửa sổ lúc khởi
    // động, giống trạng thái sau khi người dùng đóng cửa sổ. Biến lạc trong môi trường dùng thật không thể ẩn cửa sổ.
    if env("BF_START_HIDDEN").as_deref() == Some("1") && env("BF_DATA_DIR").is_some() {
        return;
    }
    if let Err(e) = handle.run_on_main_thread(move || {
        if let Err(e) = create_window(&h) {
            fatal(&h, e.to_string());
        }
    }) {
        fatal(&handle, e.to_string());
    }
}

/// Cờ "đã dọn xong"; khoá giữ suốt lúc dọn nên người gọi thứ hai chờ rồi thấy cờ đã bật.
static SHUTDOWN_DONE: tokio::sync::Mutex<bool> = tokio::sync::Mutex::const_new(false);

/// Đường dọn duy nhất: đóng API, dừng mọi hồ sơ. An toàn khi gọi nhiều lần.
async fn shutdown(h: &tauri::AppHandle) {
    let mut done = SHUTDOWN_DONE.lock().await;
    if *done {
        return;
    }
    if let Some(state) = h.try_state::<AppState>() {
        let server = state.api_server.lock().await.take();
        if let Some(server) = server {
            server.close().await;
        }
        state.core.shutdown().await;
    }
    *done = true;
}

/// SIGTERM/SIGINT (Unix) hoặc Ctrl-C (Windows): dọn gọn rồi thoát.
async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else {
            // Không đăng ký được tín hiệu: vẫn phải để app chạy, không được coi là đã nhận tín hiệu thoát.
            std::future::pending::<()>().await;
            return;
        };
        tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn main() {
    // Runtime async của Tauri: 2 luồng worker (mặc định = số lõi) để bớt RAM; sống suốt vòng đời tiến trình.
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(16).enable_all().build().expect("không dựng được tokio runtime");
    tauri::async_runtime::set(runtime.handle().clone());
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::bf_call,
            commands::install_engine,
            commands::add_extension,
            commands::update_extension,
            commands::export_cookies,
            commands::api_status,
            commands::reveal_api_token
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let variant = Variant::from_identifier(&app.config().identifier);
            // BF_DATA_DIR chỉ dành cho test và đo đạc: không bao giờ đặt khi dùng thật.
            // BF_START_HIDDEN=1 (chỉ khi có BF_DATA_DIR, xem init_app): không tạo cửa sổ lúc khởi động.
            let data_dir = env("BF_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| variant.data_dir());
            // Không `block_on` ở đây: hộp thoại macOS cần vòng lặp sự kiện chính đang chạy.
            let init = tauri::async_runtime::spawn(init_app(handle.clone(), variant, data_dir));
            // Panic trong init_app không được im lặng: báo lỗi và thoát khi người dùng bấm OK.
            let h = handle.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = init.await {
                    fatal(&h, format!("khởi động bị lỗi nội bộ ({e})"));
                }
            });
            tauri::async_runtime::spawn(async move {
                wait_for_signal().await;
                shutdown(&handle).await;
                handle.exit(0);
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("không dựng được app Tauri");
    let _runtime = runtime;

    let mut quitting = false;
    app.run(move |handle, event| match event {
        // Thoát: đóng API rồi dừng mọi hồ sơ, xong mới thoát thật (như before-quit của bản Electron).
        RunEvent::ExitRequested { api, code, .. } if code.is_none() => {
            // Lần thoát thứ hai không được cắt ngang việc dừng gọn đang chạy.
            api.prevent_exit();
            // macOS: đóng cửa sổ cuối cùng cũng phát ExitRequested; app ở lại trong Dock, API và hồ sơ vẫn chạy.
            // Cmd+Q / Dock Quit đi thẳng tới Exit nên không vướng nhánh này.
            if cfg!(target_os = "macos") {
                return;
            }
            if !quitting {
                quitting = true;
                let h = handle.clone();
                tauri::async_runtime::spawn(async move {
                    shutdown(&h).await;
                    h.exit(0);
                });
            }
        }
        // macOS: Cmd+Q và Dock > Quit đi thẳng tới Exit mà không có ExitRequested; dọn nốt ở đây (không chạy lại nếu đã dọn).
        RunEvent::Exit => tauri::async_runtime::block_on(shutdown(handle)),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            if let Some(w) = handle.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            } else if handle.try_state::<AppState>().is_some() {
                // Cửa sổ đã bị huỷ: dựng lại (giao diện tải lại từ đầu). Chưa khởi tạo xong thì init_app sẽ tự tạo.
                let _ = create_window(handle);
            }
        }
        _ => {}
    });
}
