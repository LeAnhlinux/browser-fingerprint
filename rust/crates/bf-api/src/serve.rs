//! Dựng Core và API HTTP không cần app, cho bộ test hộp đen. Không bao giờ dùng với dữ liệu thật.
use crate::core_impl::CoreApi;
use crate::server::{start_api_server, ApiServer, ApiServerOptions};
use crate::token::{default_data_dir, normalize_lexical, load_or_create_token, token_path};
use base64::Engine;
use bf_core::error::{CoreError, Result as CoreResult};
use bf_core::facade::CoreOptions;
use bf_core::secrets::SecretBox;
use bf_core::Core;
use std::path::Path;
use std::sync::Arc;

/// Mã hoá chỉ dùng cho test: để hai bản Node và Rust đọc được dữ liệu mẫu của nhau.
pub struct TestSecrets;
impl SecretBox for TestSecrets {
    fn encrypt(&self, plain: &str) -> CoreResult<String> {
        Ok(format!("t1:{}", base64::engine::general_purpose::STANDARD.encode(plain.as_bytes())))
    }
    fn decrypt(&self, cipher: &str) -> CoreResult<String> {
        let bad = || CoreError::user("Không giải mã được");
        let b64 = cipher.strip_prefix("t1:").ok_or_else(bad)?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|_| bad())?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

pub struct ServeHandle {
    pub port: u16,
    server: ApiServer,
    core: Arc<Core>,
}

impl ServeHandle {
    pub async fn close(self) {
        self.server.close().await;
        self.core.shutdown().await;
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| normalize_lexical(&std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()));
    norm(a) == norm(b)
}

pub async fn serve(data_dir: &Path, port: u16, env: &dyn Fn(&str) -> Option<String>) -> Result<ServeHandle, String> {
    if env("BF_TEST_SECRETS").as_deref() != Some("1") {
        return Err("bf-serve chỉ dùng cho test: cần BF_TEST_SECRETS=1".into());
    }
    // Kiểm trước khi mở bất kỳ dữ liệu nào.
    if same_dir(data_dir, &default_data_dir()) {
        return Err("bf-serve không được chạy trên thư mục dữ liệu thật của app".into());
    }
    let mut opts = CoreOptions::new(data_dir.to_path_buf(), Arc::new(TestSecrets));
    opts.engines_dir = env("BF_ENGINES_DIR").filter(|v| !v.is_empty()).map(Into::into);
    opts.lookup_url = env("BF_IP_LOOKUP_URL").filter(|v| !v.is_empty());
    opts.capmonster_base_url = env("BF_CAPMONSTER_BASE_URL").filter(|v| !v.is_empty());
    let core = Core::new(opts).map_err(|e| e.to_string())?;
    core.init().await;
    let token = match load_or_create_token(&token_path(data_dir)) {
        Ok(t) => t,
        Err(e) => {
            core.shutdown().await;
            return Err(e);
        }
    };
    match start_api_server(ApiServerOptions { public_host: None, core: Arc::new(CoreApi(core.clone())), token, port: Some(port), on_error: None }).await {
        Ok(server) => Ok(ServeHandle { port: server.port, server, core }),
        Err(e) => {
            core.shutdown().await;
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_dir_sees_through_dotdot() {
        let real = default_data_dir();
        let sneaky = real.join("x").join("..");
        assert!(same_dir(&sneaky, &real));
        assert!(same_dir(&real.join("."), &real));
        assert!(!same_dir(&real.join("other"), &real));
    }

    #[tokio::test]
    async fn serve_refuses_dotdot_path_to_real_dir() {
        let sneaky = default_data_dir().join("x").join("..");
        let env = |k: &str| (k == "BF_TEST_SECRETS").then(|| "1".to_string());
        let r = serve(&sneaky, 0, &env).await;
        assert!(r.err().is_some_and(|e| e.contains("thư mục dữ liệu thật")));
    }
}
