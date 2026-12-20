//! Ports of the helpers at the top of i18next's source (getPath, deepFind, ...).

use serde_json::{Map, Value};

use crate::js;

pub const MAX_JOINED_SEGMENTS: usize = 100;

pub fn clean_key(key: &str) -> std::borrow::Cow<'_, str> {
    if key.contains("###") { std::borrow::Cow::Owned(key.replace("###", ".")) } else { std::borrow::Cow::Borrowed(key) }
}

pub fn split_path(path: &str) -> Vec<String> {
    path.split('.').map(str::to_string).collect()
}

/// Reads a path (each element one key). `None` for undefined.
pub fn get_path(obj: &Value, path: &[String]) -> Option<Value> {
    if path.is_empty() {
        return if js::is_object(obj) { js::get_owned(obj, "") } else { None };
    }
    let mut cur = obj;
    for key in &path[..path.len() - 1] {
        if !js::is_object(cur) {
            return None;
        }
        cur = js::get(cur, &clean_key(key))?;
    }
    if !js::is_object(cur) {
        return None;
    }
    js::get_owned(cur, &clean_key(&path[path.len() - 1]))
}

pub fn get_path_with_defaults(data: &Value, default_data: &Value, key: &str) -> Option<Value> {
    let path = split_path(key);
    get_path(data, &path).or_else(|| get_path(default_data, &path))
}

enum Target<'a> {
    Found(&'a mut Value, String),
    /// A temporary object that is not part of the data (writing to it has no effect).
    Detached,
    Undefined,
}

fn last_of_path_mut<'a>(obj: &'a mut Value, path: &[String]) -> Target<'a> {
    let mut cur = obj;
    let n = path.len();
    if n == 0 {
        return if js::is_object(cur) { Target::Found(cur, String::new()) } else { Target::Undefined };
    }
    for key in &path[..n - 1] {
        if !js::is_object(cur) {
            return Target::Undefined;
        }
        let key = clean_key(key).into_owned();
        if let Value::Object(m) = cur
            && !js::truthy_opt(m.get(&key))
        {
            m.insert(key.clone(), Value::Object(Map::new()));
        }
        match js::get_mut(cur, &key) {
            Some(next) => cur = next,
            None => return Target::Detached,
        }
    }
    if !js::is_object(cur) {
        return Target::Undefined;
    }
    Target::Found(cur, clean_key(&path[n - 1]).into_owned())
}

pub fn set_path(obj: &mut Value, path: &[String], new_value: Value) {
    match last_of_path_mut(obj, path) {
        Target::Found(target, key) => {
            if !(target.is_array() && key == "length") || path.len() == 1 {
                js::set(target, &key, new_value);
                return;
            }
        }
        Target::Detached => return,
        Target::Undefined => {
            if path.len() == 1 {
                return;
            }
        }
    }
    #[derive(PartialEq)]
    enum State {
        Found,
        Detached,
        Undefined,
    }
    fn classify(t: &Target<'_>) -> State {
        match t {
            Target::Found(..) => State::Found,
            Target::Detached => State::Detached,
            Target::Undefined => State::Undefined,
        }
    }
    let mut last_key = path[path.len() - 1].clone();
    let mut prefix: Vec<String> = path[..path.len() - 1].to_vec();
    let mut state = classify(&last_of_path_mut(obj, &prefix));
    while state == State::Undefined && !prefix.is_empty() {
        last_key = format!("{}.{}", prefix[prefix.len() - 1], last_key);
        prefix.pop();
        let target = last_of_path_mut(obj, &prefix);
        state = classify(&target);
        if let Target::Found(o, k) = target
            && js::get(o, &format!("{k}.{last_key}")).is_some()
        {
            state = State::Undefined;
        }
    }
    if state == State::Found
        && let Target::Found(o, k) = last_of_path_mut(obj, &prefix)
    {
        js::set(o, &format!("{k}.{last_key}"), new_value);
    }
}

fn is_leaf(v: &Value) -> bool {
    !js::is_object(v)
}

pub fn deep_extend(target: &mut Value, source: &Value, overwrite: bool) {
    for prop in js::keys(source) {
        if prop == "__proto__" || prop == "constructor" {
            continue;
        }
        let Some(source_value) = js::get(source, &prop) else { continue };
        match js::get_mut(target, &prop) {
            Some(target_value) => {
                if is_leaf(target_value) || is_leaf(source_value) {
                    if overwrite {
                        *target_value = source_value.clone();
                    }
                } else {
                    deep_extend(target_value, source_value, overwrite);
                }
            }
            None => js::set(target, &prop, source_value.clone()),
        }
    }
}

/// Escapes regular-expression characters the way i18next does.
pub fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "-[]/{}()*+?.\\^$|".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Escapes &, <, >, " and ' for HTML (i18next's default escape).
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

pub fn looks_like_object_path(key: &str, ns_separator: &str, key_separator: &str) -> bool {
    let possible: Vec<char> = [' ', ',', '?', '!', ';']
        .into_iter()
        .filter(|c| !ns_separator.contains(*c) && !key_separator.contains(*c))
        .collect();
    if possible.is_empty() {
        return true;
    }
    let has = |s: &str| s.chars().any(|c| possible.contains(&c));
    let mut matched = !has(key);
    if !matched {
        let ki = if key_separator.is_empty() { Some(0) } else { key.find(key_separator) };
        if let Some(ki) = ki
            && ki > 0
            && !has(&key[..ki])
        {
            matched = true;
        }
    }
    matched
}

pub fn deep_find(obj: Option<&Value>, path: &str, key_separator: Option<&str>) -> Option<Value> {
    use std::borrow::Cow;
    fn fetch<'a>(obj: &'a Value, key: &str) -> Option<Cow<'a, Value>> {
        if let (Value::Array(a), "length") = (obj, key) {
            return Some(Cow::Owned(Value::from(a.len())));
        }
        js::get(obj, key).map(Cow::Borrowed)
    }
    let obj = obj?;
    if !js::truthy(obj) {
        return None;
    }
    let direct = fetch(obj, path);
    if direct.as_deref().is_some_and(js::truthy) {
        return direct.map(Cow::into_owned);
    }
    let sep = match key_separator {
        Some(s) if !s.is_empty() => s,
        _ => return direct.map(Cow::into_owned),
    };
    let tokens: Vec<&str> = path.split(sep).collect();
    if tokens.len() > MAX_JOINED_SEGMENTS {
        return direct.map(Cow::into_owned);
    }
    let mut current: Option<Cow<'_, Value>> = Some(Cow::Borrowed(obj));
    let mut i = 0;
    while i < tokens.len() {
        let cur: &Value = match &current {
            Some(Cow::Borrowed(c)) if js::is_object(c) => c,
            _ => return None,
        };
        let mut next: Option<Cow<'_, Value>> = None;
        let mut next_path = String::new();
        let mut j = i;
        while j < tokens.len() {
            if j != i {
                next_path.push_str(sep);
            }
            next_path.push_str(tokens[j]);
            next = fetch(cur, &next_path);
            if let Some(n) = next.as_deref() {
                if matches!(n, Value::String(_) | Value::Number(_) | Value::Bool(_)) && j < tokens.len() - 1 {
                    j += 1;
                    continue;
                }
                i += j - i + 1;
                break;
            }
            j += 1;
        }
        let done = j >= tokens.len() && next.is_none();
        current = next;
        if done {
            break;
        }
    }
    current.map(Cow::into_owned)
}

pub fn cleaned_code(code: &str) -> String {
    code.replace('_', "-")
}

fn is_space(c: Option<char>) -> bool {
    matches!(c, Some(' ' | '\t' | '\n' | '\r'))
}

pub fn has_unclosed_paren(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut depth = 0i32;
    let mut quoted = false;
    let mut prev = '\0';
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if quoted {
            if c == '\'' {
                let mut j = i + 1;
                while j < chars.len() && is_space(Some(chars[j])) {
                    j += 1;
                }
                if j < chars.len() && (chars[j] == ')' || chars[j] == ';') {
                    quoted = false;
                    prev = c;
                }
            }
        } else if c == '\'' && matches!(prev, '(' | ':' | ';') {
            quoted = true;
        } else {
            if c == '(' {
                depth += 1;
            } else if c == ')' && depth > 0 {
                depth -= 1;
            }
            if !is_space(Some(c)) {
                prev = c;
            }
        }
        i += 1;
    }
    depth > 0
}

pub fn split_formats(text: &str, separator: &str) -> Vec<String> {
    let raw: Vec<&str> = text.split(separator).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let mut f = raw[i].to_string();
        while has_unclosed_paren(&f) && i + 1 < raw.len() {
            i += 1;
            f = format!("{f}{separator}{}", raw[i]);
        }
        out.push(f);
        i += 1;
    }
    out
}

pub fn is_safe_language_code(code: &str) -> bool {
    !code.is_empty()
        && code.chars().count() <= 128
        && code.chars().all(|c| c.is_ascii_alphanumeric() || "_@.-".contains(c))
        && !code.contains("..")
        && !matches!(code, "__proto__" | "constructor" | "prototype")
}
