use bf_core::store::{ProfileFilter, Store};
use serde_json::json;
use std::path::PathBuf;

pub fn dump(store: &Store) -> serde_json::Value {
    let g = store.lock();
    let snaps: serde_json::Map<String, serde_json::Value> = g
        .get_fingerprint_snapshots()
        .unwrap()
        .into_iter()
        .map(|(k, v)| (k, json!({ "key": v.key, "snapshot": v.snapshot })))
        .collect();
    json!({
        "profiles": g.list_profiles(&ProfileFilter::default()).unwrap(),
        "groups": g.list_groups().unwrap(),
        "proxies": g.list_proxies().unwrap(),
        "extensions": g.list_extensions().unwrap(),
        "profileLinks": g.profile_extension_links().unwrap(),
        "groupLinks": g.group_extension_links().unwrap(),
        "settings": { "capmonster.key": g.get_setting("capmonster.key").unwrap() },
        "snapshots": snaps,
    })
}

#[allow(dead_code)]
fn main() {
    let path = PathBuf::from(std::env::args().nth(1).expect("cần đường dẫn db"));
    let store = Store::open(&path).expect("mở db");
    println!("{}", dump(&store));
}
