//! What the TypeScript gets from JavaScript and Node without saying so: truthiness, `${value}` and `path.resolve`. The
//! string rules (`trim`, UTF-16 lengths and slices) are in `protocol::js`. The ported code uses these where the
//! difference would show in a golden output.

use serde_json::Value;
use std::path::{Component, Path, PathBuf};

/// `Boolean(value)`.
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// The text of a string field that is there and not empty (a field that is truthy in JavaScript and used as text).
pub(crate) fn text(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

/// `${value}`: a missing field is "undefined" and a null one "null", as the strings the CLIs' events build show.
pub(crate) fn show(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().map(joined).collect::<Vec<_>>().join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
        Some(other) => other.to_string(),
    }
}

/// `${value ?? ""}`, and what `Array.join` makes of an item.
pub(crate) fn joined(v: &Value) -> String {
    if v.is_null() { String::new() } else { show(Some(v)) }
}

/// `path.resolve(p)`: absolute, with `.` and `..` folded away and no link followed.
pub(crate) fn resolve(p: &Path) -> PathBuf {
    let absolute = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The fixtures of the agents, for the tests of every module here.
#[cfg(test)]
pub(crate) fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/agents")
        .join(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_show_as_javascript_shows_them() {
        assert!(!truthy(None) && !truthy(Some(&json!(0))) && !truthy(Some(&json!(""))) && !truthy(Some(&json!(null))));
        assert!(truthy(Some(&json!("x"))) && truthy(Some(&json!([]))) && truthy(Some(&json!({}))));
        assert_eq!(show(None), "undefined");
        assert_eq!(show(Some(&json!(null))), "null");
        assert_eq!(show(Some(&json!([1, null, "a"]))), "1,,a");
        assert_eq!(show(Some(&json!({}))), "[object Object]");
        assert_eq!(joined(&json!(null)), "");
    }

    #[test]
    fn resolve_folds_dots() {
        let base = std::env::temp_dir();
        assert_eq!(
            resolve(&base.join("a").join("..").join("b").join(".")),
            resolve(&base).join("b")
        );
    }
}
