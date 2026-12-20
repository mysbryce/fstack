//! The few JavaScript behaviours the TypeScript agent leans on, so the same input gives the same output.

use serde_json::Value;

/// JavaScript's `\s`, which `trim` strips too: Unicode White_Space without U+0085, and the byte order mark.
pub fn is_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// What a template literal makes of `v`; a missing value or `null` is "" where the TypeScript writes `?? ""`.
pub fn display(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items.iter().map(|x| display(Some(x))).collect::<Vec<_>>().join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
        Some(other) => other.to_string(),
    }
}

/// `Number(v)`: NaN where JavaScript gives it.
pub fn number(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => match trim(s) {
            "" => 0.0,
            s => s.parse().unwrap_or(f64::NAN),
        },
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Null) => 0.0,
        _ => f64::NAN,
    }
}

/// `Number(v) || fallback`: zero and NaN fall back.
pub fn number_or(v: Option<&Value>, fallback: f64) -> f64 {
    let n = number(v);
    if n == 0.0 || n.is_nan() { fallback } else { n }
}

/// `if (v)`.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `text.slice(0, n)`, counting characters.
pub fn head(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn trims_like_javascript() {
        assert_eq!(trim("\u{feff} a b\u{a0}\n"), "a b");
        assert_eq!(trim("\u{85}a"), "\u{85}a");
    }

    #[test]
    fn numbers_and_fallbacks_follow_javascript() {
        assert_eq!(number_or(Some(&json!("3")), 1.0), 3.0);
        assert_eq!(number_or(Some(&json!("abc")), 7.0), 7.0);
        assert_eq!(number_or(Some(&json!(0)), 7.0), 7.0);
        assert_eq!(number_or(None, 7.0), 7.0);
        assert_eq!(number_or(Some(&json!(true)), 7.0), 1.0);
        assert_eq!(display(Some(&json!([1, null, "a"]))), "1,,a");
        assert_eq!(display(Some(&json!({}))), "[object Object]");
        assert!(!truthy(Some(&json!(""))) && truthy(Some(&json!({}))));
    }
}
