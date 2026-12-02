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
