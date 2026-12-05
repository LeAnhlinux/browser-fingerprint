//! Đăng nhập giao diện web của `bf server`: một mật khẩu (argon2id), phiên trong bộ nhớ, giới hạn đăng nhập sai.
use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const PASSWORD_FILE: &str = "web-password";
pub const SESSION_COOKIE: &str = "bf_session";
const MIN_LEN: usize = 12;
/// Số IP tối đa được theo dõi trong LoginLimiter.
const MAX_TRACKED: usize = 10_000;

pub fn password_set(data_dir: &Path) -> bool {
    data_dir.join(PASSWORD_FILE).is_file()
}

pub fn set_password(data_dir: &Path, password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_LEN {
        return Err(format!("Mật khẩu cần ít nhất {MIN_LEN} ký tự"));
    }
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default().hash_password(password.as_bytes(), &salt).map_err(|e| e.to_string())?.to_string();
    crate::cli::write_private_file(&data_dir.join(PASSWORD_FILE), &hash).map_err(|e| e.to_string())
}

/// Chặn luồng (argon2 tốn CPU và ~19 MiB bộ nhớ, hàng chục ms): từ handler async
/// phải gọi qua `tokio::task::spawn_blocking`.
pub fn verify_password(data_dir: &Path, password: &str) -> Result<bool, String> {
    let raw = std::fs::read_to_string(data_dir.join(PASSWORD_FILE)).map_err(|_| "Chưa đặt mật khẩu".to_string())?;
    let parsed = PasswordHash::new(raw.trim()).map_err(|_| "File mật khẩu hỏng".to_string())?;
    Ok(Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
}

pub struct Sessions {
    ttl: Duration,
    map: Mutex<HashMap<String, Instant>>,
}

impl Sessions {
    pub fn new(ttl: Duration) -> Self {
        Sessions { ttl, map: Mutex::new(HashMap::new()) }
    }
    pub fn create(&self) -> String {
        let id = hex::encode(rand::random::<[u8; 32]>());
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let ttl = self.ttl;
        m.retain(|_, t| t.elapsed() < ttl);
        m.insert(id.clone(), Instant::now());
        id
    }
    pub fn check(&self, id: &str) -> bool {
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        match m.get_mut(id) {
            Some(t) if t.elapsed() < self.ttl => {
                *t = Instant::now();
                true
            }
            Some(_) => {
                m.remove(id);
                false
            }
            None => false,
        }
    }
    pub fn remove(&self, id: &str) {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }
}

pub struct LoginLimiter {
    max: u32,
    window: Duration,
    map: Mutex<HashMap<IpAddr, (u32, Instant)>>,
}

impl LoginLimiter {
    pub fn new(max: u32, window: Duration) -> Self {
        LoginLimiter { max, window, map: Mutex::new(HashMap::new()) }
    }
    pub fn blocked(&self, ip: IpAddr) -> bool {
        let m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        m.get(&ip).is_some_and(|(n, since)| *n >= self.max && since.elapsed() < self.window)
    }
    /// Giữ chỗ một lần thử nguyên tử: false nếu IP đang bị chặn, ngược lại tăng bộ đếm NGAY (trước khi băm mật khẩu)
    /// để các lần thử song song không cùng lọt qua kiểm tra. Đúng mật khẩu thì gọi `succeeded` để xoá.
    pub fn try_attempt(&self, ip: IpAddr) -> bool {
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if m.get(&ip).is_some_and(|(n, since)| *n >= self.max && since.elapsed() < self.window) {
            return false;
        }
        self.record(&mut m, ip);
        true
    }
    pub fn failed(&self, ip: IpAddr) {
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        self.record(&mut m, ip);
    }
    fn record(&self, m: &mut HashMap<IpAddr, (u32, Instant)>, ip: IpAddr) {
        let window = self.window;
        m.retain(|_, (_, since)| since.elapsed() < window);
        if m.len() >= MAX_TRACKED && !m.contains_key(&ip) {
            // Đầy sau khi dọn: bỏ mục cũ nhất.
            if let Some(oldest) = m.iter().min_by_key(|(_, (_, t))| *t).map(|(k, _)| *k) {
                m.remove(&oldest);
            }
        }
        let e = m.entry(ip).or_insert((0, Instant::now()));
        if e.1.elapsed() >= self.window {
            *e = (0, Instant::now());
        }
        e.0 += 1;
    }
    #[cfg(test)]
    fn len(&self) -> usize {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
    pub fn succeeded(&self, ip: IpAddr) {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).remove(&ip);
    }
}

pub fn origin_ok(origin: Option<&str>, port: u16, public_host: Option<&str>) -> bool {
    let Some(o) = origin.map(str::to_lowercase) else { return false };
    o == format!("http://127.0.0.1:{port}") || o == format!("http://localhost:{port}") || public_host.is_some_and(|h| o.strip_prefix("https://").is_some_and(|a| crate::server::same_public_authority(a, &h.to_lowercase())))
}

pub fn session_cookie(id: &str, secure: bool) -> String {
    format!("{SESSION_COOKIE}={id}; Path=/; HttpOnly; SameSite=Strict; Max-Age=604800{}", if secure { "; Secure" } else { "" })
}

pub fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').filter_map(|p| p.trim().split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;
    use std::time::Duration;

    #[test]
    fn password_roundtrip_and_min_length() {
        let d = tempfile::tempdir().unwrap();
        assert!(!password_set(d.path()));
        assert!(verify_password(d.path(), "x").is_err());
        assert!(set_password(d.path(), "ngan").is_err());
        set_password(d.path(), "mat-khau-dai-du-12").unwrap();
        assert!(password_set(d.path()));
        assert!(verify_password(d.path(), "mat-khau-dai-du-12").unwrap());
        assert!(!verify_password(d.path(), "sai-mat-khau-1234").unwrap());
        let raw = std::fs::read_to_string(d.path().join(PASSWORD_FILE)).unwrap();
        assert!(raw.starts_with("$argon2id$"), "{raw}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.path().join(PASSWORD_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn sessions_expire_and_remove() {
        let s = Sessions::new(Duration::from_millis(50));
        let id = s.create();
        assert_eq!(id.len(), 64);
        assert!(s.check(&id));
        assert!(!s.check("khac"));
        std::thread::sleep(Duration::from_millis(80));
        assert!(!s.check(&id));
        let id2 = s.create();
        s.remove(&id2);
        assert!(!s.check(&id2));
    }

    #[test]
    fn limiter_blocks_after_max_and_resets_on_success() {
        let l = LoginLimiter::new(5, Duration::from_secs(900));
        let ip: IpAddr = "1.2.3.4".parse().unwrap();
        for _ in 0..4 { l.failed(ip); }
        assert!(!l.blocked(ip));
        l.failed(ip);
        assert!(l.blocked(ip));
        assert!(!l.blocked("5.6.7.8".parse().unwrap()));
        let ip2: IpAddr = "9.9.9.9".parse().unwrap();
        l.failed(ip2);
        l.succeeded(ip2);
        for _ in 0..4 { l.failed(ip2); }
        assert!(!l.blocked(ip2));
    }

    #[test]
    fn try_attempt_reserves_atomically_and_resets_on_success() {
        let l = LoginLimiter::new(5, Duration::from_secs(900));
        let ip: IpAddr = "1.2.3.4".parse().unwrap();
        for i in 0..5 {
            assert!(l.try_attempt(ip), "lần {i}");
        }
        assert!(!l.try_attempt(ip));
        assert!(l.try_attempt("5.6.7.8".parse().unwrap()));
        l.succeeded(ip);
        assert!(l.try_attempt(ip));
    }

    #[test]
    fn origin_rules() {
        assert!(origin_ok(Some("https://bf.example.com:9443"), 47800, Some("bf.example.com:9443")));
        assert!(origin_ok(Some("http://127.0.0.1:47800"), 47800, None));
        assert!(origin_ok(Some("http://localhost:47800"), 47800, None));
        assert!(!origin_ok(None, 47800, None));
        assert!(!origin_ok(Some("http://bf.example.com:9443"), 47800, Some("bf.example.com:9443")));
        assert!(!origin_ok(Some("https://evil.com"), 47800, Some("bf.example.com:9443")));
        assert!(!origin_ok(Some("null"), 47800, None));
        // Cổng 443 mặc định: trình duyệt không gửi ":443".
        assert!(origin_ok(Some("https://bf.example.com"), 47800, Some("bf.example.com:443")));
        assert!(origin_ok(Some("https://bf.example.com:443"), 47800, Some("bf.example.com")));
        assert!(!origin_ok(Some("https://evil.com"), 47800, Some("bf.example.com:443")));
        assert!(!origin_ok(Some("http://bf.example.com"), 47800, Some("bf.example.com:443")));
    }

    #[test]
    fn limiter_prunes_expired_and_caps_size() {
        let l = LoginLimiter::new(5, Duration::from_millis(30));
        for i in 0..50u32 {
            l.failed(IpAddr::from(std::net::Ipv4Addr::from(i + 1)));
        }
        assert_eq!(l.len(), 50);
        std::thread::sleep(Duration::from_millis(50));
        l.failed("1.1.1.1".parse().unwrap());
        assert_eq!(l.len(), 1);
        let big = LoginLimiter::new(5, Duration::from_secs(900));
        for i in 0..(MAX_TRACKED as u32 + 500) {
            big.failed(IpAddr::from(std::net::Ipv4Addr::from(i + 1)));
        }
        assert_eq!(big.len(), MAX_TRACKED);
    }

    #[test]
    fn origin_public_host_case_insensitive() {
        assert!(origin_ok(Some("https://bf.example.com"), 47800, Some("BF.Example.com")));
    }

    #[test]
    fn cookies() {
        let c = session_cookie("abc", true);
        assert!(c.starts_with("bf_session=abc;") && c.contains("HttpOnly") && c.contains("SameSite=Strict") && c.contains("Secure") && c.contains("Path=/"));
        assert!(!session_cookie("abc", false).contains("Secure"));
        assert_eq!(cookie_value("a=1; bf_session=xyz; b=2", "bf_session"), Some("xyz"));
        assert_eq!(cookie_value("a=1", "bf_session"), None);
    }
}
