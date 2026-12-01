use crate::error::{CoreError, Result};
use crate::fingerprint::{host_defaults, random_seed};
use crate::types::*;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// Y hệt MIGRATIONS trong packages/core/src/store.ts. Không được sửa hay thêm cho tới sau 2.0.0.
pub const MIGRATIONS: [&str; 5] = [
    "CREATE TABLE grp (id TEXT PRIMARY KEY, name TEXT NOT NULL);
   CREATE TABLE proxy (
     id TEXT PRIMARY KEY, protocol TEXT NOT NULL, host TEXT NOT NULL, port INTEGER NOT NULL,
     username TEXT, password_encrypted TEXT);
   CREATE TABLE profile (
     id TEXT PRIMARY KEY, name TEXT NOT NULL, group_id TEXT, notes TEXT NOT NULL DEFAULT '',
     seed INTEGER NOT NULL, platform TEXT NOT NULL, platform_version TEXT, brand TEXT NOT NULL,
     hardware_concurrency INTEGER, lang TEXT NOT NULL, accept_lang TEXT NOT NULL, timezone TEXT NOT NULL,
     proxy_id TEXT, engine_version TEXT, created_at INTEGER NOT NULL, last_launched_at INTEGER);",
    "ALTER TABLE proxy ADD COLUMN last_checked_at INTEGER;
   ALTER TABLE proxy ADD COLUMN last_status TEXT;
   ALTER TABLE proxy ADD COLUMN last_ip TEXT;
   ALTER TABLE proxy ADD COLUMN last_country TEXT;
   ALTER TABLE proxy ADD COLUMN last_timezone TEXT;
   ALTER TABLE proxy ADD COLUMN last_error TEXT;",
    "CREATE TABLE extension (id TEXT PRIMARY KEY, name TEXT NOT NULL, version TEXT NOT NULL, path TEXT NOT NULL, created_at INTEGER NOT NULL);
   CREATE TABLE profile_extension (profile_id TEXT NOT NULL, extension_id TEXT NOT NULL, PRIMARY KEY (profile_id, extension_id));
   CREATE TABLE group_extension (group_id TEXT NOT NULL, extension_id TEXT NOT NULL, PRIMARY KEY (group_id, extension_id));",
    "ALTER TABLE profile ADD COLUMN screen_width INTEGER;
   ALTER TABLE profile ADD COLUMN screen_height INTEGER;
   ALTER TABLE profile ADD COLUMN screen_scale REAL;
   ALTER TABLE profile ADD COLUMN fp_key TEXT;
   ALTER TABLE profile ADD COLUMN fp_snapshot TEXT;",
    "CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
];

const NEWER_DB: &str = "Cơ sở dữ liệu được tạo bởi bản ứng dụng mới hơn. Hãy cập nhật ứng dụng.";

pub(crate) fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[derive(Debug, Clone, Default)]
pub struct NewProfile {
    pub name: String,
    pub group_id: Option<String>,
    pub notes: Option<String>,
    pub platform: Option<Platform>,
    pub platform_version: Option<String>,
    pub brand: Option<String>,
    pub hardware_concurrency: Option<i64>,
    pub screen_width: Option<i64>,
    pub screen_height: Option<i64>,
    pub screen_scale: Option<f64>,
    pub lang: Option<String>,
    pub accept_lang: Option<String>,
    pub timezone: Option<String>,
    pub proxy_id: Option<String>,
}

/// `None`: không đổi. Với cột cho phép null: `Some(None)` đặt null.
#[derive(Debug, Clone, Default)]
pub struct ProfilePatch {
    pub name: Option<String>,
    pub group_id: Option<Option<String>>,
    pub notes: Option<String>,
    pub platform: Option<Platform>,
    pub platform_version: Option<Option<String>>,
    pub brand: Option<String>,
    pub hardware_concurrency: Option<Option<i64>>,
    pub screen_width: Option<Option<i64>>,
    pub screen_height: Option<Option<i64>>,
    pub screen_scale: Option<Option<f64>>,
    pub lang: Option<String>,
    pub accept_lang: Option<String>,
    pub timezone: Option<String>,
    pub proxy_id: Option<Option<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum GroupFilter {
    #[default]
    Any,
    None,
    Id(String),
}

#[derive(Debug, Clone, Default)]
pub struct ProfileFilter {
    pub search: Option<String>,
    pub group_id: GroupFilter,
}

#[derive(Debug, Clone)]
pub struct NewProxyRow {
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: i64,
    pub username: Option<String>,
    pub password_encrypted: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ProxyRowPatch {
    pub protocol: Option<ProxyProtocol>,
    pub host: Option<String>,
    pub port: Option<i64>,
    pub username: Option<Option<String>>,
    pub password_encrypted: Option<Option<String>>,
}

#[derive(Debug, Clone)]
pub struct ProxyCheckRecord {
    pub ok: bool,
    pub ip: Option<String>,
    pub country: Option<String>,
    pub timezone: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewExtension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StoredSnapshot {
    pub key: String,
    pub snapshot: FingerprintSnapshot,
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Store")
    }
}

pub struct StoreGuard<'a> {
    pub(crate) conn: MutexGuard<'a, Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Store> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Store> {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > MIGRATIONS.len() as i64 {
            return Err(CoreError::user(NEWER_DB));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
            tx.commit()?;
        }
        Ok(Store { conn: Mutex::new(conn) })
    }

    pub fn lock(&self) -> StoreGuard<'_> {
        StoreGuard { conn: self.conn.lock().unwrap_or_else(|e| e.into_inner()) }
    }
}

fn opt_str(r: &Row, col: &str) -> rusqlite::Result<Option<String>> {
    r.get(col)
}

fn to_profile(r: &Row) -> rusqlite::Result<Profile> {
    let platform: String = r.get("platform")?;
    Ok(Profile {
        id: r.get("id")?,
        name: r.get("name")?,
        group_id: opt_str(r, "group_id")?,
        notes: r.get("notes")?,
        seed: r.get("seed")?,
        platform: Platform::parse(&platform).unwrap_or(Platform::Linux),
        platform_version: opt_str(r, "platform_version")?,
        brand: r.get("brand")?,
        hardware_concurrency: r.get("hardware_concurrency")?,
        screen_width: r.get("screen_width")?,
        screen_height: r.get("screen_height")?,
        screen_scale: r.get("screen_scale")?,
        lang: r.get("lang")?,
        accept_lang: r.get("accept_lang")?,
        timezone: r.get("timezone")?,
        proxy_id: opt_str(r, "proxy_id")?,
        engine_version: opt_str(r, "engine_version")?,
        created_at: r.get("created_at")?,
        last_launched_at: r.get("last_launched_at")?,
    })
}

fn to_proxy(r: &Row) -> rusqlite::Result<Proxy> {
    let protocol: String = r.get("protocol")?;
    let status: Option<String> = r.get("last_status")?;
    Ok(Proxy {
        id: r.get("id")?,
        protocol: ProxyProtocol::parse(&protocol).unwrap_or(ProxyProtocol::Http),
        host: r.get("host")?,
        port: r.get("port")?,
        username: opt_str(r, "username")?,
        password_encrypted: opt_str(r, "password_encrypted")?,
        last_checked_at: r.get("last_checked_at")?,
        last_status: match status.as_deref() {
            Some("ok") => Some(CheckStatus::Ok),
            Some("fail") => Some(CheckStatus::Fail),
            _ => None,
        },
        last_ip: opt_str(r, "last_ip")?,
        last_country: opt_str(r, "last_country")?,
        last_timezone: opt_str(r, "last_timezone")?,
        last_error: opt_str(r, "last_error")?,
    })
}

fn to_extension(r: &Row) -> rusqlite::Result<Extension> {
    Ok(Extension { id: r.get("id")?, name: r.get("name")?, version: r.get("version")?, path: r.get("path")?, created_at: r.get("created_at")? })
}

fn text(v: Option<String>) -> Value {
    v.map(Value::Text).unwrap_or(Value::Null)
}
fn int(v: Option<i64>) -> Value {
    v.map(Value::Integer).unwrap_or(Value::Null)
}
fn real(v: Option<f64>) -> Value {
    v.map(Value::Real).unwrap_or(Value::Null)
}

impl StoreGuard<'_> {
    /// Chạy SQL tuỳ ý (chỉ cho test, ví dụ tạo trigger giả lập lỗi ghi).
    #[doc(hidden)]
    pub fn execute_batch_for_test(&self, sql: &str) -> Result<()> {
        self.conn.execute_batch(sql)?;
        Ok(())
    }

    /// Chạy f trong một transaction. Không được gọi lồng nhau.
    pub fn transaction<T>(&self, f: impl FnOnce(&StoreGuard) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN")?;
        match f(self) {
            Ok(v) => {
                if let Err(e) = self.conn.execute_batch("COMMIT") {
                    // COMMIT lỗi (vd. ràng buộc hoãn): huỷ giao dịch còn mở, giữ lỗi COMMIT.
                    let _ = self.conn.execute_batch("ROLLBACK");
                    return Err(e.into());
                }
                Ok(v)
            }
            Err(e) => {
                // SQLite có thể đã tự rollback; không để lỗi ROLLBACK che lỗi gốc.
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    fn patch(&self, table: &str, id: &str, sets: Vec<(&str, Value)>) -> Result<()> {
        if sets.is_empty() {
            return Ok(());
        }
        let cols = sets.iter().map(|(c, _)| format!("{c} = ?")).collect::<Vec<_>>().join(", ");
        let mut values: Vec<Value> = sets.into_iter().map(|(_, v)| v).collect();
        values.push(Value::Text(id.to_string()));
        self.conn.execute(&format!("UPDATE {table} SET {cols} WHERE id = ?"), params_from_iter(values))?;
        Ok(())
    }

    // ---- nhóm ----
    pub fn create_group(&self, name: &str) -> Result<Group> {
        let g = Group { id: uuid::Uuid::new_v4().to_string(), name: name.to_string() };
        self.conn.execute("INSERT INTO grp (id, name) VALUES (?, ?)", params![g.id, g.name])?;
        Ok(g)
    }

    pub fn list_groups(&self) -> Result<Vec<Group>> {
        let mut st = self.conn.prepare("SELECT id, name FROM grp ORDER BY name")?;
        let rows = st.query_map([], |r| Ok(Group { id: r.get(0)?, name: r.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn rename_group(&self, id: &str, name: &str) -> Result<()> {
        self.conn.execute("UPDATE grp SET name = ? WHERE id = ?", params![name, id])?;
        Ok(())
    }

    pub fn delete_group(&self, id: &str) -> Result<()> {
        self.transaction(|t| {
            t.conn.execute("UPDATE profile SET group_id = NULL WHERE group_id = ?", [id])?;
            t.conn.execute("DELETE FROM group_extension WHERE group_id = ?", [id])?;
            t.conn.execute("DELETE FROM grp WHERE id = ?", [id])?;
            Ok(())
        })
    }

    // ---- proxy ----
    pub fn create_proxy(&self, input: NewProxyRow) -> Result<Proxy> {
        let id = uuid::Uuid::new_v4().to_string();
        self.conn.execute(
            "INSERT INTO proxy (id, protocol, host, port, username, password_encrypted) VALUES (?, ?, ?, ?, ?, ?)",
            params![id, input.protocol.as_str(), input.host, input.port, input.username, input.password_encrypted],
        )?;
        self.get_proxy(&id)?.ok_or_else(|| CoreError::Internal("proxy vừa tạo không đọc lại được".into()))
    }

    pub fn get_proxy(&self, id: &str) -> Result<Option<Proxy>> {
        Ok(self.conn.query_row("SELECT * FROM proxy WHERE id = ?", [id], to_proxy).optional()?)
    }

    pub fn list_proxies(&self) -> Result<Vec<Proxy>> {
        let mut st = self.conn.prepare("SELECT * FROM proxy ORDER BY host, port")?;
        let rows = st.query_map([], to_proxy)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn update_proxy(&self, id: &str, p: ProxyRowPatch) -> Result<Proxy> {
        let mut sets = Vec::new();
        if let Some(v) = p.protocol { sets.push(("protocol", Value::Text(v.as_str().into()))); }
        if let Some(v) = p.host { sets.push(("host", Value::Text(v))); }
        if let Some(v) = p.port { sets.push(("port", Value::Integer(v))); }
        if let Some(v) = p.username { sets.push(("username", text(v))); }
        if let Some(v) = p.password_encrypted { sets.push(("password_encrypted", text(v))); }
        self.patch("proxy", id, sets)?;
        self.get_proxy(id)?.ok_or_else(|| CoreError::user("Không tìm thấy proxy"))
    }

    pub fn save_proxy_check(&self, id: &str, r: &ProxyCheckRecord) -> Result<()> {
        self.conn.execute(
            "UPDATE proxy SET last_checked_at = ?, last_status = ?, last_ip = ?, last_country = ?, last_timezone = ?, last_error = ? WHERE id = ?",
            params![now_ms(), if r.ok { "ok" } else { "fail" }, r.ip, r.country, r.timezone, r.error, id],
        )?;
        Ok(())
    }

    pub fn clear_proxy_check(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE proxy SET last_checked_at = NULL, last_status = NULL, last_ip = NULL, last_country = NULL, last_timezone = NULL, last_error = NULL WHERE id = ?",
            [id],
        )?;
        Ok(())
    }

    pub fn delete_proxy(&self, id: &str) -> Result<()> {
        self.transaction(|t| {
            t.conn.execute("UPDATE profile SET proxy_id = NULL WHERE proxy_id = ?", [id])?;
            t.conn.execute("DELETE FROM proxy WHERE id = ?", [id])?;
            Ok(())
        })
    }

    // ---- hồ sơ ----
    pub fn create_profile(&self, i: NewProfile) -> Result<Profile> {
        let d = host_defaults();
        let p = Profile {
            id: uuid::Uuid::new_v4().to_string(),
            name: i.name,
            group_id: i.group_id,
            notes: i.notes.unwrap_or_default(),
            seed: random_seed(),
            platform: i.platform.unwrap_or(d.platform),
            platform_version: i.platform_version,
            brand: i.brand.unwrap_or_else(|| "Chrome".into()),
            hardware_concurrency: i.hardware_concurrency,
            screen_width: i.screen_width,
            screen_height: i.screen_height,
            screen_scale: i.screen_scale,
            lang: i.lang.unwrap_or(d.lang),
            accept_lang: i.accept_lang.unwrap_or(d.accept_lang),
            timezone: i.timezone.unwrap_or(d.timezone),
            proxy_id: i.proxy_id,
            engine_version: None,
            created_at: now_ms(),
            last_launched_at: None,
        };
        self.conn.execute(
            "INSERT INTO profile (id, name, group_id, notes, seed, platform, platform_version, brand, hardware_concurrency,
               screen_width, screen_height, screen_scale, lang, accept_lang, timezone, proxy_id, engine_version, created_at, last_launched_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![p.id, p.name, p.group_id, p.notes, p.seed, p.platform.as_str(), p.platform_version, p.brand, p.hardware_concurrency,
                p.screen_width, p.screen_height, p.screen_scale, p.lang, p.accept_lang, p.timezone, p.proxy_id, p.engine_version, p.created_at, p.last_launched_at],
        )?;
        Ok(p)
    }

    pub fn get_profile(&self, id: &str) -> Result<Option<Profile>> {
        Ok(self.conn.query_row("SELECT * FROM profile WHERE id = ?", [id], to_profile).optional()?)
    }

    pub fn list_profiles(&self, f: &ProfileFilter) -> Result<Vec<Profile>> {
        let mut wh: Vec<&str> = Vec::new();
        let mut ps: Vec<Value> = Vec::new();
        if let Some(s) = f.search.as_deref().filter(|s| !s.is_empty()) {
            wh.push("name LIKE ?");
            ps.push(Value::Text(format!("%{s}%")));
        }
        match &f.group_id {
            GroupFilter::Any => {}
            GroupFilter::None => wh.push("group_id IS NULL"),
            GroupFilter::Id(g) => {
                wh.push("group_id = ?");
                ps.push(Value::Text(g.clone()));
            }
        }
        let w = if wh.is_empty() { String::new() } else { format!("WHERE {}", wh.join(" AND ")) };
        let mut st = self.conn.prepare(&format!("SELECT * FROM profile {w} ORDER BY created_at, name"))?;
        let rows = st.query_map(params_from_iter(ps), to_profile)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn update_profile(&self, id: &str, p: ProfilePatch) -> Result<Profile> {
        let mut s = Vec::new();
        if let Some(v) = p.name { s.push(("name", Value::Text(v))); }
        if let Some(v) = p.group_id { s.push(("group_id", text(v))); }
        if let Some(v) = p.notes { s.push(("notes", Value::Text(v))); }
        if let Some(v) = p.platform { s.push(("platform", Value::Text(v.as_str().into()))); }
        if let Some(v) = p.platform_version { s.push(("platform_version", text(v))); }
        if let Some(v) = p.brand { s.push(("brand", Value::Text(v))); }
        if let Some(v) = p.hardware_concurrency { s.push(("hardware_concurrency", int(v))); }
        if let Some(v) = p.screen_width { s.push(("screen_width", int(v))); }
        if let Some(v) = p.screen_height { s.push(("screen_height", int(v))); }
        if let Some(v) = p.screen_scale { s.push(("screen_scale", real(v))); }
        if let Some(v) = p.lang { s.push(("lang", Value::Text(v))); }
        if let Some(v) = p.accept_lang { s.push(("accept_lang", Value::Text(v))); }
        if let Some(v) = p.timezone { s.push(("timezone", Value::Text(v))); }
        if let Some(v) = p.proxy_id { s.push(("proxy_id", text(v))); }
        self.patch("profile", id, s)?;
        self.get_profile(id)?.ok_or_else(|| CoreError::user("Không tìm thấy hồ sơ"))
    }

    pub fn set_seed(&self, id: &str, seed: i64) -> Result<()> {
        self.conn.execute("UPDATE profile SET seed = ?, fp_key = NULL, fp_snapshot = NULL WHERE id = ?", params![seed, id])?;
        Ok(())
    }

    pub fn get_fingerprint_snapshots(&self) -> Result<BTreeMap<String, StoredSnapshot>> {
        let mut st = self.conn.prepare("SELECT id, fp_key, fp_snapshot FROM profile WHERE fp_snapshot IS NOT NULL")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?)))?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (id, key, raw) = row?;
            // Dữ liệu hỏng thì bỏ qua, như bản Node.
            if let Ok(snapshot) = serde_json::from_str::<FingerprintSnapshot>(&raw) {
                out.insert(id, StoredSnapshot { key: key.unwrap_or_default(), snapshot });
            }
        }
        Ok(out)
    }

    pub fn save_fingerprint_snapshot(&self, id: &str, key: &str, snap: &FingerprintSnapshot) -> Result<()> {
        self.conn.execute("UPDATE profile SET fp_key = ?, fp_snapshot = ? WHERE id = ?", params![key, serde_json::to_string(snap)?, id])?;
        Ok(())
    }

    pub fn delete_profile(&self, id: &str) -> Result<()> {
        self.transaction(|t| {
            t.conn.execute("DELETE FROM profile_extension WHERE profile_id = ?", [id])?;
            t.conn.execute("DELETE FROM profile WHERE id = ?", [id])?;
            Ok(())
        })
    }

    pub fn mark_launched(&self, id: &str, engine_version: &str) -> Result<()> {
        self.conn.execute("UPDATE profile SET engine_version = ?, last_launched_at = ? WHERE id = ?", params![engine_version, now_ms(), id])?;
        Ok(())
    }

    // ---- extension ----
    pub fn create_extension(&self, i: NewExtension) -> Result<Extension> {
        self.conn.execute(
            "INSERT INTO extension (id, name, version, path, created_at) VALUES (?, ?, ?, ?, ?)",
            params![i.id, i.name, i.version, i.path, now_ms()],
        )?;
        self.get_extension(&i.id)?.ok_or_else(|| CoreError::Internal("extension vừa tạo không đọc lại được".into()))
    }

    pub fn get_extension(&self, id: &str) -> Result<Option<Extension>> {
        Ok(self.conn.query_row("SELECT * FROM extension WHERE id = ?", [id], to_extension).optional()?)
    }

    pub fn list_extensions(&self) -> Result<Vec<Extension>> {
        let mut st = self.conn.prepare("SELECT * FROM extension ORDER BY created_at, rowid")?;
        let rows = st.query_map([], to_extension)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn update_extension(&self, id: &str, name: &str, version: &str) -> Result<()> {
        self.conn.execute("UPDATE extension SET name = ?, version = ? WHERE id = ?", params![name, version, id])?;
        Ok(())
    }

    pub fn delete_extension(&self, id: &str) -> Result<()> {
        self.transaction(|t| {
            t.conn.execute("DELETE FROM profile_extension WHERE extension_id = ?", [id])?;
            t.conn.execute("DELETE FROM group_extension WHERE extension_id = ?", [id])?;
            t.conn.execute("DELETE FROM extension WHERE id = ?", [id])?;
            Ok(())
        })
    }

    /// Thay toàn bộ extension gán riêng cho hồ sơ. Không tự mở transaction: người gọi bọc.
    pub fn set_profile_extensions(&self, profile_id: &str, ids: &[String]) -> Result<()> {
        self.conn.execute("DELETE FROM profile_extension WHERE profile_id = ?", [profile_id])?;
        let mut st = self.conn.prepare("INSERT INTO profile_extension (profile_id, extension_id) VALUES (?, ?)")?;
        for e in ids {
            st.execute(params![profile_id, e])?;
        }
        Ok(())
    }

    /// Thay toàn bộ extension gán cho nhóm. Không tự mở transaction: người gọi bọc.
    pub fn set_group_extensions(&self, group_id: &str, ids: &[String]) -> Result<()> {
        self.conn.execute("DELETE FROM group_extension WHERE group_id = ?", [group_id])?;
        let mut st = self.conn.prepare("INSERT INTO group_extension (group_id, extension_id) VALUES (?, ?)")?;
        for e in ids {
            st.execute(params![group_id, e])?;
        }
        Ok(())
    }

    fn links(&self, sql: &str) -> Result<BTreeMap<String, Vec<String>>> {
        let mut st = self.conn.prepare(sql)?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in rows {
            let (owner, ext) = row?;
            out.entry(owner).or_default().push(ext);
        }
        Ok(out)
    }

    pub fn profile_extension_links(&self) -> Result<BTreeMap<String, Vec<String>>> {
        self.links("SELECT profile_id, extension_id FROM profile_extension ORDER BY rowid")
    }

    pub fn group_extension_links(&self) -> Result<BTreeMap<String, Vec<String>>> {
        self.links("SELECT group_id, extension_id FROM group_extension ORDER BY rowid")
    }

    /// Extension gán riêng cho hồ sơ cộng với extension của nhóm nó, không trùng.
    pub fn extensions_for_profile(&self, profile_id: &str) -> Result<Vec<Extension>> {
        let mut st = self.conn.prepare(
            "SELECT * FROM extension WHERE id IN (SELECT extension_id FROM profile_extension WHERE profile_id = ?1)
               OR id IN (SELECT ge.extension_id FROM group_extension ge JOIN profile p ON p.group_id = ge.group_id WHERE p.id = ?1)
               ORDER BY created_at, rowid",
        )?;
        let rows = st.query_map([profile_id], to_extension)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- cài đặt ----
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM setting WHERE key = ?", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            None => self.conn.execute("DELETE FROM setting WHERE key = ?", [key])?,
            Some(v) => self.conn.execute(
                "INSERT INTO setting (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, v],
            )?,
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::host_defaults;

    fn mem() -> Store { Store::open_in_memory().unwrap() }
    fn np(name: &str) -> NewProfile { NewProfile { name: name.into(), ..Default::default() } }

    #[test]
    fn create_profile_with_host_defaults_and_random_seed() {
        let s = mem(); let g = s.lock();
        let p = g.create_profile(np("IG-US-01")).unwrap();
        let d = host_defaults();
        assert_eq!(p.name, "IG-US-01");
        assert_eq!(p.platform, d.platform);
        assert_eq!(p.timezone, d.timezone);
        assert_eq!(p.brand, "Chrome");
        assert!(p.seed > 0);
        assert_eq!(p.group_id, None);
        assert_eq!(g.get_profile(&p.id).unwrap(), Some(p));
    }

    #[test]
    fn two_profiles_have_different_seeds() {
        let s = mem(); let g = s.lock();
        assert_ne!(g.create_profile(np("a")).unwrap().seed, g.create_profile(np("b")).unwrap().seed);
    }

    #[test]
    fn update_keeps_seed() {
        let s = mem(); let g = s.lock();
        let p = g.create_profile(np("a")).unwrap();
        let u = g.update_profile(&p.id, ProfilePatch { name: Some("b".into()), timezone: Some("Asia/Tokyo".into()), hardware_concurrency: Some(Some(8)), ..Default::default() }).unwrap();
        assert_eq!((u.name.as_str(), u.timezone.as_str(), u.hardware_concurrency, u.seed), ("b", "Asia/Tokyo", Some(8), p.seed));
    }

    #[test]
    fn filter_by_search_and_group() {
        let s = mem(); let g = s.lock();
        let grp = g.create_group("G").unwrap();
        g.create_profile(NewProfile { name: "alpha".into(), group_id: Some(grp.id.clone()), ..Default::default() }).unwrap();
        g.create_profile(np("beta")).unwrap();
        let names = |f: ProfileFilter| g.list_profiles(&f).unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names(ProfileFilter { search: Some("lph".into()), group_id: GroupFilter::Any }), ["alpha"]);
        assert_eq!(names(ProfileFilter { search: None, group_id: GroupFilter::Id(grp.id.clone()) }), ["alpha"]);
        assert_eq!(names(ProfileFilter { search: None, group_id: GroupFilter::None }), ["beta"]);
        assert_eq!(names(ProfileFilter::default()), ["alpha", "beta"]);
    }

    #[test]
    fn delete_group_unassigns_profiles_and_links() {
        let s = mem(); let g = s.lock();
        let grp = g.create_group("G").unwrap();
        let p = g.create_profile(NewProfile { name: "a".into(), group_id: Some(grp.id.clone()), ..Default::default() }).unwrap();
        g.create_extension(NewExtension { id: "e".into(), name: "E".into(), version: "1".into(), path: "/x".into() }).unwrap();
        g.set_group_extensions(&grp.id, &["e".into()]).unwrap();
        g.delete_group(&grp.id).unwrap();
        assert_eq!(g.get_profile(&p.id).unwrap().unwrap().group_id, None);
        assert!(g.list_groups().unwrap().is_empty());
        assert!(g.group_extension_links().unwrap().is_empty());
    }

    #[test]
    fn rename_group_and_sorted_by_name() {
        let s = mem(); let g = s.lock();
        let b = g.create_group("b").unwrap();
        g.create_group("a").unwrap();
        g.rename_group(&b.id, "c").unwrap();
        assert_eq!(g.list_groups().unwrap().into_iter().map(|x| x.name).collect::<Vec<_>>(), ["a", "c"]);
    }

    #[test]
    fn proxy_crud_and_delete_unassigns() {
        let s = mem(); let g = s.lock();
        let x = g.create_proxy(NewProxyRow { protocol: ProxyProtocol::Socks5, host: "h".into(), port: 1080, username: Some("u".into()), password_encrypted: Some("v10x".into()) }).unwrap();
        assert_eq!((x.port, x.username.as_deref(), x.password_encrypted.as_deref(), x.last_status), (1080, Some("u"), Some("v10x"), None));
        let u = g.update_proxy(&x.id, ProxyRowPatch { port: Some(2000), username: Some(None), ..Default::default() }).unwrap();
        assert_eq!((u.port, u.username), (2000, None));
        let p = g.create_profile(NewProfile { name: "a".into(), proxy_id: Some(x.id.clone()), ..Default::default() }).unwrap();
        g.delete_proxy(&x.id).unwrap();
        assert_eq!(g.get_proxy(&x.id).unwrap(), None);
        assert_eq!(g.get_profile(&p.id).unwrap().unwrap().proxy_id, None);
    }

    #[test]
    fn save_and_clear_proxy_check() {
        let s = mem(); let g = s.lock();
        let x = g.create_proxy(NewProxyRow { protocol: ProxyProtocol::Http, host: "h".into(), port: 1, username: None, password_encrypted: None }).unwrap();
        g.save_proxy_check(&x.id, &ProxyCheckRecord { ok: true, ip: Some("1.2.3.4".into()), country: Some("JP".into()), timezone: Some("Asia/Tokyo".into()), error: None }).unwrap();
        let c = g.get_proxy(&x.id).unwrap().unwrap();
        assert_eq!((c.last_status, c.last_ip.as_deref(), c.last_country.as_deref()), (Some(CheckStatus::Ok), Some("1.2.3.4"), Some("JP")));
        assert!(c.last_checked_at.unwrap() > 0);
        g.save_proxy_check(&x.id, &ProxyCheckRecord { ok: false, ip: None, country: None, timezone: None, error: Some("hỏng".into()) }).unwrap();
        assert_eq!(g.get_proxy(&x.id).unwrap().unwrap().last_status, Some(CheckStatus::Fail));
        g.clear_proxy_check(&x.id).unwrap();
        let c = g.get_proxy(&x.id).unwrap().unwrap();
        assert_eq!((c.last_checked_at, c.last_status, c.last_error), (None, None, None));
    }

    #[test]
    fn mark_launched_and_delete_profile() {
        let s = mem(); let g = s.lock();
        let p = g.create_profile(np("a")).unwrap();
        g.mark_launched(&p.id, "148.0").unwrap();
        let q = g.get_profile(&p.id).unwrap().unwrap();
        assert_eq!(q.engine_version.as_deref(), Some("148.0"));
        assert!(q.last_launched_at.unwrap() >= p.created_at);
        g.delete_profile(&p.id).unwrap();
        assert_eq!(g.get_profile(&p.id).unwrap(), None);
    }

    #[test]
    fn data_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        let id = { let s = Store::open(&path).unwrap(); let g = s.lock(); g.create_profile(np("a")).unwrap().id };
        let s = Store::open(&path).unwrap();
        assert_eq!(s.lock().get_profile(&id).unwrap().unwrap().name, "a");
    }

    #[test]
    fn upgrades_phase1_db_without_losing_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(MIGRATIONS[0]).unwrap();
            c.execute_batch("PRAGMA user_version = 1;
              INSERT INTO profile (id, name, notes, seed, platform, brand, lang, accept_lang, timezone, created_at)
              VALUES ('p1', 'cũ', '', 7, 'macos', 'Chrome', 'vi-VN', 'vi-VN,vi', 'Asia/Ho_Chi_Minh', 1);").unwrap();
        }
        let s = Store::open(&path).unwrap();
        let p = s.lock().get_profile("p1").unwrap().unwrap();
        assert_eq!((p.name.as_str(), p.seed, p.screen_width), ("cũ", 7, None));
        let v: i64 = rusqlite::Connection::open(&path).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 5);
    }

    #[test]
    fn refuses_db_from_newer_app_and_does_not_touch_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        rusqlite::Connection::open(&path).unwrap().execute_batch("PRAGMA user_version = 6;").unwrap();
        let before = std::fs::read(&path).unwrap();
        match Store::open(&path) {
            Err(CoreError::User(m)) => assert_eq!(m, "Cơ sở dữ liệu được tạo bởi bản ứng dụng mới hơn. Hãy cập nhật ứng dụng."),
            other => panic!("phải từ chối: {other:?}"),
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn transaction_rolls_back_on_error_and_returns_original_error() {
        let s = mem(); let g = s.lock();
        let r: Result<()> = g.transaction(|t| { t.create_group("x")?; Err(CoreError::user("gốc")) });
        assert_eq!(r.unwrap_err().to_string(), "gốc");
        assert!(g.list_groups().unwrap().is_empty());
        let ok = g.transaction(|t| t.create_group("y")).unwrap();
        assert_eq!(g.list_groups().unwrap(), vec![ok]);
    }

    #[test]
    fn extensions_link_union_without_duplicates() {
        let s = mem(); let g = s.lock();
        for id in ["e1", "e2", "e3"] {
            g.create_extension(NewExtension { id: id.into(), name: id.into(), version: "1".into(), path: format!("/{id}") }).unwrap();
        }
        let grp = g.create_group("G").unwrap();
        let p = g.create_profile(NewProfile { name: "a".into(), group_id: Some(grp.id.clone()), ..Default::default() }).unwrap();
        g.set_profile_extensions(&p.id, &["e1".into(), "e2".into()]).unwrap();
        g.set_group_extensions(&grp.id, &["e2".into(), "e3".into()]).unwrap();
        let ids: Vec<_> = g.extensions_for_profile(&p.id).unwrap().into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["e1", "e2", "e3"]);
        assert_eq!(g.profile_extension_links().unwrap()[&p.id], vec!["e1".to_string(), "e2".to_string()]);
        g.update_extension("e1", "E1", "2").unwrap();
        assert_eq!(g.get_extension("e1").unwrap().unwrap().version, "2");
    }

    #[test]
    fn deleting_extension_profile_or_group_cleans_links() {
        let s = mem(); let g = s.lock();
        g.create_extension(NewExtension { id: "e".into(), name: "E".into(), version: "1".into(), path: "/e".into() }).unwrap();
        let grp = g.create_group("G").unwrap();
        let p = g.create_profile(np("a")).unwrap();
        g.set_profile_extensions(&p.id, &["e".into()]).unwrap();
        g.set_group_extensions(&grp.id, &["e".into()]).unwrap();
        g.delete_extension("e").unwrap();
        assert!(g.profile_extension_links().unwrap().is_empty() && g.group_extension_links().unwrap().is_empty());
        g.create_extension(NewExtension { id: "e".into(), name: "E".into(), version: "1".into(), path: "/e".into() }).unwrap();
        g.set_profile_extensions(&p.id, &["e".into()]).unwrap();
        g.delete_profile(&p.id).unwrap();
        assert!(g.profile_extension_links().unwrap().is_empty());
    }

    #[test]
    fn settings_set_overwrite_delete() {
        let s = mem(); let g = s.lock();
        assert_eq!(g.get_setting("k").unwrap(), None);
        g.set_setting("k", Some("1")).unwrap();
        g.set_setting("k", Some("2")).unwrap();
        assert_eq!(g.get_setting("k").unwrap().as_deref(), Some("2"));
        g.set_setting("k", None).unwrap();
        assert_eq!(g.get_setting("k").unwrap(), None);
    }

    #[test]
    fn fingerprint_snapshot_roundtrip_and_cleared_by_set_seed() {
        let s = mem(); let g = s.lock();
        let p = g.create_profile(np("a")).unwrap();
        let snap = FingerprintSnapshot { measured_at: 1, engine_version: "148".into(), user_agent: "UA".into(), platform: "MacIntel".into(), cores: Some(8), memory: Some(8.0), gpu_vendor: None, gpu_renderer: None, languages: vec!["vi-VN".into()], timezone: "Asia/Tokyo".into() };
        g.save_fingerprint_snapshot(&p.id, "khoa", &snap).unwrap();
        assert_eq!(g.get_fingerprint_snapshots().unwrap()[&p.id], StoredSnapshot { key: "khoa".into(), snapshot: snap });
        g.set_seed(&p.id, 42).unwrap();
        assert!(g.get_fingerprint_snapshots().unwrap().is_empty());
        assert_eq!(g.get_profile(&p.id).unwrap().unwrap().seed, 42);
    }

    #[test]
    fn corrupt_snapshot_is_skipped() {
        let s = mem(); let g = s.lock();
        let p = g.create_profile(np("a")).unwrap();
        g.conn.execute("UPDATE profile SET fp_key = 'k', fp_snapshot = '{hỏng' WHERE id = ?", [&p.id]).unwrap();
        assert!(g.get_fingerprint_snapshots().unwrap().is_empty());
    }

    #[test]
    fn upgrades_phase2_db_to_extensions_without_losing_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(MIGRATIONS[0]).unwrap();
            c.execute_batch(MIGRATIONS[1]).unwrap();
            c.execute_batch("INSERT INTO profile (id, name, seed, platform, brand, lang, accept_lang, timezone, created_at)
                VALUES ('p1', 'cũ', 42, 'macos', 'Chrome', 'en-US', 'en-US,en', 'UTC', 1);
              INSERT INTO proxy (id, protocol, host, port) VALUES ('x1', 'http', 'h', 8080);
              PRAGMA user_version = 2;").unwrap();
        }
        let s = Store::open(&path).unwrap();
        {
            let g = s.lock();
            let p = g.get_profile("p1").unwrap().unwrap();
            assert_eq!((p.name.as_str(), p.seed), ("cũ", 42));
            let x = g.get_proxy("x1").unwrap().unwrap();
            assert_eq!((x.host.as_str(), x.port, x.last_status), ("h", 8080, None));
            assert!(g.list_extensions().unwrap().is_empty());
            g.create_extension(NewExtension { id: "e1".into(), name: "A".into(), version: "1".into(), path: "/x".into() }).unwrap();
            g.set_profile_extensions("p1", &["e1".into()]).unwrap();
            let ids: Vec<_> = g.extensions_for_profile("p1").unwrap().into_iter().map(|e| e.id).collect();
            assert_eq!(ids, ["e1"]);
        }
        drop(s);
        let v: i64 = rusqlite::Connection::open(&path).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 5);
    }

    #[test]
    fn failed_commit_is_rolled_back_and_reports_commit_error() {
        let s = mem();
        let g = s.lock();
        g.conn.execute_batch("PRAGMA foreign_keys = ON;
            CREATE TABLE a (id INTEGER PRIMARY KEY);
            CREATE TABLE b (a_id INTEGER REFERENCES a(id) DEFERRABLE INITIALLY DEFERRED);").unwrap();
        let r: Result<()> = g.transaction(|t| { t.conn.execute("INSERT INTO b VALUES (99)", [])?; Ok(()) });
        assert!(r.is_err());
        assert!(g.conn.is_autocommit(), "giao dịch phải đã được rollback");
        let n: i64 = g.conn.query_row("SELECT COUNT(*) FROM b", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        assert!(g.transaction(|t| t.create_group("y")).is_ok());
    }
}
