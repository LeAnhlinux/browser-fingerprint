//! Bộ chia lệnh `bf_call` trên Core thật (nhân giả, secrets `enc:`), thư mục tạm.
use bf_api::ipc::{dispatch, METHODS};
use bf_core::Core;
use serde_json::{json, Value};
use std::sync::Arc;

mod support;
use support::realcore::real_core as env;

async fn call(core: &Arc<Core>, m: &str, args: Value) -> Result<Value, String> {
    dispatch(core, m, args.as_array().unwrap().clone()).await
}

async fn ok(core: &Arc<Core>, m: &str, args: Value) -> Value {
    call(core, m, args.clone()).await.unwrap_or_else(|e| panic!("{m} {args}: {e}"))
}

fn has_whole_float(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.is_f64() && n.as_f64().unwrap().fract() == 0.0,
        Value::Array(a) => a.iter().any(has_whole_float),
        Value::Object(o) => o.values().any(has_whole_float),
        _ => false,
    }
}

const EXPECTED_METHODS: [&str; 34] = [
    "info",
    "listProfiles",
    "createProfile",
    "updateProfile",
    "deleteProfile",
    "measureFingerprint",
    "regenerateFingerprint",
    "capmonsterStatus",
    "setCapMonsterKey",
    "capmonsterBalance",
    "installCapMonsterExtension",
    "listGroups",
    "createGroup",
    "renameGroup",
    "deleteGroup",
    "listProxies",
    "createProxy",
    "updateProxy",
    "deleteProxy",
    "importProxies",
    "checkProxy",
    "checkProxies",
    "createProfilesBulk",
    "updateProfilesBulk",
    "assignUnusedProxies",
    "applyProxyLocale",
    "importCookies",
    "listExtensions",
    "deleteExtension",
    "setProfileExtensions",
    "setGroupExtensions",
    "listGroupExtensions",
    "launch",
    "stop",
];

#[test]
fn methods_are_the_34_in_expected_order() {
    assert_eq!(METHODS.to_vec(), EXPECTED_METHODS.to_vec());
}

#[tokio::test]
async fn every_method_works_with_valid_args() {
    let (core, _d) = env().await;
    let g = ok(&core, "createGroup", json!(["G"])).await;
    let gid = g["id"].as_str().unwrap().to_string();
    assert_eq!(ok(&core, "listGroups", json!([])).await.as_array().unwrap().len(), 1);
    let p = ok(&core, "createProfile", json!([{"name": "A"}])).await;
    let id = p["id"].as_str().unwrap().to_string();
    assert_eq!(ok(&core, "listProfiles", json!([{}])).await.as_array().unwrap().len(), 1);
    assert_eq!(ok(&core, "listProfiles", json!([{"groupId": null}])).await.as_array().unwrap().len(), 1);
    assert_eq!(ok(&core, "listProfiles", json!([{"groupId": gid}])).await.as_array().unwrap().len(), 0);
    let u = ok(&core, "updateProfile", json!([id, {"notes": "x"}])).await;
    assert_eq!(u["notes"], "x");
    let px = ok(&core, "createProxy", json!([{"protocol": "http", "host": "h", "port": 1}])).await;
    let pid = px["id"].as_str().unwrap().to_string();
    assert_eq!(ok(&core, "listProxies", json!([])).await.as_array().unwrap().len(), 1);
    assert_eq!(ok(&core, "updateProxy", json!([pid, {"port": 2}])).await["port"], 2);
    let imp = ok(&core, "importProxies", json!(["h2:3", "http"])).await;
    assert_eq!(imp["created"].as_array().unwrap().len(), 1);
    let bulk = ok(&core, "createProfilesBulk", json!([{"count": 2, "namePattern": "B"}])).await;
    assert_eq!(bulk.as_array().unwrap().len(), 2);
    assert_eq!(ok(&core, "updateProfilesBulk", json!([[id], {"groupId": gid}])).await, json!(1));
    ok(&core, "setProfileExtensions", json!([id, []])).await;
    ok(&core, "setGroupExtensions", json!([gid, []])).await;
    ok(&core, "listGroupExtensions", json!([])).await;
    assert_eq!(ok(&core, "listExtensions", json!([])).await, json!([]));
    ok(&core, "capmonsterStatus", json!([])).await;
    assert_eq!(ok(&core, "setCapMonsterKey", json!([null])).await, Value::Null);
    let info = ok(&core, "info", json!([])).await;
    assert_eq!(info["engineVersion"], "1.2.3");
    let run = ok(&core, "launch", json!([id])).await;
    assert_eq!(run["cdpPort"], 9333);
    assert_eq!(ok(&core, "stop", json!([id])).await, Value::Null);
    ok(&core, "updateProfile", json!([id, {"proxyId": null}])).await;
    ok(&core, "deleteProxy", json!([pid])).await;
    ok(&core, "deleteProfile", json!([id])).await;
    ok(&core, "renameGroup", json!([gid, "H"])).await;
    ok(&core, "deleteGroup", json!([gid])).await;
}

#[tokio::test]
async fn results_match_core_serialization() {
    let (core, _d) = env().await;
    ok(&core, "createGroup", json!(["G"])).await;
    let direct = serde_json::to_value(core.list_groups().unwrap()).unwrap();
    assert_eq!(ok(&core, "listGroups", json!([])).await, direct);
}

#[tokio::test]
async fn unknown_method_is_rejected() {
    let (core, _d) = env().await;
    assert_eq!(call(&core, "xoaHet", json!([])).await, Err("Phương thức không hợp lệ: xoaHet".to_string()));
}

#[tokio::test]
async fn core_errors_pass_through() {
    let (core, _d) = env().await;
    assert_eq!(call(&core, "deleteProfile", json!(["khong-co"])).await, Err("Không tìm thấy hồ sơ".to_string()));
}

#[tokio::test]
async fn non_string_id_is_not_found() {
    let (core, _d) = env().await;
    assert_eq!(call(&core, "deleteProfile", json!([123])).await, Err("Không tìm thấy hồ sơ".to_string()));
}

#[tokio::test]
async fn missing_patch_is_a_core_error() {
    let (core, _d) = env().await;
    let id = ok(&core, "createProfile", json!([{"name": "A"}])).await["id"].as_str().unwrap().to_string();
    assert_eq!(call(&core, "updateProfile", json!([id])).await, Err("Tham số không hợp lệ".to_string()));
}

#[tokio::test]
async fn whole_floats_are_normalized() {
    let (core, _d) = env().await;
    let p = ok(&core, "createProfile", json!([{"name": "S", "screenWidth": 1024, "screenHeight": 768, "screenScale": 1}])).await;
    assert!(!has_whole_float(&p), "{p}");
    assert_eq!(p["screenScale"].to_string(), "1");
    let l = ok(&core, "listProfiles", json!([{}])).await;
    assert!(!has_whole_float(&l), "{l}");
}
