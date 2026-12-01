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
}
