use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Macos,
    Windows,
    Linux,
}

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Macos => "macos",
            Platform::Windows => "windows",
            Platform::Linux => "linux",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "macos" => Some(Platform::Macos),
            "windows" => Some(Platform::Windows),
            "linux" => Some(Platform::Linux),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyProtocol {
    Http,
    Socks5,
}

impl ProxyProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            ProxyProtocol::Http => "http",
            ProxyProtocol::Socks5 => "socks5",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "http" => Some(ProxyProtocol::Http),
            "socks5" => Some(ProxyProtocol::Socks5),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub group_id: Option<String>,
    pub notes: String,
    pub seed: i64,
    pub platform: Platform,
    pub platform_version: Option<String>,
    pub brand: String,
    pub hardware_concurrency: Option<i64>,
    pub screen_width: Option<i64>,
    pub screen_height: Option<i64>,
    pub screen_scale: Option<f64>,
    pub lang: String,
    pub accept_lang: String,
    pub timezone: String,
    pub proxy_id: Option<String>,
    pub engine_version: Option<String>,
    pub created_at: i64,
    pub last_launched_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proxy {
    pub id: String,
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: i64,
    pub username: Option<String>,
    pub password_encrypted: Option<String>,
    pub last_checked_at: Option<i64>,
    pub last_status: Option<CheckStatus>,
    pub last_ip: Option<String>,
    pub last_country: Option<String>,
    pub last_timezone: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub path: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FingerprintSnapshot {
    pub measured_at: i64,
    pub engine_version: String,
    pub user_agent: String,
    pub platform: String,
    pub cores: Option<i64>,
    pub memory: Option<f64>,
    pub gpu_vendor: Option<String>,
    pub gpu_renderer: Option<String>,
    pub languages: Vec<String>,
    pub timezone: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_json_matches_node_shape() {
        let p = Profile {
            id: "i".into(), name: "n".into(), group_id: None, notes: "".into(), seed: 5, platform: Platform::Macos,
            platform_version: None, brand: "Chrome".into(), hardware_concurrency: None, screen_width: Some(1366),
            screen_height: Some(768), screen_scale: Some(1.0), lang: "vi-VN".into(), accept_lang: "vi-VN,vi".into(),
            timezone: "Asia/Ho_Chi_Minh".into(), proxy_id: None, engine_version: None, created_at: 1, last_launched_at: None,
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["platform"], "macos");
        assert_eq!(v["groupId"], serde_json::Value::Null);
        assert_eq!(v["screenScale"], 1.0);
        assert_eq!(v.as_object().unwrap().len(), 19);
    }

    #[test]
    fn proxy_status_lowercase() {
        assert_eq!(serde_json::to_value(CheckStatus::Ok).unwrap(), "ok");
        assert_eq!(serde_json::to_value(ProxyProtocol::Socks5).unwrap(), "socks5");
    }
}
