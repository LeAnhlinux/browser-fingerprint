//! Dịch từ packages/core/test/core.test.ts và core-bulk.test.ts (phần proxy).
mod core_support;
use bf_core::proxy::check::ProxyCheckResult;
use bf_core::store::ProxyCheckRecord;
use core_support::*;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;

fn err(r: bf_core::error::Result<impl std::fmt::Debug>) -> String {
    r.unwrap_err().to_string()
}

fn saved_ok() -> ProxyCheckRecord {
    ProxyCheckRecord { ok: true, ip: Some("203.0.113.7".into()), country: Some("US".into()), timezone: Some("America/Chicago".into()), error: None }
}

// 'sửa proxy phát change để giao diện tải lại; không đổi gì thì không phát'
#[tokio::test]
async fn update_proxy_emits_change_only_when_changed() {
    let env = env().await;
    let x = env.core.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1 })).unwrap();
    let mut rx = env.core.subscribe();
    env.core.update_proxy(&x.id, &json!({})).unwrap();
    assert!(drain(&mut rx).is_empty());
    env.core.update_proxy(&x.id, &json!({ "port": 2 })).unwrap();
    assert_eq!(drain(&mut rx).len(), 1);
}

// 'sửa thông tin kết nối của proxy thì xoá kết quả kiểm tra cũ; chỉ đọc thì giữ'
#[tokio::test]
async fn update_clears_old_check_result() {
    let env = env().await;
    let x = env.core.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1 })).unwrap();
    env.core.store().lock().save_proxy_check(&x.id, &saved_ok()).unwrap();
    assert_eq!(serde_json::to_value(&env.core.list_proxies().unwrap()[0]).unwrap()["lastStatus"], "ok");
    assert_eq!(serde_json::to_value(env.core.update_proxy(&x.id, &json!({})).unwrap()).unwrap()["lastStatus"], "ok");
    assert_eq!(serde_json::to_value(env.core.update_proxy(&x.id, &json!({ "port": 2 })).unwrap()).unwrap()["lastStatus"], Value::Null);
}

// 'sửa proxy: nếu xoá kết quả kiểm tra lỗi thì không đổi gì cả'
#[tokio::test]
async fn update_is_atomic_when_clear_fails() {
    let env = env().await;
    let x = env.core.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1 })).unwrap();
    env.core.store().lock().save_proxy_check(&x.id, &saved_ok()).unwrap();
    env.core
        .store()
        .lock()
        .execute_batch_for_test("CREATE TEMP TRIGGER fail_clear BEFORE UPDATE OF last_checked_at ON proxy BEGIN SELECT RAISE(FAIL, 'hỏng'); END;")
        .unwrap();
    assert!(err(env.core.update_proxy(&x.id, &json!({ "port": 2 }))).contains("hỏng"));
    let row = env.core.store().lock().get_proxy(&x.id).unwrap().unwrap();
    assert_eq!(row.port, 1);
    assert_eq!(row.last_ip.as_deref(), Some("203.0.113.7"));
    assert!(row.last_status.is_some());
}

// 'mật khẩu proxy được mã hoá khi lưu và không lộ ra ngoài'
#[tokio::test]
async fn password_encrypted_and_hidden() {
    let env = env().await;
    let v = env.core.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1, "username": "u", "password": "secret" })).unwrap();
    let out = serde_json::to_value(&v).unwrap();
    assert_eq!(
        out,
        json!({ "id": v.id, "protocol": "http", "host": "h", "port": 1, "username": "u", "hasPassword": true,
            "lastCheckedAt": null, "lastStatus": null, "lastIp": null, "lastCountry": null, "lastTimezone": null, "lastError": null })
    );
    assert!(!serde_json::to_string(&env.core.list_proxies().unwrap()).unwrap().contains("secret"));
    let row = env.core.store().lock().get_proxy(&v.id).unwrap().unwrap();
    assert_eq!(row.password_encrypted.as_deref(), Some("enc:secret"));
}

// 'sửa proxy: bỏ trống mật khẩu là giữ, chuỗi rỗng là xoá'
#[tokio::test]
async fn blank_password_keeps_empty_string_clears() {
    let env = env().await;
    let x = env.core.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1, "username": "u", "password": "secret" })).unwrap();
    assert!(env.core.update_proxy(&x.id, &json!({ "port": 2 })).unwrap().has_password);
    assert_eq!(env.core.store().lock().get_proxy(&x.id).unwrap().unwrap().port, 2);
    assert!(!env.core.update_proxy(&x.id, &json!({ "password": "" })).unwrap().has_password);
}

// 'từ chối xoá proxy đang được hồ sơ dùng; đổi proxy của hồ sơ rồi thì xoá được'
#[tokio::test]
async fn refuse_delete_proxy_in_use() {
    let env = env().await;
    let c = &env.core;
    let x = c.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1 })).unwrap();
    let a = c.create_profile(&json!({ "name": "A", "proxyId": x.id })).unwrap();
    let b = c.create_profile(&json!({ "name": "B", "proxyId": x.id })).unwrap();
    assert_eq!(err(c.delete_proxy(&x.id)), "Proxy đang được dùng bởi hồ sơ: A, B. Hãy đổi proxy của các hồ sơ đó trước.");
    assert_eq!(c.list_proxies().unwrap().len(), 1);
    assert_eq!(c.store().lock().get_profile(&a.id).unwrap().unwrap().proxy_id.as_deref(), Some(x.id.as_str()));
    c.update_profile(&a.id, &json!({ "proxyId": null })).unwrap();
    assert_eq!(err(c.delete_proxy(&x.id)), "Proxy đang được dùng bởi hồ sơ: B. Hãy đổi proxy của các hồ sơ đó trước.");
    c.update_profile(&b.id, &json!({ "proxyId": null })).unwrap();
    c.delete_proxy(&x.id).unwrap();
    assert!(c.list_proxies().unwrap().is_empty());
}

// 'xoá proxy không tồn tại thì báo lỗi'
#[tokio::test]
async fn delete_missing_proxy() {
    let env = env().await;
    assert_eq!(err(env.core.delete_proxy("nope")), "Không tìm thấy proxy");
}

// 'createProxy từ chối dữ liệu không hợp lệ'
#[tokio::test]
async fn create_proxy_rejects_invalid() {
    let env = env().await;
    let c = &env.core;
    let ok = json!({ "protocol": "http", "host": "h", "port": 1 });
    let with = |k: &str, v: Value| {
        let mut o = ok.clone();
        o[k] = v;
        o
    };
    assert_eq!(err(c.create_proxy(&with("protocol", json!("ftp")))), "Giao thức proxy không hợp lệ");
    for host in ["", "   ", "bad host with spaces", "a/b", "u@h", "h:80", "a:b:c:d:e:f:g:h:i"] {
        assert_eq!(err(c.create_proxy(&with("host", json!(host)))), "Máy chủ proxy không hợp lệ", "host={host:?}");
    }
    for port in [json!(0), json!(65536), json!(1.5), json!(-1), json!("80"), Value::Null] {
        assert_eq!(err(c.create_proxy(&with("port", port.clone()))), "Cổng proxy phải là số nguyên từ 1 đến 65535", "port={port}");
    }
    assert_eq!(err(c.create_proxy(&with("password", json!("x")))), "Cần tài khoản khi có mật khẩu");
    assert_eq!(err(c.create_proxy(&json!("không phải đối tượng"))), "Tham số không hợp lệ");
    assert!(c.list_proxies().unwrap().is_empty());
}

// 'createProxy chấp nhận hostname, IPv4, IPv6 và cắt khoảng trắng'
#[tokio::test]
async fn create_proxy_accepts_host_forms() {
    let env = env().await;
    let c = &env.core;
    assert_eq!(c.create_proxy(&json!({ "protocol": "socks5", "host": "  proxy.example.net ", "port": 1080 })).unwrap().host, "proxy.example.net");
    assert_eq!(c.create_proxy(&json!({ "protocol": "http", "host": "10.0.0.1", "port": 65535 })).unwrap().port, 65535);
    assert_eq!(c.create_proxy(&json!({ "protocol": "http", "host": "2001:db8::1", "port": 8080 })).unwrap().host, "2001:db8::1");
}

// 'updateProxy kiểm tra trên dòng kết quả và chỉ nhận các trường cho phép'
#[tokio::test]
async fn update_proxy_validates_on_result_row() {
    let env = env().await;
    let c = &env.core;
    let x = c.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1, "username": "u", "password": "secret" })).unwrap();
    assert_eq!(err(c.update_proxy("nope", &json!({ "port": 2 }))), "Không tìm thấy proxy");
    assert_eq!(err(c.update_proxy(&x.id, &json!({ "host": "bad host" }))), "Máy chủ proxy không hợp lệ");
    assert_eq!(err(c.update_proxy(&x.id, &json!({ "port": 1.5 }))), "Cổng proxy phải là số nguyên từ 1 đến 65535");
    assert_eq!(err(c.update_proxy(&x.id, &json!({ "protocol": "ftp" }))), "Giao thức proxy không hợp lệ");
    assert_eq!(err(c.update_proxy(&x.id, &json!({ "username": "" }))), "Cần tài khoản khi có mật khẩu");
    assert!(!c.update_proxy(&x.id, &json!({ "username": "", "password": "" })).unwrap().has_password);
    let y = c.create_proxy(&json!({ "protocol": "http", "host": "h2", "port": 1 })).unwrap();
    assert_eq!(err(c.update_proxy(&y.id, &json!({ "password": "p" }))), "Cần tài khoản khi có mật khẩu");
    c.update_proxy(&y.id, &json!({ "host": " h3 ", "username": "u2", "passwordEncrypted": "evil", "id": "evil" })).unwrap();
    let row = c.store().lock().get_proxy(&y.id).unwrap().unwrap();
    assert_eq!((row.id.as_str(), row.host.as_str(), row.username.as_deref()), (y.id.as_str(), "h3", Some("u2")));
    assert!(row.password_encrypted.is_none());
}

// 'mọi thay đổi hồ sơ, nhóm, proxy đều phát change'
#[tokio::test]
async fn proxy_changes_emit_change() {
    let env = env().await;
    let c = &env.core;
    let mut rx = c.subscribe();
    let id = c.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1 })).unwrap().id;
    assert!(!drain(&mut rx).is_empty());
    c.delete_proxy(&id).unwrap();
    assert!(!drain(&mut rx).is_empty());
}

// 'thao tác thất bại thì không phát change'
#[tokio::test]
async fn failed_proxy_ops_emit_nothing() {
    let env = env().await;
    let mut rx = env.core.subscribe();
    assert!(env.core.delete_proxy("không-có").is_err());
    assert!(env.core.create_proxy(&json!({ "protocol": "ftp", "host": "h", "port": 1 })).is_err());
    assert!(env.core.update_proxy("không-có", &json!({ "port": 2 })).is_err());
    assert!(drain(&mut rx).is_empty());
}

// 'thêm proxy hợp lệ, bỏ qua trùng, báo lỗi theo dòng, mã hoá mật khẩu'
#[tokio::test]
async fn import_valid_skip_dupes_line_errors() {
    let env = env().await;
    let c = &env.core;
    c.create_proxy(&json!({ "protocol": "http", "host": "1.1.1.1", "port": 80, "username": "u", "password": "old" })).unwrap();
    let text = ["1.1.1.1:80:u:p", "2.2.2.2:81:u2:secret2", "2.2.2.2:81:u2:khac", "sai dinh dang", "bad host:80"].join("\n");
    let r = c.import_proxies(&json!(text), None).unwrap();
    assert_eq!(r.created.iter().map(|x| x.host.as_str()).collect::<Vec<_>>(), ["2.2.2.2"]);
    assert_eq!(r.skipped, 2);
    assert_eq!(r.errors.iter().map(|e| e.line).collect::<Vec<_>>(), [4, 5]);
    assert!(!serde_json::to_string(&r).unwrap().contains("secret2"));
    let stored = c.store().lock().list_proxies().unwrap().into_iter().find(|x| x.host == "2.2.2.2").unwrap();
    assert_eq!(stored.password_encrypted.as_deref(), Some("enc:secret2"));
}

// 'dùng giao thức mặc định được truyền vào'
#[tokio::test]
async fn import_default_protocol() {
    let env = env().await;
    let c = &env.core;
    assert_eq!(serde_json::to_value(&c.import_proxies(&json!("3.3.3.3:1080"), Some(&json!("socks5"))).unwrap().created[0]).unwrap()["protocol"], "socks5");
    assert_eq!(err(c.import_proxies(&json!("3.3.3.3:1080"), Some(&json!("ftp")))), "Giao thức proxy không hợp lệ");
    assert_eq!(err(c.import_proxies(&json!(5), None)), "Danh sách proxy không hợp lệ");
}

// 'giải mã mật khẩu, lưu kết quả, phát change'
#[tokio::test]
async fn check_decrypts_saves_and_emits() {
    let env = env().await;
    let c = &env.core;
    let x = c.create_proxy(&json!({ "protocol": "socks5", "host": "9.9.9.9", "port": 1080, "username": "u", "password": "pw" })).unwrap();
    let mut rx = c.subscribe();
    let view = c.check_proxy(&x.id).await.unwrap();
    {
        let checked = env.hooks.checked.lock().unwrap();
        let u = &checked[0];
        assert_eq!((u.protocol.as_str(), u.host.as_str(), u.port), ("socks5", "9.9.9.9", 1080));
        assert_eq!((u.username.as_deref(), u.password.as_deref()), (Some("u"), Some("pw")));
    }
    let out = serde_json::to_value(&view).unwrap();
    assert_eq!((out["lastStatus"].as_str(), out["lastIp"].as_str(), out["lastCountry"].as_str(), out["lastTimezone"].as_str()), (Some("ok"), Some("203.0.113.9"), Some("US"), Some("America/Chicago")));
    assert!(!out.to_string().contains("pw"));
    assert_eq!(drain(&mut rx).len(), 1);
}

// 'proxy lỗi thì lưu trạng thái fail kèm lý do'
#[tokio::test]
async fn failed_check_saves_fail() {
    let env = env().await;
    let x = env.core.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1 })).unwrap();
    *env.hooks.check.lock().unwrap() =
        ProxyCheckResult { ok: false, ip: None, country: None, timezone: None, error: Some("Không kết nối được qua proxy".into()), ms: 1, rate_limited: false };
    let out = serde_json::to_value(env.core.check_proxy(&x.id).await.unwrap()).unwrap();
    assert_eq!((out["lastStatus"].as_str(), out["lastError"].as_str(), out["lastIp"].clone()), (Some("fail"), Some("Không kết nối được qua proxy"), Value::Null));
}

// 'bị giới hạn tốc độ thì không lưu, giữ kết quả cũ và báo lỗi'
#[tokio::test]
async fn rate_limited_keeps_old_result() {
    let env = env().await;
    let c = &env.core;
    let x = c.create_proxy(&json!({ "protocol": "http", "host": "h", "port": 1 })).unwrap();
    c.check_proxy(&x.id).await.unwrap();
    let before = c.list_proxies().unwrap()[0].clone();
    assert_eq!(before.last_status, Some(bf_core::types::CheckStatus::Ok));
    *env.hooks.check.lock().unwrap() = ProxyCheckResult { ok: false, ip: None, country: None, timezone: None, error: Some("x".into()), ms: 1, rate_limited: true };
    let mut rx = c.subscribe();
    assert_eq!(err(c.check_proxy(&x.id).await), "Dịch vụ tra IP đang giới hạn tốc độ, hãy thử lại sau");
    assert_eq!(c.list_proxies().unwrap()[0], before);
    assert!(drain(&mut rx).is_empty());
    c.check_proxies(&json!([x.id])).await.unwrap();
    assert_eq!(c.list_proxies().unwrap()[0], before);
}

// 'id không tồn tại thì báo lỗi'
#[tokio::test]
async fn check_missing_id() {
    let env = env().await;
    assert_eq!(err(env.core.check_proxy("khong-co").await), "Không tìm thấy proxy");
}

// 'checkProxies kiểm tra hết, bỏ qua id không tồn tại'
#[tokio::test]
async fn check_proxies_checks_all() {
    let env = env().await;
    let c = &env.core;
    let mut ids: Vec<String> = (0..7).map(|i| c.create_proxy(&json!({ "protocol": "http", "host": format!("h{i}"), "port": 1 })).unwrap().id).collect();
    ids.push("khong-co".into());
    c.check_proxies(&json!(ids)).await.unwrap();
    assert_eq!(env.hooks.checked.lock().unwrap().len(), 7);
    assert!(c.list_proxies().unwrap().iter().all(|x| x.last_status == Some(bf_core::types::CheckStatus::Ok)));
}

// 'importProxies: lỗi lưu trữ ở lần ghi thứ 2 thì hủy cả lần nhập'
#[tokio::test]
async fn import_storage_error_rolls_back() {
    let env = env().await;
    env.core
        .store()
        .lock()
        .execute_batch_for_test("CREATE TEMP TRIGGER fail2 BEFORE INSERT ON proxy WHEN (SELECT COUNT(*) FROM proxy) >= 1 BEGIN SELECT RAISE(FAIL, 'lỗi ghi giả lập'); END;")
        .unwrap();
    let e = err(env.core.import_proxies(&json!("1.1.1.1:80\n2.2.2.2:80\n3.3.3.3:80"), None));
    assert!(e.contains("lỗi ghi giả lập"), "{e}");
    assert!(env.core.store().lock().list_proxies().unwrap().is_empty());
}

// 'không lưu kết quả cũ cho điểm cuối mới'
#[tokio::test]
async fn changed_during_check_is_not_saved() {
    let env = env().await;
    let c = &env.core;
    *env.hooks.check_delay.lock().unwrap() = Duration::from_millis(200);
    let y = c.create_proxy(&json!({ "protocol": "http", "host": "a", "port": 1 })).unwrap();
    let (r, _) = tokio::join!(c.check_proxy(&y.id), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        c.update_proxy(&y.id, &json!({ "port": 2 })).unwrap();
    });
    assert_eq!(err(r), "Proxy đã thay đổi trong lúc kiểm tra, hãy kiểm tra lại");
    assert!(c.list_proxies().unwrap()[0].last_status.is_none());
}

// 'không chạy quá 5 kiểm tra cùng lúc và bỏ id trùng'
#[tokio::test]
async fn check_proxies_concurrency_limit_and_dedupe() {
    let env = env().await;
    let c = env.core.clone();
    *env.hooks.check_delay.lock().unwrap() = Duration::from_millis(300);
    let ids: Vec<String> = (0..12).map(|i| c.create_proxy(&json!({ "protocol": "http", "host": format!("h{i}"), "port": 1 })).unwrap().id).collect();
    let doubled: Vec<&String> = ids.iter().chain(ids.iter()).collect();
    let arg = json!(doubled);
    let c2 = c.clone();
    let done = tokio::spawn(async move { c2.check_proxies(&arg).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(env.hooks.running_checks.load(Ordering::SeqCst), 5);
    done.await.unwrap().unwrap();
    assert_eq!(env.hooks.max_running_checks.load(Ordering::SeqCst), 5);
    assert_eq!(env.hooks.checked.lock().unwrap().len(), 12);
    assert!(c.list_proxies().unwrap().iter().all(|x| x.last_status == Some(bf_core::types::CheckStatus::Ok)));
}

// 'từ chối quá 1000 id'
#[tokio::test]
async fn check_proxies_rejects_over_1000() {
    let env = env().await;
    let ids: Vec<String> = (0..1001).map(|i| format!("x{i}")).collect();
    assert_eq!(err(env.core.check_proxies(&json!(ids)).await), "Kiểm tra tối đa 1000 proxy một lần");
    assert_eq!(err(env.core.check_proxies(&json!("x")).await), "Danh sách proxy không hợp lệ");
}

// 'importProxies: giới hạn kích thước'
#[tokio::test]
async fn import_size_limits() {
    let env = env().await;
    let msg = "Danh sách proxy quá dài (tối đa 5000 dòng)";
    assert_eq!(err(env.core.import_proxies(&json!("a".repeat(1_000_001)), None)), msg);
    let many = (0..5001).map(|i| format!("h{i}:1")).collect::<Vec<_>>().join("\n");
    assert_eq!(err(env.core.import_proxies(&json!(many), None)), msg);
}
