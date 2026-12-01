use bf_core::secrets::{OsCrypt, SecretBox};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Golden {
    plain: String,
    cipher_b64: String,
    password: Option<String>,
}

#[test]
fn decrypts_real_electron_macos_ciphertext_and_back() {
    let g: Golden = serde_json::from_str(include_str!("fixtures/secrets-macos.json")).unwrap();
    let c = OsCrypt::from_password(g.password.unwrap().as_bytes());
    assert_eq!(c.decrypt(&g.cipher_b64).unwrap(), g.plain);
    // CBC với IV cố định: bản Rust mã hoá ra đúng từng byte như Electron.
    assert_eq!(c.encrypt(&g.plain).unwrap(), g.cipher_b64);
}

/// Windows: CI sinh bản mã bằng Electron ngay trên máy chạy rồi đặt GOLDEN_FILE và GOLDEN_USER_DATA.
#[cfg(windows)]
#[test]
fn decrypts_real_electron_windows_ciphertext() {
    let (Ok(file), Ok(ud)) = (std::env::var("GOLDEN_FILE"), std::env::var("GOLDEN_USER_DATA")) else {
        assert!(std::env::var_os("CI").is_none(), "thiếu GOLDEN_FILE/GOLDEN_USER_DATA trên CI: bước sinh bản mã Electron chưa chạy");
        eprintln!("bỏ qua: không có GOLDEN_FILE");
        return;
    };
    let g: Golden = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let c = OsCrypt::for_app("BF Golden Test", std::path::Path::new(&ud), false).unwrap();
    assert_eq!(c.decrypt(&g.cipher_b64).unwrap(), g.plain);
    let back = c.encrypt("ngược lại").unwrap();
    assert_eq!(c.decrypt(&back).unwrap(), "ngược lại");
}
