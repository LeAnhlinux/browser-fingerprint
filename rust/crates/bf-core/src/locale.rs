use std::str::FromStr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleSuggestion {
    pub lang: String,
    pub accept_lang: String,
}

/// Ngôn ngữ chính theo mã quốc gia ISO 3166-1 alpha-2, y hệt LANG_BY_COUNTRY của bản Node.
pub(crate) const LANG_BY_COUNTRY: [(&str, &str); 48] = [
    ("US", "en-US"), ("GB", "en-GB"), ("CA", "en-CA"), ("AU", "en-AU"), ("NZ", "en-NZ"), ("IE", "en-IE"), ("SG", "en-SG"), ("IN", "en-IN"), ("ZA", "en-ZA"), ("PH", "en-PH"),
    ("VN", "vi-VN"), ("DE", "de-DE"), ("AT", "de-AT"), ("CH", "de-CH"), ("FR", "fr-FR"), ("BE", "nl-BE"), ("NL", "nl-NL"), ("ES", "es-ES"), ("MX", "es-MX"), ("AR", "es-AR"),
    ("CO", "es-CO"), ("CL", "es-CL"), ("IT", "it-IT"), ("PT", "pt-PT"), ("BR", "pt-BR"), ("PL", "pl-PL"), ("RU", "ru-RU"), ("UA", "uk-UA"), ("TR", "tr-TR"), ("SE", "sv-SE"),
    ("NO", "nb-NO"), ("DK", "da-DK"), ("FI", "fi-FI"), ("CZ", "cs-CZ"), ("RO", "ro-RO"), ("HU", "hu-HU"), ("GR", "el-GR"), ("JP", "ja-JP"), ("KR", "ko-KR"), ("CN", "zh-CN"),
    ("TW", "zh-TW"), ("HK", "zh-HK"), ("TH", "th-TH"), ("ID", "id-ID"), ("MY", "ms-MY"), ("AE", "ar-AE"), ("SA", "ar-SA"), ("IL", "he-IL"),
];

pub fn locale_for_country(country: Option<&str>) -> Option<LocaleSuggestion> {
    let c = country?.to_uppercase();
    let lang = LANG_BY_COUNTRY.iter().find(|(k, _)| *k == c)?.1;
    let short = lang.split('-').next().unwrap_or(lang);
    let accept_lang = if short == "en" { format!("{lang},en") } else { format!("{lang},{short},en-US,en") };
    Some(LocaleSuggestion { lang: lang.to_string(), accept_lang })
}

/// Như validTimezone của bản Node: chỉ ký tự an toàn, tối đa 64, là tên IANA có thật; trả tên đúng hoa thường.
pub fn canonical_timezone(tz: &str) -> Option<String> {
    let ok = !tz.is_empty() && tz.len() <= 64 && tz.chars().all(|c| c.is_ascii_alphanumeric() || "_+-/".contains(c));
    if !ok {
        return None;
    }
    chrono_tz::Tz::from_str(tz)
        .or_else(|_| chrono_tz::Tz::from_str_insensitive(tz))
        .ok()
        .map(|t| t.name().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(lang: &str, accept: &str) -> Option<LocaleSuggestion> {
        Some(LocaleSuggestion { lang: lang.into(), accept_lang: accept.into() })
    }

    #[test]
    fn country_in_table_case_insensitive() {
        assert_eq!(locale_for_country(Some("US")), s("en-US", "en-US,en"));
        assert_eq!(locale_for_country(Some("vn")), s("vi-VN", "vi-VN,vi,en-US,en"));
        assert_eq!(locale_for_country(Some("DE")), s("de-DE", "de-DE,de,en-US,en"));
    }

    #[test]
    fn unknown_or_empty_country_is_none() {
        assert_eq!(locale_for_country(Some("ZZ")), None);
        assert_eq!(locale_for_country(None), None);
        assert_eq!(locale_for_country(Some("")), None);
    }

    #[test]
    fn timezone_canonical_and_rejects_garbage() {
        assert_eq!(canonical_timezone("america/chicago").as_deref(), Some("America/Chicago"));
        assert_eq!(canonical_timezone("Asia/Tokyo").as_deref(), Some("Asia/Tokyo"));
        for bad in ["+01:00", "America/Chi cago", "--flag=1", &"A".repeat(65), "Sao/Hoa", ""] {
            assert_eq!(canonical_timezone(bad), None, "{bad}");
        }
    }

    #[test]
    fn all_table_entries_map_like_node() {
        assert_eq!(LANG_BY_COUNTRY.len(), 48);
        assert_eq!(locale_for_country(Some("GB")), s("en-GB", "en-GB,en"));
        assert_eq!(locale_for_country(Some("BE")), s("nl-BE", "nl-BE,nl,en-US,en"));
    }
}
