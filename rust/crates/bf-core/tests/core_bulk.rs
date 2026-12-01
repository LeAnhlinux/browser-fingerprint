//! Dịch từ packages/core/test/core-bulk.test.ts (phần thao tác hàng loạt).
mod core_support;
use bf_core::Core;
use core_support::*;
use serde_json::{json, Value};
use std::collections::HashMap;

fn err(r: bf_core::error::Result<impl std::fmt::Debug>) -> String {
    r.unwrap_err().to_string()
}

fn proxy(c: &Core, host: &str) -> String {
    c.create_proxy(&json!({ "protocol": "http", "host": host, "port": 1 })).unwrap().id
}

fn all(c: &Core) -> HashMap<String, bf_core::types::Profile> {
    c.store().lock().list_profiles(&Default::default()).unwrap().into_iter().map(|p| (p.id.clone(), p)).collect()
}

fn count(c: &Core) -> usize {
    all(c).len()
}

fn trigger(c: &Core, sql: &str) {
    c.store().lock().execute_batch_for_test(sql).unwrap();
}

fn bulk(c: &Core, count: i64, pat: &str) -> Vec<bf_core::types::Profile> {
    c.create_profiles_bulk(&json!({ "count": count, "namePattern": pat })).unwrap()
}

// 'đặt tên theo mẫu có {n}, đệm số, gán nhóm'
#[tokio::test]
async fn names_from_pattern_padded_with_group() {
    let env = env().await;
    let g = env.core.create_group("G").unwrap();
    let made = env.core.create_profiles_bulk(&json!({ "count": 3, "namePattern": "IG-{n}-x", "groupId": g.id })).unwrap();
    assert_eq!(made.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["IG-01-x", "IG-02-x", "IG-03-x"]);
    assert!(made.iter().all(|p| p.group_id.as_deref() == Some(g.id.as_str()) && p.proxy_id.is_none()));
    let seeds: std::collections::HashSet<_> = made.iter().map(|p| p.seed).collect();
    assert_eq!(seeds.len(), 3);
}

// 'mẫu không có {n} thì nối số; startIndex và độ rộng số'
#[tokio::test]
async fn pattern_without_n_appends() {
    let env = env().await;
    let made = env.core.create_profiles_bulk(&json!({ "count": 2, "namePattern": "Shop", "startIndex": 99 })).unwrap();
    assert_eq!(made.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["Shop-099", "Shop-100"]);
}

// 'proxyMode unused gán lần lượt proxy chưa dùng'
#[tokio::test]
async fn unused_mode_assigns_in_order() {
    let env = env().await;
    let c = &env.core;
    let a = proxy(c, "a");
    let b = proxy(c, "b");
    let cc = proxy(c, "c");
    c.create_profile(&json!({ "name": "cũ", "proxyId": a })).unwrap();
    let made = c.create_profiles_bulk(&json!({ "count": 2, "namePattern": "P{n}", "proxyMode": "unused" })).unwrap();
    assert_eq!(made.iter().map(|p| p.proxy_id.clone().unwrap()).collect::<Vec<_>>(), vec![b, cc]);
}

// 'thiếu proxy chưa dùng thì từ chối và không tạo gì'
#[tokio::test]
async fn not_enough_unused_proxies() {
    let env = env().await;
    proxy(&env.core, "a");
    let e = err(env.core.create_profiles_bulk(&json!({ "count": 2, "namePattern": "P{n}", "proxyMode": "unused" })));
    assert!(e.contains("Không đủ proxy chưa dùng: cần 2, có 1"), "{e}");
    assert_eq!(count(&env.core), 0);
}

// 'applyLocale lấy múi giờ và ngôn ngữ từ kết quả kiểm tra của proxy'
#[tokio::test]
async fn apply_locale_from_check() {
    let env = env().await;
    let a = proxy(&env.core, "a");
    *env.hooks.check.lock().unwrap() = ok_check("198.51.100.9", "DE", "Europe/Berlin");
    env.core.check_proxy(&a).await.unwrap();
    let made = env.core.create_profiles_bulk(&json!({ "count": 1, "namePattern": "D{n}", "proxyMode": "unused", "applyLocale": true })).unwrap();
    assert_eq!(made[0].timezone, "Europe/Berlin");
    assert_eq!(made[0].lang, "de-DE");
    assert_eq!(made[0].accept_lang, "de-DE,de,en-US,en");
}

// 'applyLocale với proxy chưa kiểm tra thành công thì từ chối cả thao tác'
#[tokio::test]
async fn apply_locale_requires_checked() {
    let env = env().await;
    let c = &env.core;
    let a = proxy(c, "a");
    proxy(c, "b");
    proxy(c, "c");
    *env.hooks.check.lock().unwrap() = ok_check("198.51.100.9", "DE", "Europe/Berlin");
    c.check_proxy(&a).await.unwrap();
    let spare = proxy(c, "d");
    let input = json!({ "count": 3, "namePattern": "D{n}", "proxyMode": "unused", "applyLocale": true });
    let e = err(c.create_profiles_bulk(&input));
    assert!(e.contains("Có 2 proxy chưa kiểm tra thành công. Hãy bấm \"Kiểm tra tất cả\" trước khi tạo."), "{e}");
    assert_eq!(count(c), 0);
    // Proxy dư ngoài số được gán không bị tính.
    let ids: Vec<String> = c.list_proxies().unwrap().into_iter().take(3).map(|x| x.id).collect();
    c.check_proxies(&json!(ids)).await.unwrap();
    assert!(c.store().lock().get_proxy(&spare).unwrap().unwrap().last_status.is_none());
    let made = c.create_profiles_bulk(&input).unwrap();
    assert!(made.iter().all(|p| p.timezone == "Europe/Berlin" && p.proxy_id.as_deref() != Some(spare.as_str())));
}

// 'kiểm tra đầu vào'
#[tokio::test]
async fn input_validation() {
    let env = env().await;
    let c = &env.core;
    let cases = [
        (json!({ "count": 0, "namePattern": "x" }), "Số lượng phải từ 1 đến 500"),
        (json!({ "count": 501, "namePattern": "x" }), "Số lượng phải từ 1 đến 500"),
        (json!({ "count": 1.5, "namePattern": "x" }), "Số lượng phải từ 1 đến 500"),
        (json!({ "count": 1, "namePattern": "  " }), "Tên hồ sơ không được để trống"),
        (json!({ "count": 1, "namePattern": "x", "startIndex": -1 }), "Số bắt đầu không hợp lệ"),
        (json!({ "count": 1, "namePattern": "x", "groupId": "khong-co" }), "Không tìm thấy nhóm"),
        (json!({ "count": 1, "namePattern": "x", "proxyMode": "sai" }), "Cách gán proxy không hợp lệ"),
    ];
    for (input, msg) in cases {
        let e = err(c.create_profiles_bulk(&input));
        assert!(e.contains(msg), "{input}: {e}");
    }
}

// 'updateProfilesBulk đổi nhóm và proxy cho các hồ sơ đã chọn'
#[tokio::test]
async fn update_bulk_group_and_proxy() {
    let env = env().await;
    let c = &env.core;
    let g = c.create_group("G").unwrap();
    let x = proxy(c, "a");
    let ps = bulk(c, 3, "P{n}");
    assert_eq!(c.update_profiles_bulk(&json!([ps[0].id, ps[1].id]), &json!({ "groupId": g.id, "proxyId": x })).unwrap(), 2);
    let by = all(c);
    assert_eq!(by[&ps[0].id].group_id.as_deref(), Some(g.id.as_str()));
    assert_eq!(by[&ps[0].id].proxy_id.as_deref(), Some(x.as_str()));
    assert!(by[&ps[2].id].group_id.is_none() && by[&ps[2].id].proxy_id.is_none());
}

// 'updateProfilesBulk: có id sai thì không đổi gì; bỏ qua trường lạ'
#[tokio::test]
async fn update_bulk_bad_id_changes_nothing() {
    let env = env().await;
    let c = &env.core;
    let g = c.create_group("G").unwrap();
    let p = bulk(c, 1, "P{n}").remove(0);
    assert!(err(c.update_profiles_bulk(&json!([p.id, "khong-co"]), &json!({ "groupId": g.id }))).contains("Không tìm thấy hồ sơ"));
    assert!(all(c)[&p.id].group_id.is_none());
    assert!(err(c.update_profiles_bulk(&json!([]), &json!({ "groupId": g.id }))).contains("Chưa chọn hồ sơ nào"));
    c.update_profiles_bulk(&json!([p.id]), &json!({ "groupId": g.id, "name": "đổi" })).unwrap();
    let after = &all(c)[&p.id];
    assert_eq!(after.group_id.as_deref(), Some(g.id.as_str()));
    assert_eq!(after.name, "P01");
}

// 'assignUnusedProxies gán lần lượt theo thứ tự id truyền vào'
#[tokio::test]
async fn assign_unused_in_order() {
    let env = env().await;
    let c = &env.core;
    let a = proxy(c, "a");
    let b = proxy(c, "b");
    let ps = bulk(c, 2, "P{n}");
    assert_eq!(c.assign_unused_proxies(&json!([ps[1].id, ps[0].id])).unwrap(), 2);
    let by = all(c);
    assert_eq!(by[&ps[1].id].proxy_id.as_deref(), Some(a.as_str()));
    assert_eq!(by[&ps[0].id].proxy_id.as_deref(), Some(b.as_str()));
}

// 'assignUnusedProxies thiếu proxy thì từ chối, không gán một phần'
#[tokio::test]
async fn assign_unused_not_enough() {
    let env = env().await;
    let c = &env.core;
    proxy(c, "a");
    let ps = bulk(c, 2, "P{n}");
    let ids: Vec<&str> = ps.iter().map(|p| p.id.as_str()).collect();
    assert!(err(c.assign_unused_proxies(&json!(ids))).contains("Không đủ proxy chưa dùng: cần 2, có 1"));
    assert!(all(c).values().all(|p| p.proxy_id.is_none()));
}

// 'applyProxyLocale cập nhật hồ sơ có proxy đã kiểm tra tốt, bỏ qua số còn lại kèm lý do'
#[tokio::test]
async fn apply_proxy_locale_updates_and_skips() {
    let env = env().await;
    let c = &env.core;
    let good = proxy(c, "a");
    let unknown = proxy(c, "b");
    let unchecked = proxy(c, "c");
    *env.hooks.check.lock().unwrap() = ok_check("1.1.1.1", "JP", "Asia/Tokyo");
    c.check_proxy(&good).await.unwrap();
    *env.hooks.check.lock().unwrap() = ok_check("2.2.2.2", "ZZ", "Europe/Paris");
    c.check_proxy(&unknown).await.unwrap();
    let base = |n: &str, px: &str| json!({ "name": n, "proxyId": px, "lang": "en-US", "acceptLang": "en-US,en", "timezone": "UTC" });
    let p1 = c.create_profile(&base("p1", &good)).unwrap();
    let p2 = c.create_profile(&base("p2", &unknown)).unwrap();
    let p3 = c.create_profile(&json!({ "name": "p3", "proxyId": unchecked })).unwrap();
    let p4 = c.create_profile(&json!({ "name": "p4" })).unwrap();
    let r = c.apply_proxy_locale(&json!([p1.id, p2.id, p3.id, p4.id])).unwrap();
    assert_eq!(r.updated, 2);
    assert_eq!(
        serde_json::to_value(&r.skipped).unwrap(),
        json!([
            { "id": p3.id, "name": "p3", "reason": "Proxy chưa kiểm tra thành công" },
            { "id": p4.id, "name": "p4", "reason": "Không có proxy" },
        ])
    );
    let by = all(c);
    assert_eq!((by[&p1.id].timezone.as_str(), by[&p1.id].lang.as_str(), by[&p1.id].accept_lang.as_str()), ("Asia/Tokyo", "ja-JP", "ja-JP,ja,en-US,en"));
    assert_eq!((by[&p2.id].timezone.as_str(), by[&p2.id].lang.as_str()), ("Europe/Paris", "en-US"));
}

// 'createProfilesBulk: ghi lỗi ở hồ sơ thứ 3 thì không tạo gì'
#[tokio::test]
async fn create_bulk_rolls_back() {
    let env = env().await;
    trigger(&env.core, "CREATE TEMP TRIGGER fail3 BEFORE INSERT ON profile WHEN (SELECT COUNT(*) FROM profile) >= 2 BEGIN SELECT RAISE(FAIL, 'lỗi ghi giả lập'); END;");
    let e = err(env.core.create_profiles_bulk(&json!({ "count": 5, "namePattern": "P{n}" })));
    assert!(e.contains("lỗi ghi giả lập"), "{e}");
    assert_eq!(count(&env.core), 0);
}

// 'assignUnusedProxies: ghi lỗi ở lần thứ 2 thì không gán gì'
#[tokio::test]
async fn assign_rolls_back() {
    let env = env().await;
    let c = &env.core;
    for h in ["a", "b", "c"] {
        proxy(c, h);
    }
    let ps = bulk(c, 3, "P{n}");
    trigger(c, "CREATE TEMP TRIGGER fail2 BEFORE UPDATE ON profile WHEN (SELECT COUNT(*) FROM profile WHERE proxy_id IS NOT NULL) >= 1 BEGIN SELECT RAISE(FAIL, 'lỗi ghi giả lập'); END;");
    let ids: Vec<&str> = ps.iter().map(|p| p.id.as_str()).collect();
    assert!(err(c.assign_unused_proxies(&json!(ids))).contains("lỗi ghi giả lập"));
    trigger(c, "DROP TRIGGER fail2;");
    assert!(all(c).values().all(|p| p.proxy_id.is_none()));
}

// 'updateProfilesBulk: ghi lỗi ở lần thứ 2 thì không đổi gì'
#[tokio::test]
async fn update_bulk_rolls_back() {
    let env = env().await;
    let c = &env.core;
    let g = c.create_group("G").unwrap();
    let ps = bulk(c, 3, "P{n}");
    trigger(c, "CREATE TEMP TRIGGER fail2 BEFORE UPDATE ON profile WHEN (SELECT COUNT(*) FROM profile WHERE group_id IS NOT NULL) >= 1 BEGIN SELECT RAISE(FAIL, 'lỗi ghi giả lập'); END;");
    let ids: Vec<&str> = ps.iter().map(|p| p.id.as_str()).collect();
    assert!(err(c.update_profiles_bulk(&json!(ids), &json!({ "groupId": g.id }))).contains("lỗi ghi giả lập"));
    trigger(c, "DROP TRIGGER fail2;");
    assert!(all(c).values().all(|p| p.group_id.is_none()));
}

// 'applyProxyLocale: ghi lỗi ở lần thứ 2 thì không đổi gì'
#[tokio::test]
async fn apply_locale_rolls_back() {
    let env = env().await;
    let c = &env.core;
    let xs = [proxy(c, "a"), proxy(c, "b")];
    c.check_proxies(&json!(xs)).await.unwrap();
    let ps: Vec<_> = xs.iter().enumerate().map(|(i, x)| c.create_profile(&json!({ "name": format!("p{i}"), "proxyId": x, "timezone": "UTC" })).unwrap()).collect();
    trigger(c, "CREATE TEMP TRIGGER fail2 BEFORE UPDATE ON profile WHEN (SELECT COUNT(*) FROM profile WHERE timezone <> 'UTC') >= 1 BEGIN SELECT RAISE(FAIL, 'lỗi ghi giả lập'); END;");
    let ids: Vec<&str> = ps.iter().map(|p| p.id.as_str()).collect();
    assert!(err(c.apply_proxy_locale(&json!(ids))).contains("lỗi ghi giả lập"));
    trigger(c, "DROP TRIGGER fail2;");
    assert!(all(c).values().all(|p| p.timezone == "UTC"));
}

// 'assignUnusedProxies và updateProfilesBulk coi id trùng là một hồ sơ'
#[tokio::test]
async fn duplicate_ids_are_one_profile() {
    let env = env().await;
    let c = &env.core;
    let a = proxy(c, "a");
    let g = c.create_group("G").unwrap();
    let p = bulk(c, 1, "P{n}").remove(0);
    assert_eq!(c.assign_unused_proxies(&json!([p.id, p.id])).unwrap(), 1);
    assert_eq!(all(c)[&p.id].proxy_id.as_deref(), Some(a.as_str()));
    assert_eq!(c.update_profiles_bulk(&json!([p.id, p.id]), &json!({ "groupId": g.id })).unwrap(), 1);
}

// 'applyProxyLocale đếm theo hồ sơ riêng biệt'
#[tokio::test]
async fn apply_locale_counts_distinct() {
    let env = env().await;
    let c = &env.core;
    let x = proxy(c, "a");
    c.check_proxy(&x).await.unwrap();
    let p = c.create_profile(&json!({ "name": "p", "proxyId": x })).unwrap();
    let none = c.create_profile(&json!({ "name": "q" })).unwrap();
    let r = c.apply_proxy_locale(&json!([p.id, p.id, none.id, none.id])).unwrap();
    assert_eq!(r.updated, 1);
    assert_eq!(r.skipped.len(), 1);
}

// 'proxyId/groupId sai kiểu bị từ chối, không bị ép thành null'
#[tokio::test]
async fn wrong_typed_refs_rejected() {
    let env = env().await;
    let c = &env.core;
    let x = proxy(c, "a");
    let p = c.create_profile(&json!({ "name": "p", "proxyId": x })).unwrap();
    for bad in [json!(0), json!(false), json!({}), json!([])] {
        for key in ["proxyId", "groupId"] {
            let e = err(c.update_profiles_bulk(&json!([p.id]), &json!({ key: bad })));
            assert!(e.contains("Tham số không hợp lệ"), "{key} {bad}: {e}");
        }
        let e = err(c.create_profiles_bulk(&json!({ "count": 1, "namePattern": "x", "groupId": bad })));
        assert!(e.contains("Tham số không hợp lệ"), "{e}");
        assert!(err(c.update_profile(&p.id, &json!({ "proxyId": bad }))).contains("Tham số không hợp lệ"));
        assert!(err(c.create_profile(&json!({ "name": "y", "groupId": bad }))).contains("Tham số không hợp lệ"));
    }
    assert_eq!(all(c)[&p.id].proxy_id.as_deref(), Some(x.as_str()));
}

// 'tên: giới hạn độ dài, ký tự điều khiển; startIndex tối đa'
#[tokio::test]
async fn name_limits() {
    let env = env().await;
    let c = &env.core;
    let long = "a".repeat(201);
    let cases = [
        (json!({ "count": 1, "namePattern": long }), "Tên hồ sơ tối đa 200 ký tự"),
        (json!({ "count": 1, "namePattern": "a\nb" }), "Tên hồ sơ chứa ký tự không hợp lệ"),
        (json!({ "count": 1, "namePattern": "x", "startIndex": 1_000_000_001i64 }), "Số bắt đầu không hợp lệ"),
        (json!({ "count": 1, "namePattern": "a".repeat(200) }), "Tên hồ sơ tối đa 200 ký tự"),
    ];
    for (input, msg) in cases {
        let e = err(c.create_profiles_bulk(&input));
        assert!(e.contains(msg), "{msg}: {e}");
    }
    assert!(err(c.create_profile(&json!({ "name": "a\u{0}" }))).contains("Tên hồ sơ chứa ký tự không hợp lệ"));
    assert_eq!(count(c), 0);
}

// 'input/patch không phải đối tượng'
#[tokio::test]
async fn non_object_input() {
    let env = env().await;
    let c = &env.core;
    let p = bulk(c, 1, "P{n}").remove(0);
    for bad in [Value::Null, json!([]), json!("x")] {
        assert!(err(c.create_profiles_bulk(&bad)).contains("Tham số không hợp lệ"));
        assert!(err(c.update_profiles_bulk(&json!([p.id]), &bad)).contains("Tham số không hợp lệ"));
    }
}
