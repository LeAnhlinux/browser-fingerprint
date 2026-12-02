//! Ghi dữ liệu mẫu của bộ contract vào `<dataDir>/db.sqlite` (và manifest extension), in Fixture JSON ra stdout.
//! Chạy: cargo run -p bf-core --example seed_db -- <dataDir> [--proxy-http-port N] [--setting khoá=giá_trị]...
use bf_core::store::*;
use bf_core::types::*;
use std::path::PathBuf;

fn t1(s: &str) -> String {
    use base64::Engine;
    format!("t1:{}", base64::engine::general_purpose::STANDARD.encode(s))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let data_dir = PathBuf::from(args.next().expect("cần thư mục dữ liệu"));
    let mut http_port: i64 = 1;
    let mut settings: Vec<(String, String)> = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--proxy-http-port" => http_port = args.next().expect("thiếu cổng").parse().expect("cổng không hợp lệ"),
            "--setting" => {
                let kv = args.next().expect("thiếu khoá=giá_trị");
                let (k, v) = kv.split_once('=').expect("dạng khoá=giá_trị");
                settings.push((k.to_string(), v.to_string()));
            }
            other => panic!("tham số lạ: {other}"),
        }
    }
    std::fs::create_dir_all(&data_dir).expect("tạo thư mục dữ liệu");
    let ext_dir = data_dir.join("extensions").join("ext-mau");
    std::fs::create_dir_all(&ext_dir).expect("tạo thư mục extension");
    std::fs::write(ext_dir.join("manifest.json"), r#"{"manifest_version":3,"name":"Mẫu","version":"1.0"}"#).expect("ghi manifest");

    let store = Store::open(&data_dir.join("db.sqlite")).expect("mở db");
    let g = store.lock();
    let grp = g.create_group("Nhóm A").unwrap();
    let http = g
        .create_proxy(NewProxyRow { protocol: ProxyProtocol::Http, host: "127.0.0.1".into(), port: http_port, username: Some("u".into()), password_encrypted: Some(t1("p@ss:1")) })
        .unwrap();
    let socks = g.create_proxy(NewProxyRow { protocol: ProxyProtocol::Socks5, host: "proxy.example".into(), port: 1080, username: None, password_encrypted: None }).unwrap();
    let ext = g.create_extension(NewExtension { id: "ext-mau".into(), name: "Mẫu".into(), version: "1.0".into(), path: ext_dir.to_string_lossy().into_owned() }).unwrap();
    let a = g
        .create_profile(NewProfile {
            name: "Alpha".into(),
            group_id: Some(grp.id.clone()),
            proxy_id: Some(http.id.clone()),
            timezone: Some("Asia/Tokyo".into()),
            lang: Some("ja-JP".into()),
            accept_lang: Some("ja-JP,ja".into()),
            ..Default::default()
        })
        .unwrap();
    let b = g.create_profile(NewProfile { name: "Beta".into(), screen_width: Some(1366), screen_height: Some(768), screen_scale: Some(1.0), ..Default::default() }).unwrap();
    g.set_group_extensions(&grp.id, std::slice::from_ref(&ext.id)).unwrap();
    g.set_profile_extensions(&b.id, std::slice::from_ref(&ext.id)).unwrap();
    for (k, v) in &settings {
        g.set_setting(k, Some(v)).unwrap();
    }
    println!(
        "{}",
        serde_json::json!({ "groupId": grp.id, "proxyHttpId": http.id, "proxySocksId": socks.id, "profileIds": [a.id, b.id], "extensionId": ext.id })
    );
}
