//! In số JSON giống JS: số thực nguyên in như số nguyên (4.0 -> 4).
use serde_json::{Number, Value};

fn whole(f: f64) -> Option<Number> {
    if !(f.is_finite() && f.fract() == 0.0 && f.abs() < 1e21) {
        return None;
    }
    // 2^63 và 2^64 biểu diễn chính xác trong f64.
    if (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&f) {
        return Some(Number::from(f as i64));
    }
    if (9_223_372_036_854_775_808.0..18_446_744_073_709_551_616.0).contains(&f) {
        return Some(Number::from(f as u64));
    }
    // Lớn hơn u64: serde_json không có dạng nguyên, giữ nguyên số thực.
    None
}

/// Thay mọi số thực nguyên trong cây bằng dạng nguyên.
pub fn normalize(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => n.as_f64().and_then(whole).map(Value::Number).unwrap_or(Value::Number(n)),
        Value::Array(a) => Value::Array(a.into_iter().map(normalize).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, normalize(v))).collect()),
        other => other,
    }
}

/// Như `String(n)` của JS cho số nguyên và số thực thường gặp.
pub fn number_text(n: &Number) -> String {
    match normalize(Value::Number(n.clone())) {
        Value::Number(m) => m.to_string(),
        _ => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn whole_floats_become_integers() {
        let v: Value = serde_json::from_str(r#"{"a":4.0,"b":[1.0,-2.0,2.5,{"c":-0.0}],"d":1e+21,"e":7,"f":"4.0"}"#).unwrap();
        assert_eq!(normalize(v).to_string(), r#"{"a":4,"b":[1,-2,2.5,{"c":0}],"d":1e+21,"e":7,"f":"4.0"}"#);
    }

    #[test]
    fn large_and_text() {
        assert_eq!(normalize(json!(1e19)).to_string(), "10000000000000000000");
        assert_eq!(normalize(json!(1e20)).as_f64(), Some(1e20));
        assert_eq!(number_text(&serde_json::from_str("4.0").unwrap()), "4");
        assert_eq!(number_text(&serde_json::from_str("4.25").unwrap()), "4.25");
        assert_eq!(number_text(&Number::from(9)), "9");
    }
}
