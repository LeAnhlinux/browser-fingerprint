use crate::types::Platform;
use rand::Rng;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostDefaults {
    pub platform: Platform,
    pub lang: String,
    pub accept_lang: String,
    pub timezone: String,
}

pub fn host_platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::Macos
    } else if cfg!(target_os = "windows") {
        Platform::Windows
    } else {
        Platform::Linux
    }
}

/// Giống bản Node: "vi-VN" → "vi-VN,vi"; "en" → "en".
pub fn accept_lang_for(locale: &str) -> String {
    let short = locale.split('-').next().unwrap_or(locale);
    if short == locale {
        locale.to_string()
    } else {
        format!("{locale},{short}")
    }
}

/// Seed trong [1, 2^31 - 1], như randomInt(1, 2 ** 31) của bản Node.
pub fn random_seed() -> i64 {
    rand::thread_rng().gen_range(1..2_147_483_648_i64)
}

pub fn host_defaults() -> HostDefaults {
    let lang = sys_locale::get_locale().unwrap_or_else(|| "en-US".into()).replace('_', "-");
    let timezone = iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into());
    HostDefaults { platform: host_platform(), accept_lang: accept_lang_for(&lang), lang, timezone }
}

use crate::types::Profile;

pub fn fingerprint_args(p: &Profile) -> Vec<String> {
    let mut a = vec![
        format!("--fingerprint={}", p.seed),
        format!("--fingerprint-platform={}", p.platform.as_str()),
        format!("--fingerprint-brand={}", p.brand),
    ];
    if let Some(v) = p.platform_version.as_deref().filter(|v| !v.is_empty()) {
        a.push(format!("--fingerprint-platform-version={v}"));
    }
    if let Some(n) = p.hardware_concurrency.filter(|n| *n != 0) {
        a.push(format!("--fingerprint-hardware-concurrency={n}"));
    }
    a.push(format!("--lang={}", p.lang));
    a.push(format!("--accept-lang={}", p.accept_lang));
    a.push(format!("--timezone={}", p.timezone));
    a
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScreenSpec {
    pub width: i64,
    pub height: i64,
    pub scale: f64,
}

pub fn profile_screen(p: &Profile) -> Option<ScreenSpec> {
    match (p.screen_width, p.screen_height) {
        (Some(w), Some(h)) if w != 0 && h != 0 => Some(ScreenSpec { width: w, height: h, scale: p.screen_scale.unwrap_or(1.0) }),
        _ => None,
    }
}

/// Cờ đi kèm khi giả màn hình: tắt cách ly theo tên miền để iframe dùng chung màn hình giả;
/// cửa sổ mở ra vừa trong màn hình giả.
pub fn screen_args(s: Option<&ScreenSpec>) -> Vec<String> {
    let Some(s) = s else { return vec![] };
    let w = s.width.min(1280);
    let h = 800.min(s.height - 80);
    vec![
        "--disable-site-isolation-trials".into(),
        "--disable-features=IsolateOrigins,site-per-process".into(),
        format!("--window-size={w},{h}"),
    ]
}

/// Khoá thay đổi khi bất kỳ tham số nào ảnh hưởng tới kết quả đo vân tay thay đổi.
pub fn fingerprint_key(p: &Profile, engine_version: &str) -> String {
    let mut parts = vec![engine_version.to_string()];
    parts.extend(fingerprint_args(p));
    parts.join("|")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_lang_like_node() {
        assert_eq!(accept_lang_for("vi-VN"), "vi-VN,vi");
        assert_eq!(accept_lang_for("en"), "en");
    }

    #[test]
    fn seed_in_node_range() {
        for _ in 0..1000 {
            let s = random_seed();
            assert!((1..2_147_483_648).contains(&s));
        }
    }

    #[test]
    fn host_defaults_are_sane() {
        let d = host_defaults();
        assert_eq!(d.platform, host_platform());
        assert!(!d.lang.is_empty() && !d.lang.contains('_'));
        assert!(d.accept_lang.starts_with(&d.lang));
        assert!(!d.timezone.is_empty());
    }

    use crate::types::Profile;

    fn base() -> Profile {
        Profile {
            id: "p1".into(), name: "A".into(), group_id: None, notes: "".into(), seed: 12345, platform: crate::types::Platform::Macos,
            platform_version: None, brand: "Chrome".into(), hardware_concurrency: None, screen_width: None, screen_height: None,
            screen_scale: None, lang: "en-US".into(), accept_lang: "en-US,en".into(), timezone: "America/New_York".into(),
            proxy_id: None, engine_version: None, created_at: 1, last_launched_at: None,
        }
    }

    #[test]
    fn fingerprint_args_required_flags_and_skip_empty_optionals() {
        assert_eq!(fingerprint_args(&base()), vec![
            "--fingerprint=12345", "--fingerprint-platform=macos", "--fingerprint-brand=Chrome",
            "--lang=en-US", "--accept-lang=en-US,en", "--timezone=America/New_York",
        ]);
    }

    #[test]
    fn fingerprint_args_optionals_when_present() {
        let p = Profile { platform_version: Some("15.2.0".into()), hardware_concurrency: Some(8), ..base() };
        let a = fingerprint_args(&p);
        assert!(a.contains(&"--fingerprint-platform-version=15.2.0".to_string()));
        assert!(a.contains(&"--fingerprint-hardware-concurrency=8".to_string()));
        assert_eq!(a.iter().position(|x| x.starts_with("--fingerprint-platform-version")), Some(3));
    }

    #[test]
    fn screen_from_profile_and_args() {
        assert_eq!(profile_screen(&base()), None);
        let p = Profile { screen_width: Some(1366), screen_height: Some(768), ..base() };
        let s = profile_screen(&p).unwrap();
        assert_eq!(s, ScreenSpec { width: 1366, height: 768, scale: 1.0 });
        assert_eq!(screen_args(Some(&s)), vec![
            "--disable-site-isolation-trials", "--disable-features=IsolateOrigins,site-per-process", "--window-size=1280,688",
        ]);
        let big = ScreenSpec { width: 1920, height: 1080, scale: 2.0 };
        assert_eq!(screen_args(Some(&big))[2], "--window-size=1280,800");
        assert!(screen_args(None).is_empty());
    }

    #[test]
    fn key_changes_with_any_fingerprint_input() {
        let p = base();
        assert_eq!(fingerprint_key(&p, "148"), format!("148|{}", fingerprint_args(&p).join("|")));
        assert_ne!(fingerprint_key(&p, "148"), fingerprint_key(&Profile { seed: 1, ..p.clone() }, "148"));
    }
}
