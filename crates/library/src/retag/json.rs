//! Tolerant reading of the providers' JSON answers: a missing or odd value reads
//! as empty, never as an error.

use serde_json::Value;

/// A field as text: a string as it is, a number or flag written out, missing or
/// null as "".
pub(crate) fn text(value: &Value, key: &str) -> String {
    value.get(key).map_or_else(String::new, as_text)
}

pub(crate) fn as_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        other => other.to_string(),
    }
}

/// A field as a whole number: numbers (decimals cut), numeric text; else `None`.
pub(crate) fn int(value: &Value, key: &str) -> Option<i64> {
    match value.get(key)? {
        Value::Number(n) => n.as_i64().or_else(|| {
            n.as_f64()
                .filter(|f| f.is_finite())
                .map(|f| f.trunc() as i64)
        }),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// A field as a decimal number, or `None`.
pub(crate) fn float(value: &Value, key: &str) -> Option<f64> {
    value.get(key)?.as_f64()
}

/// A list field; anything else reads as an empty list.
pub(crate) fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A list field's items as text.
pub(crate) fn strings(value: &Value, key: &str) -> Vec<String> {
    list(value, key).iter().map(as_text).collect()
}

/// Whether a value counts as given: not null, false, 0, "" or an empty list/object.
pub(crate) fn given(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::Bool(true)) => true,
    }
}

/// A nested object, or an empty one.
pub(crate) fn object<'a>(value: &'a Value, key: &str) -> &'a Value {
    static EMPTY: Value = Value::Null;
    match value.get(key) {
        Some(v) if given(Some(v)) => v,
        _ => &EMPTY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn odd_values_read_as_empty() {
        let v = json!({"a": null, "b": 5, "c": "2016", "d": "x", "e": 3.7, "f": [1, "z"]});
        assert_eq!(text(&v, "a"), "");
        assert_eq!(text(&v, "b"), "5");
        assert_eq!(text(&v, "missing"), "");
        assert_eq!(int(&v, "c"), Some(2016));
        assert_eq!(int(&v, "d"), None);
        assert_eq!(int(&v, "e"), Some(3));
        assert_eq!(strings(&v, "f"), ["1", "z"]);
        assert_eq!(list(&v, "d"), &[] as &[Value]);
        assert!(!given(v.get("a")) && given(v.get("b")));
        assert_eq!(object(&v, "a"), &Value::Null);
    }
}
