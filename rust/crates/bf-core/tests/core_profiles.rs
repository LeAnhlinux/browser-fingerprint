//! Dịch từ packages/core/test/core.test.ts (phần hồ sơ, nhóm, info, mở/dừng) và core-fingerprint.test.ts (phần màn hình).
mod core_support;
use bf_core::store::{NewProxyRow, ProfileFilter};
use bf_core::types::ProxyProtocol;
use core_support::*;
use serde_json::json;
use std::time::Duration;

fn all() -> ProfileFilter {
    ProfileFilter::default()
}

fn err(r: bf_core::error::Result<impl std::fmt::Debug>) -> String {
    r.unwrap_err().to_string()
}

// 'múi giờ nhập tay phải là múi giờ IANA hợp lệ và được lưu dạng chuẩn'
#[tokio::test]
async fn timezone_must_be_valid_iana_and_is_canonicalised() {
    let env = env().await;
    let c = &env.core;
    assert_eq!(c.create_profile(&json!({ "name": "a", "timezone": "america/chicago" })).unwrap().timezone, "America/Chicago");
    let p = c.create_profile(&json!({ "name": "b" })).unwrap();
    assert_eq!(c.update_profile(&p.id, &json!({ "timezone": "Europe/Berlin" })).unwrap().timezone, "Europe/Berlin");
    for tz in ["Sao/Hoa", "America/Chi cago", "--flag=1", "", "+01:00"] {
        assert_eq!(err(c.create_profile(&json!({ "name": "x", "timezone": tz }))), "Múi giờ không hợp lệ");
        assert_eq!(err(c.update_profile(&p.id, &json!({ "timezone": tz }))), "Múi giờ không hợp lệ");
    }
    assert_eq!(c.store().lock().get_profile(&p.id).unwrap().unwrap().timezone, "Europe/Berlin");
}

// 'ngôn ngữ nhập tay phải là thẻ ngôn ngữ hợp lệ'
#[tokio::test]
async fn lang_must_be_valid_tag() {
    let env = env().await;
    let c = &env.core;
    assert_eq!(c.create_profile(&json!({ "name": "a", "lang": "vi-VN" })).unwrap().lang, "vi-VN");
    assert_eq!(c.create_profile(&json!({ "name": "b", "lang": "zh-Hant-TW" })).unwrap().lang, "zh-Hant-TW");
    let p = c.create_profile(&json!({ "name": "c" })).unwrap();
    let long = format!("en-{}", "a".repeat(40));
    for lang in ["en US", "--lang=x", "e", "", "en-", long.as_str(), "en_US"] {
        assert_eq!(err(c.create_profile(&json!({ "name": "x", "lang": lang }))), "Ngôn ngữ không hợp lệ");
        assert_eq!(err(c.update_profile(&p.id, &json!({ "lang": lang }))), "Ngôn ngữ không hợp lệ");
    }
}

// 'Accept-Language nhập tay: 1 đến 10 thẻ, cắt khoảng trắng, nối bằng dấu phẩy'
#[tokio::test]
async fn accept_lang_normalised() {
    let env = env().await;
    let c = &env.core;
    assert_eq!(c.create_profile(&json!({ "name": "a", "acceptLang": " vi-VN , vi,en-US ,en" })).unwrap().accept_lang, "vi-VN,vi,en-US,en");
    let p = c.create_profile(&json!({ "name": "b" })).unwrap();
    let too_many = ["en"; 11].join(",");
    for al in ["", ",", "en,,vi", "en US", "--accept-lang=x", "en;q=0.9", too_many.as_str()] {
        assert_eq!(err(c.create_profile(&json!({ "name": "x", "acceptLang": al }))), "Accept-Language không hợp lệ");
        assert_eq!(err(c.update_profile(&p.id, &json!({ "acceptLang": al }))), "Accept-Language không hợp lệ");
    }
}

// 'tạo hồ sơ không ghi ngôn ngữ nào thì vẫn dùng mặc định của máy'
#[tokio::test]
async fn defaults_come_from_host() {
    let env = env().await;
    let p = env.core.create_profile(&json!({ "name": "mặc định" })).unwrap();
    assert!(!p.timezone.is_empty());
    assert!(!p.lang.is_empty());
    assert_eq!(env.core.update_profile(&p.id, &json!({ "notes": "ghi chú" })).unwrap().lang, p.lang);
}

// 'info báo trạng thái nhân và hệ điều hành máy'
#[tokio::test]
async fn info_reports_engine_state() {
    let env = env_with(|o| o.engine = Some(std::sync::Arc::new(Eng { installed: false }))).await;
    let info = env.core.info().unwrap();
    assert!(!info.engine_installed);
    assert_eq!(info.host_platform, bf_core::fingerprint::host_platform());
    assert!(!info.engine_version.is_empty());
}

// 'listProfiles kèm trạng thái chạy'
#[tokio::test]
async fn list_profiles_includes_run_state() {
    let env = env().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    assert!(env.core.list_profiles(&all()).unwrap()[0].run.is_none());
    env.core.launch(&p.id, None).await.unwrap();
    assert_eq!(env.core.list_profiles(&all()).unwrap()[0].run.as_ref().unwrap().cdp_port, 9333);
}

// 'từ chối xoá hồ sơ đang chạy; dừng rồi thì xoá cả thư mục dữ liệu'
#[tokio::test]
async fn delete_refused_while_running_then_removes_dir() {
    let env = env().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    env.core.launch(&p.id, None).await.unwrap();
    assert_eq!(env.core.delete_profile(&p.id).unwrap_err().to_string(), "Hãy dừng hồ sơ trước khi xoá");
    env.core.stop(&p.id).await;
    let dir = env.data().join("profiles").join(&p.id);
    assert!(dir.exists());
    env.core.delete_profile(&p.id).unwrap();
    assert!(!dir.exists());
    assert_eq!(env.core.get_profile(&p.id).unwrap_err().to_string(), "Không tìm thấy hồ sơ");
    assert!(env.core.list_profiles(&all()).unwrap().is_empty());
}

// 'phát change khi khởi chạy và khi dừng'
#[tokio::test]
async fn emits_change_on_launch_and_stop() {
    let env = env().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let mut rx = env.core.subscribe();
    env.core.launch(&p.id, None).await.unwrap();
    env.core.stop(&p.id).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(drain(&mut rx).len(), 2);
}

// 'xoá hồ sơ với mã không tồn tại hoặc mã đường dẫn thì báo lỗi và không đụng đĩa'
#[tokio::test]
async fn delete_with_bad_ids_touches_nothing() {
    let env = env().await;
    let other = env.core.create_profile(&json!({ "name": "b" })).unwrap();
    env.core.launch(&other.id, None).await.unwrap();
    env.core.stop(&other.id).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let sentinel = env.data().join("sentinel.txt");
    std::fs::write(&sentinel, "x").unwrap();
    std::fs::create_dir_all(env.data().join("profiles").join("x")).unwrap();
    let random = uuid::Uuid::new_v4().to_string();
    for bad in ["..", "", "../x", ".", random.as_str()] {
        assert_eq!(env.core.delete_profile(bad).unwrap_err().to_string(), "Không tìm thấy hồ sơ", "id={bad:?}");
    }
    assert!(sentinel.exists());
    assert!(env.data().join("profiles").join("x").exists());
    assert!(env.data().join("profiles").join(&other.id).exists());
    assert_eq!(env.core.list_profiles(&all()).unwrap().len(), 1);
}

// 'từ chối xoá hồ sơ khi lần khởi chạy còn đang dở'
#[tokio::test]
async fn delete_refused_while_launch_pending() {
    let env = env().await;
    *env.launch.cdp_delay.lock().unwrap() = Some(Duration::from_millis(150));
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let core = env.core.clone();
    let id = p.id.clone();
    let pending = tokio::spawn(async move { core.launch(&id, None).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(env.core.list_profiles(&all()).unwrap()[0].run.is_none());
    assert_eq!(env.core.delete_profile(&p.id).unwrap_err().to_string(), "Hãy dừng hồ sơ trước khi xoá");
    assert!(env.data().join("profiles").join(&p.id).exists());
    pending.await.unwrap().unwrap();
    env.core.stop(&p.id).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    env.core.delete_profile(&p.id).unwrap();
    assert!(env.core.list_profiles(&all()).unwrap().is_empty());
}

// 'hồ sơ: tên rỗng, proxy/nhóm không tồn tại, hồ sơ không tồn tại'
#[tokio::test]
async fn profile_refs_and_names_checked() {
    let env = env().await;
    let c = &env.core;
    assert_eq!(err(c.create_profile(&json!({ "name": "   " }))), "Tên hồ sơ không được để trống");
    assert_eq!(err(c.create_profile(&json!({ "name": "a", "proxyId": "nope" }))), "Không tìm thấy proxy");
    assert_eq!(err(c.create_profile(&json!({ "name": "a", "groupId": "nope" }))), "Không tìm thấy nhóm");
    assert!(c.list_profiles(&all()).unwrap().is_empty());
    let p = c.create_profile(&json!({ "name": " a " })).unwrap();
    assert_eq!(p.name, "a");
    assert_eq!(err(c.update_profile("nope", &json!({ "name": "b" }))), "Không tìm thấy hồ sơ");
    assert_eq!(err(c.update_profile(&p.id, &json!({ "name": "  " }))), "Tên hồ sơ không được để trống");
    assert_eq!(err(c.update_profile(&p.id, &json!({ "proxyId": "nope" }))), "Không tìm thấy proxy");
    assert_eq!(err(c.update_profile(&p.id, &json!({ "groupId": "nope" }))), "Không tìm thấy nhóm");
    let g = c.create_group("g").unwrap();
    assert_eq!(c.update_profile(&p.id, &json!({ "groupId": g.id, "proxyId": null })).unwrap().group_id.as_deref(), Some(g.id.as_str()));
    assert_eq!(c.update_profile(&p.id, &json!({ "notes": "n" })).unwrap().name, "a");
}

// 'proxyId và groupId rỗng được coi là null'
#[tokio::test]
async fn empty_refs_are_null() {
    let env = env().await;
    let c = &env.core;
    let p = c.create_profile(&json!({ "name": "a", "proxyId": "", "groupId": "" })).unwrap();
    assert!(p.proxy_id.is_none());
    assert!(p.group_id.is_none());
    let x = c.store().lock().create_proxy(NewProxyRow { protocol: ProxyProtocol::Http, host: "h".into(), port: 1, username: None, password_encrypted: None }).unwrap();
    c.update_profile(&p.id, &json!({ "proxyId": x.id })).unwrap();
    assert!(c.update_profile(&p.id, &json!({ "proxyId": "" })).unwrap().proxy_id.is_none());
}

// 'từ chối trường hồ sơ không hợp lệ khi tạo và khi sửa'
#[tokio::test]
async fn invalid_profile_fields_rejected() {
    let env = env().await;
    let c = &env.core;
    let bad = [
        (json!({ "platform": "android" }), "Hệ điều hành không hợp lệ"),
        (json!({ "platform": null }), "Hệ điều hành không hợp lệ"),
        (json!({ "platformVersion": "10 --no-sandbox" }), "Phiên bản hệ điều hành không hợp lệ"),
        (json!({ "platformVersion": 15 }), "Phiên bản hệ điều hành không hợp lệ"),
        (json!({ "brand": "Chrome --flag" }), "Tên trình duyệt không hợp lệ"),
        (json!({ "brand": "" }), "Tên trình duyệt không hợp lệ"),
        (json!({ "brand": 7 }), "Tên trình duyệt không hợp lệ"),
        (json!({ "hardwareConcurrency": 0 }), "Số nhân CPU phải là số nguyên từ 1 đến 128"),
        (json!({ "hardwareConcurrency": 2.5 }), "Số nhân CPU phải là số nguyên từ 1 đến 128"),
        (json!({ "hardwareConcurrency": "8" }), "Số nhân CPU phải là số nguyên từ 1 đến 128"),
        (json!({ "notes": 5 }), "Ghi chú không hợp lệ"),
        (json!({ "notes": "x".repeat(5001) }), "Ghi chú tối đa 5000 ký tự"),
    ];
    let p = c.create_profile(&json!({ "name": "gốc" })).unwrap();
    for (fields, message) in bad {
        let mut create = fields.clone();
        create["name"] = json!("x");
        assert_eq!(err(c.create_profile(&create)), message, "{fields}");
        assert_eq!(err(c.update_profile(&p.id, &fields)), message, "{fields}");
    }
    let names: Vec<String> = c.list_profiles(&all()).unwrap().into_iter().map(|v| v.profile.name).collect();
    assert_eq!(names, vec!["gốc"]);
}

// 'nhận trường hồ sơ hợp lệ; phiên bản hệ điều hành rỗng thành null'
#[tokio::test]
async fn valid_profile_fields_accepted() {
    let env = env().await;
    let c = &env.core;
    let p = c
        .create_profile(&json!({ "name": "a", "platform": "windows", "platformVersion": "10.0.19045", "brand": "Edge", "hardwareConcurrency": 8, "notes": "ghi chú" }))
        .unwrap();
    assert_eq!(p.platform.as_str(), "windows");
    assert_eq!(p.platform_version.as_deref(), Some("10.0.19045"));
    assert_eq!(p.brand, "Edge");
    assert_eq!(p.hardware_concurrency, Some(8));
    assert_eq!(p.notes, "ghi chú");
    let u = c.update_profile(&p.id, &json!({ "platformVersion": "", "hardwareConcurrency": null })).unwrap();
    assert!(u.platform_version.is_none());
    assert!(u.hardware_concurrency.is_none());
}

// 'getProfile trả hồ sơ kèm trạng thái chạy và extensionIds, hoặc báo không tìm thấy'
#[tokio::test]
async fn get_profile_with_run_and_extension_ids() {
    let env = env().await;
    let c = &env.core;
    let p = c.create_profile(&json!({ "name": "a" })).unwrap();
    let v = c.get_profile(&p.id).unwrap();
    assert_eq!((v.profile.id.as_str(), v.profile.name.as_str()), (p.id.as_str(), "a"));
    assert!(v.run.is_none());
    assert!(v.extension_ids.is_empty());
    c.launch(&p.id, None).await.unwrap();
    let run = c.get_profile(&p.id).unwrap().run.unwrap();
    assert_eq!(run.profile_id, p.id);
    assert!(!run.headless);
    c.stop(&p.id).await;
    assert_eq!(err(c.get_profile("không-có")), "Không tìm thấy hồ sơ");
}

// 'force_headless: launch không tuỳ chọn vẫn chạy --headless=new'
#[tokio::test]
async fn core_force_headless_option() {
    let env = env_with(|o| o.force_headless = true).await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let run = env.core.launch(&p.id, None).await.unwrap();
    assert!(run.headless);
    assert!(env.launch.spawned.lock().unwrap()[0].contains(&"--headless=new".to_string()));
    env.core.stop(&p.id).await;
}

// 'launch nhận tuỳ chọn headless và từ chối tuỳ chọn sai kiểu'
#[tokio::test]
async fn launch_options_checked() {
    let env = env().await;
    let p = env.core.create_profile(&json!({ "name": "a" })).unwrap();
    let run = env.core.launch(&p.id, Some(&json!({ "headless": true }))).await.unwrap();
    assert!(run.headless);
    env.core.stop(&p.id).await;
    assert!(!env.core.launch(&p.id, None).await.unwrap().headless);
    env.core.stop(&p.id).await;
    for bad in [json!(null), json!("x"), json!({ "headless": "yes" }), json!({ "headless": "có" })] {
        assert_eq!(env.core.launch(&p.id, Some(&bad)).await.unwrap_err().to_string(), "Tham số không hợp lệ");
    }
    assert!(env.core.get_profile(&p.id).unwrap().run.is_none());
}

// 'lúc mở hồ sơ, tra IP proxy bằng cùng bộ kiểm tra proxy và đưa IP đó vào script giả WebRTC'
#[tokio::test]
async fn launch_looks_up_proxy_ip_for_webrtc() {
    let env = env().await;
    *env.hooks.check.lock().unwrap() = ok_check("198.51.100.3", "DE", "Europe/Berlin");
    let x = env.core.create_proxy(&json!({ "protocol": "http", "host": "proxy.example", "port": 8080, "username": "u", "password": "p" })).unwrap();
    let p = env.core.create_profile(&json!({ "name": "a", "proxyId": x.id })).unwrap();
    env.core.launch(&p.id, None).await.unwrap();
    let checked = env.hooks.checked.lock().unwrap().clone();
    assert_eq!(checked.len(), 1);
    assert_eq!((checked[0].host.as_str(), checked[0].port), ("proxy.example", 8080));
    assert_eq!(checked[0].username.as_deref(), Some("u"));
    assert_eq!(checked[0].password.as_deref(), Some("p"));
    {
        let kept = env.launch.kept.lock().unwrap();
        assert_eq!(kept.len(), 1);
        assert!(kept[0].script.as_deref().unwrap().contains("const IP = \"198.51.100.3\";"));
    }
    env.core.shutdown().await;
}

// core-fingerprint 'lưu và đọc lại độ phân giải, tỉ lệ điểm ảnh'
#[tokio::test]
async fn screen_saved_and_read_back() {
    let env = env().await;
    let c = &env.core;
    let p = c.create_profile(&json!({ "name": "a", "screenWidth": 1920, "screenHeight": 1080, "screenScale": 1.25 })).unwrap();
    let v = c.get_profile(&p.id).unwrap().profile;
    assert_eq!((v.screen_width, v.screen_height, v.screen_scale), (Some(1920), Some(1080), Some(1.25)));
    c.update_profile(&p.id, &json!({ "screenWidth": null, "screenHeight": null, "screenScale": null })).unwrap();
    let v = c.get_profile(&p.id).unwrap().profile;
    assert_eq!((v.screen_width, v.screen_height, v.screen_scale), (None, None, None));
}

// core-fingerprint 'phải nhập đủ cả hai chiều, trong giới hạn hợp lý'
#[tokio::test]
async fn screen_needs_both_dimensions_in_range() {
    let env = env().await;
    let c = &env.core;
    let both = "cả chiều rộng và chiều cao";
    assert!(err(c.create_profile(&json!({ "name": "a", "screenWidth": 1920 }))).contains(both));
    assert!(err(c.create_profile(&json!({ "name": "a", "screenWidth": 1920, "screenHeight": null }))).contains(both));
    for (w, h) in [(json!(100), json!(1080)), (json!(1920.5), json!(1080)), (json!("1920"), json!(1080))] {
        assert!(err(c.create_profile(&json!({ "name": "a", "screenWidth": w, "screenHeight": h }))).contains("320–7680"));
    }
    assert!(err(c.create_profile(&json!({ "name": "a", "screenScale": 5 }))).contains("0.5 đến 4"));
    assert!(err(c.create_profile(&json!({ "name": "a", "screenScale": 1.333 }))).contains("0.5 đến 4"));
}
