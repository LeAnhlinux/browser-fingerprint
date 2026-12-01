use crate::types::ProxyProtocol;
use serde::Serialize;

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedProxy {
    pub line: usize,
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl std::fmt::Debug for ParsedProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParsedProxy")
            .field("line", &self.line)
            .field("protocol", &self.protocol)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProxyParseError {
    pub line: usize,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct ProxyParseResult {
    pub proxies: Vec<ParsedProxy>,
    pub errors: Vec<ProxyParseError>,
}

const AMBIGUOUS: &str = "Dòng có thể hiểu theo hai cách, hãy ghi dạng giao_thức://user:pass@host:port";
const ADDRESS_ERROR: &str = "Sai định dạng địa chỉ (IPv6 chưa hỗ trợ trong danh sách)";
const TOO_LONG: &str = "Dòng quá dài";
const BAD_FORMAT: &str = "Sai định dạng";
const BAD_PORT: &str = "Cổng không hợp lệ";
const MAX_LINE: usize = 2048;

/// Giống /^[^\s/[\]@:]+$/
fn is_host(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || "/[]@:".contains(c))
}
fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
fn is_host_port(v: &str) -> bool {
    let hp: Vec<&str> = v.split(':').collect();
    hp.len() == 2 && is_host(hp[0]) && is_digits(hp[1])
}
fn decode(v: &str) -> String {
    percent_encoding::percent_decode_str(v).decode_utf8().map(|c| c.into_owned()).unwrap_or_else(|_| v.to_string())
}
fn split_credentials(cred: &str) -> (String, Option<String>) {
    match cred.find(':') {
        Some(i) => (cred[..i].to_string(), Some(cred[i + 1..].to_string())),
        None => (cred.to_string(), None),
    }
}

struct Line {
    protocol: ProxyProtocol,
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
}

/// Lý do lỗi luôn là chuỗi cố định, không bao giờ chứa nội dung dòng (dòng có thể mang mật khẩu).
fn parse_line(raw: &str, default_protocol: ProxyProtocol) -> Result<Line, &'static str> {
    if raw.chars().count() > MAX_LINE {
        return Err(TOO_LONG);
    }
    let mut rest: &str = raw;
    let mut protocol = default_protocol;
    let mut has_scheme = false;
    if let Some(idx) = raw.find("://") {
        let s = &raw[..idx];
        if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) {
            protocol = match s.to_ascii_lowercase().as_str() {
                "http" => ProxyProtocol::Http,
                "socks5" | "socks5h" => ProxyProtocol::Socks5,
                _ => return Err("Giao thức chưa hỗ trợ"),
            };
            rest = raw[idx + 3..].trim_end_matches('/');
            has_scheme = true;
        }
    }
    let at = rest.rfind('@');
    let parts: Vec<&str> = rest.split(':').collect();
    let colon_valid = !has_scheme && parts.len() >= 4 && is_host(parts[0]) && is_digits(parts[1]);
    let at_valid = at.is_some_and(|i| is_host_port(&rest[i + 1..]));
    if colon_valid && at_valid {
        return Err(AMBIGUOUS);
    }
    if has_scheme && at_valid && parts.len() >= 4 && is_host(parts[0]) && is_digits(parts[1]) {
        return Err(AMBIGUOUS);
    }
    let host_port: String;
    let mut username: Option<String>;
    let mut password: Option<String>;
    if colon_valid || (has_scheme && at.is_none() && parts.len() >= 4) {
        host_port = format!("{}:{}", parts[0], parts[1]);
        username = Some(parts[2].to_string());
        password = Some(parts[3..].join(":"));
    } else if let Some(i) = at {
        host_port = rest[i + 1..].to_string();
        let (u, p) = split_credentials(&rest[..i]);
        username = Some(u);
        password = p;
        if has_scheme {
            username = username.map(|u| decode(&u));
            password = password.map(|p| decode(&p));
        }
    } else if parts.len() == 2 {
        host_port = rest.to_string();
        username = None;
        password = None;
    } else {
        return Err(BAD_FORMAT);
    }
    let hp: Vec<&str> = host_port.split(':').collect();
    if hp.len() != 2 || !is_host(hp[0]) {
        return Err(ADDRESS_ERROR);
    }
    if !is_digits(hp[1]) {
        return Err(BAD_PORT);
    }
    let digits = hp[1].trim_start_matches('0');
    let port: u32 = if digits.is_empty() { 0 } else { digits.parse().map_err(|_| BAD_PORT)? };
    if !(1..=65535).contains(&port) {
        return Err(BAD_PORT);
    }
    if username.as_deref() == Some("") {
        return Err("Thiếu tài khoản");
    }
    if password.as_deref() == Some("") {
        password = None;
    }
    Ok(Line { protocol, host: hp[0].to_string(), port: port as u16, username, password })
}

pub fn parse_proxy_list(text: &str, default_protocol: ProxyProtocol) -> ProxyParseResult {
    let mut out = ProxyParseResult::default();
    for (index, raw) in text.split('\n').enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match parse_line(line, default_protocol) {
            Ok(l) => out.proxies.push(ParsedProxy { line: index + 1, protocol: l.protocol, host: l.host, port: l.port, username: l.username, password: l.password }),
            Err(reason) => out.errors.push(ProxyParseError { line: index + 1, reason: reason.to_string() }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ProxyProtocol::{Http, Socks5};
    use std::time::Instant;

    fn p(line: usize, protocol: ProxyProtocol, host: &str, port: u16, u: Option<&str>, pw: Option<&str>) -> ParsedProxy {
        ParsedProxy { line, protocol, host: host.into(), port, username: u.map(Into::into), password: pw.map(Into::into) }
    }
    #[test]
    fn debug_masks_password() {
        let r = parse_proxy_list("http://u:p@ss@h:80", Http);
        let r2 = ParsedProxy { line: 1, protocol: Http, host: "h".into(), port: 80, username: Some("u".into()), password: Some("p@ss".into()) };
        let d = format!("{:?} {:?}", r2, ProxyParseResult { proxies: vec![r2.clone()], errors: vec![] });
        assert!(!d.contains("p@ss") && d.contains("Some(\"***\")"));
        let _ = r;
    }
    fn parse(t: &str) -> ProxyParseResult {
        parse_proxy_list(t, Http)
    }
    fn err(line: usize, reason: &str) -> ProxyParseError {
        ProxyParseError { line, reason: reason.into() }
    }
    const AMBIGUOUS: &str = "Dòng có thể hiểu theo hai cách, hãy ghi dạng giao_thức://user:pass@host:port";

    #[test]
    fn accepts_four_formats() {
        let r = parse("socks5://u1:p1@1.1.1.1:1080\nu2:p2@2.2.2.2:8080\n3.3.3.3:3128:u3:p3\nproxy.example.com:8000");
        assert!(r.errors.is_empty());
        assert_eq!(r.proxies, vec![
            p(1, Socks5, "1.1.1.1", 1080, Some("u1"), Some("p1")),
            p(2, Http, "2.2.2.2", 8080, Some("u2"), Some("p2")),
            p(3, Http, "3.3.3.3", 3128, Some("u3"), Some("p3")),
            p(4, Http, "proxy.example.com", 8000, None, None),
        ]);
    }

    #[test]
    fn default_protocol_when_missing() {
        assert_eq!(parse_proxy_list("1.1.1.1:1080", Socks5).proxies[0].protocol, Socks5);
    }

    #[test]
    fn socks5h_is_socks5_and_uppercase_http_accepted() {
        let r = parse("socks5h://1.1.1.1:1\nHTTP://2.2.2.2:2");
        assert_eq!(r.proxies.iter().map(|p| p.protocol).collect::<Vec<_>>(), vec![Socks5, Http]);
    }

    #[test]
    fn skips_blank_comment_whitespace_and_keeps_original_line_numbers() {
        let r = parse("\n# chú thích\n   1.1.1.1:80  \r\n\n2.2.2.2:81");
        assert_eq!(r.proxies.iter().map(|p| (p.line, p.host.as_str())).collect::<Vec<_>>(), vec![(3, "1.1.1.1"), (5, "2.2.2.2")]);
    }

    #[test]
    fn password_with_colon_and_at() {
        assert_eq!(parse("1.1.1.1:80:user:pa:ss").proxies[0].password.as_deref(), Some("pa:ss"));
        assert_eq!(parse("user:p@ss@1.1.1.1:80").proxies[0], p(1, Http, "1.1.1.1", 80, Some("user"), Some("p@ss")));
    }

    #[test]
    fn decodes_url_credentials_when_scheme_present() {
        assert_eq!(parse("http://us%40er:p%3Ass@1.1.1.1:80").proxies[0], p(1, Http, "1.1.1.1", 80, Some("us@er"), Some("p:ss")));
    }

    #[test]
    fn per_line_errors_without_leaking_line_content() {
        let r = parse("ftp://1.1.1.1:21\nkhong-co-cong\n1.1.1.1:99999\n1.1.1.1:80:chiuser\n:pw@1.1.1.1:80\n1.1.1.1:80");
        assert_eq!(r.proxies.iter().map(|p| p.line).collect::<Vec<_>>(), vec![6]);
        assert_eq!(r.errors.iter().map(|e| e.line).collect::<Vec<_>>(), vec![1, 2, 3, 4, 5]);
        assert_eq!(r.errors[0].reason, "Giao thức chưa hỗ trợ");
        assert_eq!(r.errors[2].reason, "Cổng không hợp lệ");
        for e in &r.errors {
            assert!(!e.reason.contains("1.1.1.1") && !e.reason.contains("chiuser") && !e.reason.contains("pw"), "{}", e.reason);
        }
    }

    #[test]
    fn empty_text_gives_empty_result() {
        assert_eq!(parse("  \n "), ProxyParseResult { proxies: vec![], errors: vec![] });
    }

    #[test]
    fn host_port_user_pass_keeps_at_in_credentials() {
        assert_eq!(parse("1.1.1.1:80:me@x.com:pw").proxies[0], p(1, Http, "1.1.1.1", 80, Some("me@x.com"), Some("pw")));
        assert_eq!(parse("1.1.1.1:80:user:pa@ss").proxies[0], p(1, Http, "1.1.1.1", 80, Some("user"), Some("pa@ss")));
    }

    #[test]
    fn user_pass_at_host_port_with_at_in_username() {
        assert_eq!(parse("me@x.com:pw@1.1.1.1:80").proxies[0], p(1, Http, "1.1.1.1", 80, Some("me@x.com"), Some("pw")));
    }

    #[test]
    fn ambiguous_lines_rejected_not_guessed() {
        let r = parse("1.1.1.1:80:me@x.com:1234\nuser:1234:x@host:80");
        assert!(r.proxies.is_empty());
        assert_eq!(r.errors, vec![err(1, AMBIGUOUS), err(2, AMBIGUOUS)]);
    }

    #[test]
    fn port_validation() {
        assert_eq!(parse("h:0").errors.len(), 1);
        assert_eq!(parse("h:65536").errors.len(), 1);
        assert_eq!(parse("h:00080").proxies[0].port, 80);
    }

    #[test]
    fn empty_password_becomes_none() {
        let a = &parse("u:@1.1.1.1:80").proxies[0];
        assert_eq!((a.username.as_deref(), a.password.as_deref()), (Some("u"), None));
        let b = &parse("1.1.1.1:80:u:").proxies[0];
        assert_eq!((b.username.as_deref(), b.password.as_deref()), (Some("u"), None));
    }

    #[test]
    fn url_forms_and_invalid_addresses() {
        assert_eq!(parse("http://u:p@1.1.1.1:80/").proxies[0], p(1, Http, "1.1.1.1", 80, Some("u"), Some("p")));
        assert_eq!(parse("http://1.1.1.1:80/path").errors.len(), 1);
        assert_eq!(parse("[::1]:80").errors.len(), 1);
        assert_eq!(parse("my host:80").errors.len(), 1);
        assert_eq!(parse("a/b:80").errors.len(), 1);
    }

    #[test]
    fn no_error_reason_contains_host_user_or_password() {
        let lines = [
            "ftp://secrethost:21",
            "secrethost:80:secretuser",
            "secrethost:99999",
            ":secretpw@secrethost:80",
            "1.1.1.1:80:secret@user.com:1234",
            "secretuser:1234:x@secrethost:80",
            "secretuser:secretpw@my secrethost:80",
            "http://secretuser:secretpw@secrethost:80/path",
            "[::1]:80:secretuser:secretpw",
        ];
        let r = parse(&lines.join("\n"));
        assert!(r.proxies.is_empty());
        assert_eq!(r.errors.len(), lines.len());
        for e in &r.errors {
            for bad in ["secret", "1.1.1.1", "user.com", "::1"] {
                assert!(!e.reason.contains(bad), "{} contains {bad}", e.reason);
            }
        }
    }

    #[test]
    fn rejects_overlong_line_fast() {
        let started = Instant::now();
        let r = parse(&format!("http://{}x", "/".repeat(200000)));
        assert!(started.elapsed().as_millis() < 200);
        assert!(r.proxies.is_empty());
        assert_eq!(r.errors, vec![err(1, "Dòng quá dài")]);
    }

    #[test]
    fn scheme_line_readable_two_ways_is_ambiguous() {
        let r = parse("http://1.1.1.1:80:me@x.com:1234");
        assert!(r.proxies.is_empty());
        assert_eq!(r.errors.len(), 1);
        assert!(r.errors[0].reason.contains("hai cách"));
        assert!(!r.errors[0].reason.contains("me@"));
    }

    #[test]
    fn ordinary_scheme_forms_work() {
        let r = parse("http://user:pass@host.example:8080\nsocks5://u%40x:p@h.example:1080\nsocks5://1.1.1.1:80:user:pass");
        assert!(r.errors.is_empty());
        assert_eq!(r.proxies, vec![
            p(1, Http, "host.example", 8080, Some("user"), Some("pass")),
            p(2, Socks5, "h.example", 1080, Some("u@x"), Some("p")),
            p(3, Socks5, "1.1.1.1", 80, Some("user"), Some("pass")),
        ]);
    }
}
