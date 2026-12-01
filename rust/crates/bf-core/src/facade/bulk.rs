//! Thao tác hàng loạt (core.ts: createProfilesBulk … applyProxyLocale).
use super::input::{as_int, clean_name, object, ref_value, truthy, user};
use super::{Core, BAD_ARGS};
use crate::error::Result;
use crate::locale::locale_for_country;
use crate::store::{NewProfile, ProfileFilter, ProfilePatch, StoreGuard};
use crate::types::{CheckStatus, Profile, Proxy};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;

const MAX_BULK: i64 = 500;
const MAX_START_INDEX: i64 = 1_000_000_000;
const MAX_IDS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocaleSkip {
    pub id: String,
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocaleApplyResult {
    pub updated: usize,
    pub skipped: Vec<LocaleSkip>,
}

struct Locale {
    timezone: String,
    lang: Option<String>,
    accept_lang: Option<String>,
}

fn locale_from_proxy(p: &Proxy) -> Option<Locale> {
    if p.last_status != Some(CheckStatus::Ok) {
        return None;
    }
    let tz = p.last_timezone.clone().filter(|t| !t.is_empty())?;
    let s = locale_for_country(p.last_country.as_deref());
    Some(Locale { timezone: tz, lang: s.as_ref().map(|x| x.lang.clone()), accept_lang: s.map(|x| x.accept_lang) })
}

fn unused_proxies(g: &StoreGuard) -> Result<Vec<Proxy>> {
    let used: HashSet<Option<String>> = g.list_profiles(&ProfileFilter::default())?.into_iter().map(|p| p.proxy_id).collect();
    Ok(g.list_proxies()?.into_iter().filter(|x| !used.contains(&Some(x.id.clone()))).collect())
}

fn profiles_by_ids(g: &StoreGuard, ids: &Value) -> Result<Vec<Profile>> {
    let list = ids.as_array().filter(|a| !a.is_empty()).ok_or_else(|| user("Chưa chọn hồ sơ nào"))?;
    if list.len() > MAX_IDS {
        return Err(user("Chọn tối đa 1000 hồ sơ một lần"));
    }
    let mut seen: Vec<&Value> = Vec::new();
    for v in list {
        if !seen.contains(&v) {
            seen.push(v);
        }
    }
    seen.into_iter()
        .map(|v| match v.as_str() {
            Some(id) => g.get_profile(id)?.ok_or_else(|| user("Không tìm thấy hồ sơ")),
            None => Err(user("Không tìm thấy hồ sơ")),
        })
        .collect()
}

impl Core {
    pub fn create_profiles_bulk(&self, input: &Value) -> Result<Vec<Profile>> {
        let o = object(input)?;
        let count = o.get("count").and_then(as_int).filter(|n| (1..=MAX_BULK).contains(n)).ok_or_else(|| user(format!("Số lượng phải từ 1 đến {MAX_BULK}")))?;
        let start = match o.get("startIndex") {
            None | Some(Value::Null) => 1,
            Some(v) => as_int(v).filter(|n| (0..=MAX_START_INDEX).contains(n)).ok_or_else(|| user("Số bắt đầu không hợp lệ"))?,
        };
        let pattern = clean_name(o.get("namePattern"))?;
        let group_id = ref_value(o.get("groupId"))?.flatten();
        let made = {
            let g = self.store.lock();
            self.check_profile_refs(&g, None, Some(&group_id))?;
            let mode = match o.get("proxyMode") {
                None | Some(Value::Null) => "none",
                Some(Value::String(s)) if s == "none" || s == "unused" => s.as_str(),
                Some(_) => return Err(user("Cách gán proxy không hợp lệ")),
            };
            let apply_locale = truthy(o.get("applyLocale"));
            let pool = if mode == "unused" { unused_proxies(&g)? } else { vec![] };
            let n = count as usize;
            if mode == "unused" && pool.len() < n {
                return Err(user(format!("Không đủ proxy chưa dùng: cần {count}, có {}", pool.len())));
            }
            if mode == "unused" && apply_locale {
                let unchecked = pool.iter().take(n).filter(|x| locale_from_proxy(x).is_none()).count();
                if unchecked > 0 {
                    return Err(user(format!("Có {unchecked} proxy chưa kiểm tra thành công. Hãy bấm \"Kiểm tra tất cả\" trước khi tạo.")));
                }
            }
            let width = (start + count - 1).to_string().len().max(2);
            let names = (0..count)
                .map(|i| {
                    let num = format!("{:0width$}", start + i);
                    let raw = if pattern.contains("{n}") { pattern.replace("{n}", &num) } else { format!("{pattern}-{num}") };
                    clean_name(Some(&Value::String(raw)))
                })
                .collect::<Result<Vec<_>>>()?;
            g.transaction(|t| {
                names
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let proxy = (mode == "unused").then(|| &pool[i]);
                        let locale = if apply_locale { proxy.and_then(locale_from_proxy) } else { None };
                        let mut np = NewProfile { name, group_id: group_id.clone(), proxy_id: proxy.map(|x| x.id.clone()), ..Default::default() };
                        if let Some(l) = locale {
                            np.timezone = Some(l.timezone);
                            np.lang = l.lang;
                            np.accept_lang = l.accept_lang;
                        }
                        t.create_profile(np)
                    })
                    .collect::<Result<Vec<_>>>()
            })?
        };
        self.emit("");
        Ok(made)
    }

    pub fn update_profiles_bulk(&self, ids: &Value, patch: &Value) -> Result<usize> {
        let n = {
            let g = self.store.lock();
            let profiles = profiles_by_ids(&g, ids)?;
            let o = patch.as_object().ok_or_else(|| user(BAD_ARGS))?;
            // Danh sách trường cho phép: chỉ nhóm và proxy.
            let group_id = ref_value(o.get("groupId"))?;
            let proxy_id = ref_value(o.get("proxyId"))?;
            if group_id.is_none() && proxy_id.is_none() {
                return Err(user("Chưa chọn thay đổi nào"));
            }
            self.check_profile_refs(&g, proxy_id.as_ref(), group_id.as_ref())?;
            g.transaction(|t| {
                for p in &profiles {
                    t.update_profile(&p.id, ProfilePatch { group_id: group_id.clone(), proxy_id: proxy_id.clone(), ..Default::default() })?;
                }
                Ok(())
            })?;
            profiles.len()
        };
        self.emit("");
        Ok(n)
    }

    pub fn assign_unused_proxies(&self, ids: &Value) -> Result<usize> {
        let n = {
            let g = self.store.lock();
            let profiles = profiles_by_ids(&g, ids)?;
            let pool = unused_proxies(&g)?;
            if pool.len() < profiles.len() {
                return Err(user(format!("Không đủ proxy chưa dùng: cần {}, có {}", profiles.len(), pool.len())));
            }
            g.transaction(|t| {
                for (p, x) in profiles.iter().zip(&pool) {
                    t.update_profile(&p.id, ProfilePatch { proxy_id: Some(Some(x.id.clone())), ..Default::default() })?;
                }
                Ok(())
            })?;
            profiles.len()
        };
        self.emit("");
        Ok(n)
    }

    pub fn apply_proxy_locale(&self, ids: &Value) -> Result<LocaleApplyResult> {
        let (updated, skipped) = {
            let g = self.store.lock();
            let profiles = profiles_by_ids(&g, ids)?;
            let mut skipped = Vec::new();
            let mut updates = Vec::new();
            for p in profiles {
                let proxy = match &p.proxy_id {
                    Some(id) => g.get_proxy(id)?,
                    None => None,
                };
                let Some(proxy) = proxy else {
                    skipped.push(LocaleSkip { id: p.id, name: p.name, reason: "Không có proxy".into() });
                    continue;
                };
                let Some(l) = locale_from_proxy(&proxy) else {
                    skipped.push(LocaleSkip { id: p.id, name: p.name, reason: "Proxy chưa kiểm tra thành công".into() });
                    continue;
                };
                updates.push((p.id, ProfilePatch { timezone: Some(l.timezone), lang: l.lang, accept_lang: l.accept_lang, ..Default::default() }));
            }
            let n = updates.len();
            g.transaction(|t| {
                for (id, patch) in updates {
                    t.update_profile(&id, patch)?;
                }
                Ok(())
            })?;
            (n, skipped)
        };
        if updated > 0 {
            self.emit("");
        }
        Ok(LocaleApplyResult { updated, skipped })
    }
}
