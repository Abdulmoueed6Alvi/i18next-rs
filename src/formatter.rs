//! Runs "{{value, format(options)}}" formats. i18next's built-in formats use the browser's
//! Intl API, which Rust does not have, so register the ones you use.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use serde_json::{Map, Value};

use crate::js;
use crate::logger::Logger;
use crate::utils;

/// A format: `(value, language, options) -> formatted value`.
pub type FormatFn = Arc<dyn Fn(&Value, Option<&str>, &Map<String, Value>) -> Value + Send + Sync>;
/// A formatter for one value, made by a cached format's factory.
pub type ValueFn = Arc<dyn Fn(&Value) -> Value + Send + Sync>;
/// A cached format's factory: `(language, options) -> formatter`, called once per language and options.
pub type FactoryFn = Arc<dyn Fn(&str, &Map<String, Value>) -> ValueFn + Send + Sync>;

#[derive(Default)]
pub(crate) struct Formats {
    pub map: RwLock<HashMap<String, FormatFn>>,
}

impl Formats {
    pub fn add(&self, name: &str, f: FormatFn) {
        self.map.write().unwrap().insert(name.trim().to_lowercase(), f);
    }

    pub fn add_cached(&self, name: &str, factory: FactoryFn) {
        let cache: Arc<Mutex<HashMap<String, ValueFn>>> = Arc::default();
        let f: FormatFn = Arc::new(move |value, lng, options| {
            let mut key_options = options.clone();
            if let Some(ikey) = options.get("interpolationkey").and_then(Value::as_str)
                && options.contains_key(ikey)
            {
                key_options.insert(ikey.to_string(), Value::Null);
            }
            let key = format!("{}{}", lng.unwrap_or(""), Value::Object(key_options));
            let found = cache.lock().unwrap().get(&key).cloned();
            let fmt = match found {
                Some(f) => f,
                None => {
                    let made = factory(&utils::cleaned_code(lng.unwrap_or("")), options);
                    let mut c = cache.lock().unwrap();
                    if c.len() >= 1000 {
                        c.clear();
                    }
                    c.insert(key, made.clone());
                    made
                }
            };
            fmt(value)
        });
        self.add(name, f);
    }
}

pub(crate) fn format(
    formats: &Formats,
    logger: &Logger,
    separator: &str,
    value: Value,
    fmt: Option<&str>,
    lng: Option<&str>,
    options: &Map<String, Value>,
) -> Value {
    let Some(fmt) = fmt.filter(|f| !f.is_empty()) else { return value };
    if value.is_null() {
        return value;
    }
    let mut memo = value;
    for f in utils::split_formats(fmt, separator) {
        let (name, format_options) = parse_format(&f);
        let Some(func) = formats.map.read().unwrap().get(&name).cloned() else {
            logger.warn(&format!("there was no format function for {name}"));
            continue;
        };
        let ikey = js::rstr(options.get("interpolationkey"));
        let val_options = options
            .get("formatParams")
            .filter(|p| js::is_object(p))
            .and_then(|p| js::get(p, &ikey))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let candidates = [val_options.get("locale"), val_options.get("lng"), options.get("locale"), options.get("lng")];
        let lng_used: Option<String> = candidates
            .into_iter()
            .flatten()
            .find(|v| js::truthy(v))
            .map(js::to_js_string)
            .or_else(|| lng.filter(|l| !l.is_empty()).map(str::to_string));
        let mut merged = format_options;
        for (k, v) in options {
            merged.insert(k.clone(), v.clone());
        }
        for (k, v) in val_options {
            merged.insert(k, v);
        }
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| func(&memo, lng_used.as_deref(), &merged)));
        match result {
            Ok(v) => memo = v,
            Err(_) => logger.warn(&format!("format {name} failed")),
        }
    }
    memo
}

/// "currency(EUR)" -> ("currency", {"currency": "EUR"}); "number(minimumFractionDigits: 2)".
pub(crate) fn parse_format(text: &str) -> (String, Map<String, Value>) {
    let trimmed = text.trim();
    let mut name = trimmed.to_lowercase();
    let mut options = Map::new();
    if let Some(open) = trimmed.find('(') {
        name = trimmed[..open].to_lowercase().trim().to_string();
        let close = trimmed.rfind(')').filter(|c| *c > open);
        let opt_str = match close {
            Some(c) => &trimmed[open + 1..c],
            None => &trimmed[open + 1..],
        };
        if name == "currency" && !opt_str.contains(':') {
            options.insert("currency".into(), Value::String(opt_str.trim().into()));
        } else if name == "relativetime" && !opt_str.contains(':') {
            options.insert("range".into(), Value::String(opt_str.trim().into()));
        } else {
            for opt in opt_str.split(';') {
                if opt.is_empty() {
                    continue;
                }
                let mut pieces = opt.split(':');
                let key = pieces.next().unwrap_or("");
                let rest: Vec<&str> = pieces.collect();
                let val = rest.join(":").trim().trim_start_matches('\'').trim_end_matches('\'').to_string();
                let k = key.trim().to_string();
                if !js::truthy_opt(options.get(&k)) {
                    options.insert(k.clone(), Value::String(val.clone()));
                }
                if val == "false" {
                    options.insert(k.clone(), Value::Bool(false));
                }
                if val == "true" {
                    options.insert(k.clone(), Value::Bool(true));
                }
                if js::to_number(&val).is_some() && !val.trim().is_empty() {
                    let num = js::parse_float(&val).unwrap_or(f64::NAN);
                    options.insert(k, js::number_value(num));
                }
            }
        }
    }
    (name, options)
}
