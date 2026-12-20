//! Small helpers that copy JavaScript's rules where i18next depends on them.

use serde_json::{Map, Value};

/// `Boolean(value)` in JavaScript.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `Boolean(value)` where `None` stands for `undefined`.
pub fn truthy_opt(v: Option<&Value>) -> bool {
    v.is_some_and(truthy)
}

/// Present in the sense the Ruby and Python ports used: not undefined, null or false.
pub fn present(v: Option<&Value>) -> bool {
    !matches!(v, None | Some(Value::Null) | Some(Value::Bool(false)))
}

#[allow(dead_code)]
pub fn is_number(v: &Value) -> bool {
    matches!(v, Value::Number(_))
}

pub fn is_object(v: &Value) -> bool {
    matches!(v, Value::Object(_) | Value::Array(_))
}

pub fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// `a === b` for the plain data i18next works with (arrays and objects compare by value).
pub fn strict_equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

pub fn str_eq(v: Option<&Value>, s: &str) -> bool {
    matches!(v, Some(Value::String(x)) if x == s)
}

/// `String(value)` with null and undefined as "" (i18next's makeString).
pub fn make_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => to_js_string(v),
    }
}

/// Text for building keys: undefined and null give "", others as `String(value)`.
pub fn rstr(v: Option<&Value>) -> String {
    make_string(v)
}

/// `String(value)` in JavaScript.
pub fn to_js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => number_string(n),
        Value::Array(a) => {
            a.iter().map(|x| if x.is_null() { String::new() } else { to_js_string(x) }).collect::<Vec<_>>().join(",")
        }
        Value::Object(_) => "[object Object]".to_string(),
    }
}

pub fn number_string(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64()
        && i.unsigned_abs() < (1u64 << 53)
    {
        return i.to_string();
    }
    if let Some(u) = n.as_u64()
        && u < (1u64 << 53)
    {
        return u.to_string();
    }
    number_to_s(n.as_f64().unwrap_or(f64::NAN))
}

/// Shortest round-trip digits of a positive float and the position of the decimal point
/// (value = 0.digits × 10^point).
pub fn shortest_digits(num: f64) -> (String, i32) {
    let text = format!("{num:e}");
    let (mantissa, exp) = text.split_once('e').unwrap_or((&text, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let (whole, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{frac}");
    let mut point = whole.len() as i32 + exp;
    let stripped = digits.trim_start_matches('0');
    point -= (digits.len() - stripped.len()) as i32;
    (stripped.trim_end_matches('0').to_string(), point)
}

/// `Number.prototype.toString()` for a float.
pub fn number_to_s(num: f64) -> String {
    if num.is_nan() {
        return "NaN".into();
    }
    if num.is_infinite() {
        return if num > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if num == 0.0 {
        return "0".into();
    }
    let (digits, point) = shortest_digits(num.abs());
    let k = digits.len() as i32;
    let body = if k <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - k) as usize))
    } else if point > 0 && point <= 21 {
        format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
    } else if point > -6 && point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let exp = point - 1;
        let mantissa = if k == 1 { digits.clone() } else { format!("{}.{}", &digits[..1], &digits[1..]) };
        format!("{mantissa}e{}{}", if exp < 0 { '-' } else { '+' }, exp.abs())
    };
    if num < 0.0 { format!("-{body}") } else { body }
}

const JS_SPACE: &[char] = &[
    '\t', '\n', '\u{b}', '\u{c}', '\r', ' ', '\u{a0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}',
    '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200a}', '\u{2028}', '\u{2029}',
    '\u{202f}', '\u{205f}', '\u{3000}', '\u{feff}',
];

fn number_prefix(s: &str, allow_exp: bool) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - int_start;
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        frac_digits = j - i - 1;
        if int_digits > 0 || frac_digits > 0 {
            i = j;
        }
    }
    if int_digits == 0 && frac_digits == 0 {
        return None;
    }
    if allow_exp && i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > start {
            i = j;
        }
    }
    Some(i)
}

/// `Number(string)`; `None` when the result would be NaN.
pub fn to_number(text: &str) -> Option<f64> {
    let s = text.trim_matches(JS_SPACE);
    if s.is_empty() {
        return Some(0.0);
    }
    match s {
        "Infinity" | "+Infinity" => return Some(f64::INFINITY),
        "-Infinity" => return Some(f64::NEG_INFINITY),
        _ => {}
    }
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return u64::from_str_radix(rest, radix).ok().map(|v| v as f64);
        }
    }
    match number_prefix(s, true) {
        Some(end) if end == s.len() => s.parse::<f64>().ok(),
        _ => None,
    }
}

/// `parseFloat(string)`; `None` for NaN.
pub fn parse_float(text: &str) -> Option<f64> {
    let s = text.trim_start_matches(JS_SPACE);
    for (p, v) in [("Infinity", f64::INFINITY), ("+Infinity", f64::INFINITY), ("-Infinity", f64::NEG_INFINITY)] {
        if s.starts_with(p) {
            return Some(v);
        }
    }
    let end = number_prefix(s, true)?;
    s[..end].parse::<f64>().ok()
}

/// A JSON number for a float: whole numbers become integers (2 rather than 2.0).
pub fn number_value(f: f64) -> Value {
    if f.is_finite() && f == f.floor() && f.abs() < 9_007_199_254_740_992.0 {
        Value::from(f as i64)
    } else {
        serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
    }
}

/// `obj[key]` for an object or an array (by index); `None` for undefined.
pub fn get<'a>(obj: &'a Value, key: &str) -> Option<&'a Value> {
    match obj {
        Value::Object(m) => m.get(key),
        Value::Array(a) => index(key).and_then(|i| a.get(i)),
        _ => None,
    }
}

/// Like [`get`], also answering `length` for arrays.
pub fn get_owned(obj: &Value, key: &str) -> Option<Value> {
    if let (Value::Array(a), "length") = (obj, key) {
        return Some(Value::from(a.len()));
    }
    get(obj, key).cloned()
}

pub fn get_mut<'a>(obj: &'a mut Value, key: &str) -> Option<&'a mut Value> {
    match obj {
        Value::Object(m) => m.get_mut(key),
        Value::Array(a) => index(key).and_then(|i| a.get_mut(i)),
        _ => None,
    }
}

pub fn index(key: &str) -> Option<usize> {
    if key == "0" || (!key.is_empty() && !key.starts_with('0') && key.bytes().all(|b| b.is_ascii_digit())) {
        key.parse().ok()
    } else {
        None
    }
}

pub fn set(obj: &mut Value, key: &str, value: Value) {
    match obj {
        Value::Object(m) => {
            m.insert(key.to_string(), value);
        }
        Value::Array(a) => {
            if let Some(i) = index(key) {
                if i < a.len() {
                    a[i] = value;
                } else {
                    a.resize(i, Value::Null);
                    a.push(value);
                }
            }
        }
        _ => {}
    }
}

pub fn keys(obj: &Value) -> Vec<String> {
    match obj {
        Value::Object(m) => m.keys().cloned().collect(),
        Value::Array(a) => (0..a.len()).map(|i| i.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// A list from a value: null/undefined give `[]`, an array its items, anything else `[value]`.
pub fn to_list(v: Option<&Value>) -> Vec<Value> {
    match v {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(other) => vec![other.clone()],
    }
}

/// The strings in a value (a string or an array of strings).
pub fn string_list(v: Option<&Value>) -> Vec<String> {
    to_list(v).iter().map(to_js_string).collect()
}

#[allow(dead_code)]
pub fn obj(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(Value::as_object)
}

pub fn first_truthy<'a>(values: &[Option<&'a Value>]) -> Option<&'a Value> {
    values.iter().flatten().find(|v| truthy(v)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_like_javascript() {
        assert_eq!(number_to_s(1e21), "1e+21");
        assert_eq!(number_to_s(2.5e-7), "2.5e-7");
        assert_eq!(number_to_s(0.000001), "0.000001");
        assert_eq!(number_to_s(1.5), "1.5");
        assert_eq!(number_to_s(-3.0), "-3");
        assert_eq!(number_to_s(123456789012345680000.0), "123456789012345680000");
        assert_eq!(to_number(" 0x1f "), Some(31.0));
        assert_eq!(to_number("1e3"), Some(1000.0));
        assert_eq!(to_number("1.2.3"), None);
        assert_eq!(parse_float("2.5px"), Some(2.5));
    }
}
