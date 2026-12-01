#[path = "dump_db.rs"]
mod dump_db;

use bf_core::store::*;
use bf_core::types::*;
use std::path::PathBuf;

fn main() {
    let path = PathBuf::from(std::env::args().nth(1).expect("cần đường dẫn db"));
    let store = Store::open(&path).expect("mở db");
    {
        let g = store.lock();
        let grp = g.create_group("Nhóm Rust").unwrap();
        let x = g.create_proxy(NewProxyRow { protocol: ProxyProtocol::Socks5, host: "r.example".into(), port: 1080, username: Some("u".into()), password_encrypted: Some("t1:cEBzcw==".into()) }).unwrap();
        g.save_proxy_check(&x.id, &ProxyCheckRecord { ok: true, ip: Some("198.51.100.1".into()), country: Some("DE".into()), timezone: Some("Europe/Berlin".into()), error: None }).unwrap();
        g.create_extension(NewExtension { id: "ext-r".into(), name: "R".into(), version: "2.1".into(), path: "/tmp/ext-r".into() }).unwrap();
        let p = g.create_profile(NewProfile { name: "Từ Rust".into(), group_id: Some(grp.id.clone()), proxy_id: Some(x.id.clone()), screen_width: Some(1920), screen_height: Some(1080), screen_scale: Some(1.25), hardware_concurrency: Some(6), lang: Some("de-DE".into()), accept_lang: Some("de-DE,de".into()), timezone: Some("Europe/Berlin".into()), ..Default::default() }).unwrap();
        g.set_profile_extensions(&p.id, &["ext-r".into()]).unwrap();
        g.set_group_extensions(&grp.id, &["ext-r".into()]).unwrap();
        g.save_fingerprint_snapshot(&p.id, "k1", &FingerprintSnapshot { measured_at: 5, engine_version: "148".into(), user_agent: "UA".into(), platform: "Win32".into(), cores: Some(6), memory: Some(8.0), gpu_vendor: Some("V".into()), gpu_renderer: None, languages: vec!["de-DE".into()], timezone: "Europe/Berlin".into() }).unwrap();
        g.mark_launched(&p.id, "148.0.7778.215").unwrap();
        g.set_setting("capmonster.key", Some("t1:S0VZ")).unwrap();
    }
    println!("{}", dump_db::dump(&store));
}
