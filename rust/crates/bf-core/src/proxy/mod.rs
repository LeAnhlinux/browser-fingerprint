pub mod bridge;
pub mod check;
pub mod parse;
use crate::types::ProxyProtocol;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};

/// Proxy thật mà cầu nối và bộ kiểm tra đi qua (mật khẩu đã giải mã).
#[derive(Clone, PartialEq, Eq)]
pub struct Upstream {
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl std::fmt::Debug for Upstream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Upstream")
            .field("protocol", &self.protocol)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .finish()
    }
}

fn enc(s: &str) -> String {
    // Giống encodeURIComponent: giữ chữ, số và -_.!~*'()
    const KEEP: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~').remove(b'*').remove(b'\'').remove(b'(').remove(b')');
    utf8_percent_encode(s, KEEP).to_string()
}

impl Upstream {
    /// "socks5h" để proxy tự phân giải tên miền (bản Node đã sửa lộ DNS theo cách này).
    pub fn url(&self) -> String {
        let scheme = match self.protocol {
            ProxyProtocol::Http => "http",
            ProxyProtocol::Socks5 => "socks5h",
        };
        let auth = match self.username.as_deref().filter(|u| !u.is_empty()) {
            Some(u) => format!("{}:{}@", enc(u), enc(self.password.as_deref().unwrap_or(""))),
            None => String::new(),
        };
        let host = if self.host.contains(':') && !self.host.starts_with('[') { format!("[{}]", self.host) } else { self.host.clone() };
        format!("{scheme}://{auth}{host}:{}", self.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_url_like_node_with_socks5h() {
        let s = Upstream { protocol: ProxyProtocol::Socks5, host: "h".into(), port: 1080, username: Some("u@x".into()), password: Some("p:1".into()) };
        assert_eq!(s.url(), "socks5h://u%40x:p%3A1@h:1080");
        let h = Upstream { protocol: ProxyProtocol::Http, host: "h".into(), port: 8080, username: None, password: None };
        assert_eq!(h.url(), "http://h:8080");
        let no_pw = Upstream { protocol: ProxyProtocol::Http, host: "h".into(), port: 1, username: Some("u".into()), password: None };
        assert_eq!(no_pw.url(), "http://u:@h:1");
        let v6 = Upstream { protocol: ProxyProtocol::Socks5, host: "::1".into(), port: 1080, username: None, password: None };
        assert_eq!(v6.url(), "socks5h://[::1]:1080");
        let empty_user = Upstream { protocol: ProxyProtocol::Http, host: "h".into(), port: 1, username: Some("".into()), password: Some("x".into()) };
        assert_eq!(empty_user.url(), "http://h:1");
        assert!(format!("{s:?}").contains("password: Some(\"***\")") && !format!("{s:?}").contains("p:1"));
    }
}
