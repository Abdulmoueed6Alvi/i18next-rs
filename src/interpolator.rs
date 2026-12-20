//! Replaces {{variables}} and resolves $t(nested) keys, as i18next's Interpolator does.

use std::sync::Arc;

use regex::Regex;
use serde_json::{Map, Value};

use crate::js;
use crate::logger::Logger;
use crate::utils;

/// Escapes an interpolated value (i18next's `interpolation.escape`).
pub type EscapeFn = Arc<dyn Fn(&Value) -> Value + Send + Sync>;
/// Called for a `{{variable}}` with no value: `(text, [whole match, variable], options) -> replacement`.
pub type MissingInterpolationFn = Arc<dyn Fn(&str, [&str; 2], &Map<String, Value>) -> Value + Send + Sync>;

/// Formats a value: `(value, format, language, options)`; `None` value is undefined.
pub(crate) type FormatCall<'a> =
    &'a dyn Fn(Option<Value>, Option<&str>, Option<&str>, &Map<String, Value>) -> Option<Value>;

/// The lookup a `$t()` calls: `(key, options) -> translation`.
pub(crate) type NestFn<'a> = &'a mut dyn FnMut(&str, Map<String, Value>) -> Option<Value>;
type Todo<'a> = (&'a Regex, &'a dyn Fn(&Value) -> Value, bool);

const ANY: &str = r"[^\n\r\u2028\u2029]";

pub(crate) struct Interpolator {
    logger: Logger,
    escape_fn: Option<EscapeFn>,
    pub escape_value: bool,
    use_raw_value_to_escape: bool,
    prefix: String,
    pub format_separator: String,
    pub prefix_text: String,
    pub nesting_prefix_text: String,
    nesting_options_separator: String,
    max_replaces: usize,
    always_format: bool,
    regexp: Regex,
    regexp_unescape: Regex,
    pub nesting_regexp: Regex,
    options_regexp: Regex,
    missing_handler: Option<MissingInterpolationFn>,
    key_separator: Option<String>,
    ignore_json: bool,
    default_variables: Value,
    skip_on_variables: bool,
}

fn next_boundary(s: &str, pos: usize) -> usize {
    let mut p = pos + 1;
    while p < s.len() && !s.is_char_boundary(p) {
        p += 1;
    }
    p
}

impl Interpolator {
    pub fn new(
        options: &Map<String, Value>,
        logger: &Logger,
        escape_fn: Option<EscapeFn>,
        missing_handler: Option<MissingInterpolationFn>,
    ) -> Interpolator {
        let empty = Value::Object(Map::new());
        let io = match options.get("interpolation") {
            Some(v @ Value::Object(_)) => v,
            _ => &empty,
        };
        let get = |k: &str| js::get(io, k).filter(|v| !v.is_null());
        let text = |k: &str| get(k).filter(|v| js::truthy(v)).map(js::to_js_string);
        let flag = |k: &str, default: bool| get(k).map_or(default, js::truthy);
        let prefix_text = text("prefix").unwrap_or_else(|| "{{".into());
        let suffix_text = text("suffix").unwrap_or_else(|| "}}".into());
        let prefix = utils::regex_escape(&prefix_text);
        let suffix = utils::regex_escape(&suffix_text);
        let unescape_suffix_opt = text("unescapeSuffix");
        let unescape_prefix = if unescape_suffix_opt.is_some() {
            String::new()
        } else if let Some(p) = text("unescapePrefix") {
            utils::regex_escape(&p)
        } else {
            "-".into()
        };
        let unescape_suffix = if !unescape_prefix.is_empty() {
            String::new()
        } else {
            unescape_suffix_opt.map(|s| utils::regex_escape(&s)).unwrap_or_default()
        };
        let format_separator = text("formatSeparator").unwrap_or_else(|| ",".into());
        let nesting_prefix_text = text("nestingPrefix").unwrap_or_else(|| "$t(".into());
        let nesting_prefix = utils::regex_escape(&nesting_prefix_text);
        let nesting_suffix = utils::regex_escape(&text("nestingSuffix").unwrap_or_else(|| ")".into()));
        let nesting_options_separator = text("nestingOptionsSeparator").unwrap_or_else(|| ",".into());
        let max_replaces =
            get("maxReplaces").filter(|v| js::truthy(v)).and_then(js::as_f64).map_or(1000, |f| f as usize);
        let regexp = Regex::new(&format!("{prefix}({ANY}+?){suffix}")).expect("interpolation regexp");
        let regexp_unescape = Regex::new(&format!("{prefix}{unescape_prefix}({ANY}+?){unescape_suffix}{suffix}"))
            .expect("unescape regexp");
        let nesting_regexp = Regex::new(&format!(
            "{nesting_prefix}((?:[^()\"']|\"[^\"]*\"|'[^']*'|\\((?:[^()\"']|\"[^\"]*\"|'[^']*')*\\))*?){nesting_suffix}"
        ))
        .expect("nesting regexp");
        let options_regexp = Regex::new(&format!("{}[ ]*\\{{", utils::regex_escape(&nesting_options_separator)))
            .expect("options regexp");
        let key_separator = match options.get("keySeparator") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(false)) => Some(String::new()),
            Some(v) => Some(js::to_js_string(v)),
        };
        Interpolator {
            logger: logger.create("interpolator"),
            escape_fn,
            escape_value: get("escapeValue").is_none_or(js::truthy),
            use_raw_value_to_escape: flag("useRawValueToEscape", false),
            prefix,
            format_separator,
            prefix_text,
            nesting_prefix_text,
            nesting_options_separator,
            max_replaces,
            always_format: flag("alwaysFormat", false),
            regexp,
            regexp_unescape,
            nesting_regexp,
            options_regexp,
            missing_handler,
            key_separator,
            ignore_json: options.get("ignoreJSONStructure").is_none_or(js::truthy),
            default_variables: get("defaultVariables")
                .filter(|v| js::truthy(v))
                .cloned()
                .unwrap_or(Value::Object(Map::new())),
            skip_on_variables: flag("skipOnVariables", false),
        }
    }

    fn escape(&self, v: &Value) -> Value {
        match &self.escape_fn {
            Some(f) => f(v),
            None => match v {
                Value::String(s) => Value::String(utils::escape(s)),
                other => other.clone(),
            },
        }
    }

    fn deep_find_with_defaults(&self, data: &Value, key: &str) -> Option<Value> {
        let path = utils::get_path_with_defaults(data, &self.default_variables, key);
        if matches!(path, None | Some(Value::Null)) && self.ignore_json {
            let sep = self.key_separator.as_deref().unwrap_or(".");
            let found = utils::deep_find(Some(data), key, Some(sep));
            if found.is_some() {
                return found;
            }
            return utils::deep_find(Some(&self.default_variables), key, Some(sep));
        }
        path
    }

    fn merge_options(options: &Map<String, Value>, data: &Value, key: &str) -> Map<String, Value> {
        let mut merged = options.clone();
        if let Value::Object(d) = data {
            for (k, v) in d {
                merged.insert(k.clone(), v.clone());
            }
        }
        merged.insert("interpolationkey".into(), Value::String(key.into()));
        merged
    }

    fn option_skip_on_variables(&self, options: &Map<String, Value>) -> bool {
        match options.get("interpolation").and_then(|i| i.get("skipOnVariables")) {
            Some(v) => js::truthy(v),
            None => self.skip_on_variables,
        }
    }

    pub fn interpolate(
        &self,
        text: &Value,
        data: &Value,
        lng: Option<&str>,
        options: &Map<String, Value>,
        escape: Option<&dyn Fn(&Value) -> Value>,
        fmt: FormatCall<'_>,
    ) -> Value {
        let Value::String(s) = text else { return text.clone() };
        if !s.contains(&self.prefix_text) {
            return text.clone();
        }
        let default_escape = |v: &Value| if self.escape_value { self.escape(v) } else { v.clone() };
        let escape: &dyn Fn(&Value) -> Value = match escape {
            Some(e) => e,
            None => {
                if s.contains(&self.nesting_prefix_text)
                    && let Some(out) =
                        self.interpolate_around_nesting_options(s, data, lng, options, &default_escape, fmt)
                {
                    return Value::String(out);
                }
                &default_escape
            }
        };
        Value::String(self.replace_variables(s.clone(), data, lng, options, escape, fmt))
    }

    /// Leaves the options of $t(key, {...}) alone and interpolates the text around them.
    fn interpolate_around_nesting_options(
        &self,
        s: &str,
        data: &Value,
        lng: Option<&str>,
        options: &Map<String, Value>,
        escape: &dyn Fn(&Value) -> Value,
        fmt: FormatCall<'_>,
    ) -> Option<String> {
        let mut out = String::new();
        let mut last_end = 0;
        let mut pos = 0;
        while pos <= s.len() {
            let Some(caps) = self.nesting_regexp.captures_at(s, pos) else { break };
            let whole = caps.get(0).unwrap();
            let group = caps.get(1).unwrap();
            pos = if whole.end() == whole.start() { next_boundary(s, whole.end()) } else { whole.end() };
            let inner = whole.start() + self.nesting_prefix_text.len();
            let start = self.options_regexp.find(group.as_str()).map(|m| inner + m.end() - 1);
            let end_at = inner + group.as_str().rfind('}').map_or(0, |i| i + 1);
            let Some(start) = start else { continue };
            if !(end_at > start && !s[start..].starts_with(&self.prefix_text)) {
                continue;
            }
            let piece = Value::String(s[last_end..start].to_string());
            out += &js::make_string(Some(&self.interpolate(&piece, data, lng, options, Some(escape), fmt)));
            out += &s[start..end_at];
            last_end = end_at;
        }
        if last_end > 0 {
            let rest = Value::String(s[last_end..].to_string());
            out += &js::make_string(Some(&self.interpolate(&rest, data, lng, options, Some(escape), fmt)));
            return Some(out);
        }
        None
    }

    fn handle_format(
        &self,
        key: &str,
        data: &Value,
        lng: Option<&str>,
        options: &Map<String, Value>,
        fmt: FormatCall<'_>,
    ) -> Option<Value> {
        if !key.contains(&self.format_separator) {
            let path = self.deep_find_with_defaults(data, key);
            if self.always_format {
                return fmt(path, None, lng, &Self::merge_options(options, data, key));
            }
            return path;
        }
        let mut parts = key.split(self.format_separator.as_str());
        let k = parts.next().unwrap_or("").trim().to_string();
        let f = parts.collect::<Vec<_>>().join(&self.format_separator).trim().to_string();
        let value = self.deep_find_with_defaults(data, &k);
        fmt(value, Some(&f), lng, &Self::merge_options(options, data, &k))
    }

    fn replace_variables(
        &self,
        mut text: String,
        data: &Value,
        lng: Option<&str>,
        options: &Map<String, Value>,
        escape: &dyn Fn(&Value) -> Value,
        fmt: FormatCall<'_>,
    ) -> String {
        let original = text.clone();
        let skip_on_variables = self.option_skip_on_variables(options);
        let identity = |v: &Value| v.clone();
        let todos: [Todo<'_>; 2] = [(&self.regexp_unescape, &identity, true), (&self.regexp, escape, false)];
        let mut unescaped_values: Vec<(usize, usize)> = Vec::new();
        let mut shift: isize = 0;
        for (regex, safe_value_fn, is_unescape) in todos {
            let mut replaces = 0;
            let mut last_index = 0;
            while last_index <= text.len() {
                let Some(caps) = regex.captures_at(&text, last_index) else { break };
                let whole = caps.get(0).unwrap();
                let (match_index, match_end) = (whole.start(), whole.end());
                let m0 = whole.as_str().to_string();
                let m1 = caps.get(1).unwrap().as_str().to_string();
                let at = match_index as isize - shift;
                if let Some((_, e)) = unescaped_values.iter().find(|(s, e)| at >= *s as isize && at < *e as isize) {
                    last_index = (*e as isize + shift) as usize;
                    if last_index <= match_index {
                        last_index = next_boundary(&text, match_index);
                    }
                    continue;
                }
                let matched_var = m1.trim().to_string();
                let mut value = self.handle_format(&matched_var, data, lng, options, fmt);
                last_index = match_end;
                let value_text: Value = match value.take() {
                    None => {
                        let first =
                            matched_var.split(self.format_separator.as_str()).next().unwrap_or("").trim().to_string();
                        if let Some(h) = &self.missing_handler {
                            match h(&text, [&m0, &m1], options) {
                                v @ Value::String(_) => v,
                                _ => Value::String(String::new()),
                            }
                        } else if options.contains_key(&first) {
                            Value::String(String::new())
                        } else if skip_on_variables {
                            self.logger.warn_once(
                                &format!("{original}\0{m0}"),
                                &format!("missed to pass in variable {matched_var} for interpolating {original}"),
                            );
                            continue;
                        } else {
                            self.logger
                                .warn(&format!("missed to pass in variable {matched_var} for interpolating {text}"));
                            Value::String(String::new())
                        }
                    }
                    Some(v @ Value::String(_)) => v,
                    Some(v) if self.use_raw_value_to_escape => v,
                    Some(v) => Value::String(js::make_string(Some(&v))),
                };
                let safe_value = js::make_string(Some(&safe_value_fn(&value_text)));
                text = format!("{}{}{}", &text[..match_index], safe_value, &text[match_end..]);
                if skip_on_variables {
                    if is_unescape {
                        unescaped_values.push((match_index, match_index + safe_value.len()));
                    } else {
                        shift += safe_value.len() as isize - m0.len() as isize;
                    }
                    last_index = (match_end as isize + safe_value.len() as isize - m0.len() as isize) as usize;
                } else {
                    last_index = 0;
                }
                replaces += 1;
                if replaces >= self.max_replaces {
                    break;
                }
            }
        }
        text
    }

    /// Resolves `$t(key, {options}, format)` with `fc(key, options)`.
    pub fn nest(&self, text: &Value, fc: NestFn<'_>, options: &Map<String, Value>, fmt: FormatCall<'_>) -> Value {
        let Value::String(s) = text else { return text.clone() };
        if !s.contains(&self.nesting_prefix_text) {
            return text.clone();
        }
        let mut out = String::new();
        let mut last_end = 0;
        let mut pos = 0;
        while pos <= s.len() {
            let Some(caps) = self.nesting_regexp.captures_at(s, pos) else { break };
            let whole = caps.get(0).unwrap();
            pos = if whole.end() == whole.start() { next_boundary(s, whole.end()) } else { whole.end() };
            let mut inner = caps.get(1).unwrap().as_str().to_string();
            let mut cloned = match options.get("replace") {
                Some(Value::Object(r)) => r.clone(),
                _ => options.clone(),
            };
            cloned.insert("applyPostProcessor".into(), Value::Bool(false));
            cloned.remove("defaultValue");
            let mut formatters: Vec<String> = Vec::new();
            let has_options = inner.find('{').is_some_and(|o| inner[o..].contains('}'));
            let key_end = if has_options {
                inner.rfind('}').map(|i| i as isize + 1).unwrap_or(-1)
            } else {
                inner.find(&self.format_separator).map_or(-1, |i| i as isize)
            };
            if key_end != -1 {
                let ke = key_end as usize;
                formatters = utils::split_formats(&inner[ke..], &self.format_separator)
                    .into_iter()
                    .map(|f| f.trim().to_string())
                    .filter(|f| !f.is_empty())
                    .collect();
                inner.truncate(ke);
            }
            let (key, cloned) = self.handle_has_options(inner.trim(), cloned, options, fmt);
            let value = fc(&key, cloned);
            if js::truthy_opt(value.as_ref()) && whole.as_str() == s && !matches!(value, Some(Value::String(_))) {
                return value.unwrap();
            }
            let mut value_str = match &value {
                Some(Value::String(v)) => v.clone(),
                other => js::make_string(other.as_ref()),
            };
            if value_str.is_empty() {
                self.logger.warn(&format!("missed to resolve {inner} for nesting {s}"));
            }
            let mut value_out = Value::String(value_str.clone());
            if !formatters.is_empty() {
                let mut fmt_options = options.clone();
                fmt_options.insert("interpolationkey".into(), Value::String(inner.trim().to_string()));
                value_str = value_str.trim().to_string();
                value_out = Value::String(value_str);
                let lng = options.get("lng").filter(|l| js::truthy(l)).map(js::to_js_string);
                for f in &formatters {
                    value_out = fmt(Some(value_out), Some(f), lng.as_deref(), &fmt_options).unwrap_or(Value::Null);
                }
            }
            out += &s[last_end..whole.start()];
            out += &js::make_string(Some(&value_out));
            last_end = whole.end();
        }
        if last_end > 0 { Value::String(out + &s[last_end..]) } else { text.clone() }
    }

    fn escape_nesting_options_value(v: &Value) -> Value {
        let s = js::make_string(Some(v));
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            if matches!(c, '"' | '\'' | '\\' | '&' | '<' | '>') || (c as u32) < 0x20 {
                out += &format!("\\u{:04x}", c as u32);
            } else {
                out.push(c);
            }
        }
        Value::String(out)
    }

    fn handle_has_options(
        &self,
        key: &str,
        inherited: Map<String, Value>,
        options: &Map<String, Value>,
        fmt: FormatCall<'_>,
    ) -> (String, Map<String, Value>) {
        let sep = &self.nesting_options_separator;
        if !key.contains(sep.as_str()) {
            return (key.to_string(), inherited);
        }
        let pieces: Vec<&str> = self.options_regexp.split(key).collect();
        let template = Value::String(format!("{{{}", pieces.get(1).copied().unwrap_or("undefined")));
        let key = pieces[0].to_string();
        let lng = options.get("lng").filter(|l| js::truthy(l)).map(js::to_js_string);
        let data = Value::Object(inherited.clone());
        let mut options_string = String::new();
        let parse = |escape: &dyn Fn(&Value) -> Value, options_string: &mut String| -> Result<Value, String> {
            let s =
                js::make_string(Some(&self.interpolate(&template, &data, lng.as_deref(), options, Some(escape), fmt)));
            let singles = s.matches('\'').count();
            let doubles = s.matches('"').count();
            let s =
                if (singles.is_multiple_of(2) && doubles == 0) || doubles % 2 == 1 { s.replace('\'', "\"") } else { s };
            *options_string = s.clone();
            serde_json::from_str::<Value>(&s).map_err(|e| e.to_string())
        };
        let parsed = parse(&Self::escape_nesting_options_value, &mut options_string);
        let parsed = match parsed {
            Ok(Value::Object(mut parsed)) => {
                let verbatim: Vec<String> = if self.escape_value {
                    parsed.keys().filter(|k| k.starts_with("defaultValue") || *k == "joinArrays").cloned().collect()
                } else {
                    Vec::new()
                };
                if !verbatim.is_empty() {
                    let esc = |v: &Value| Self::escape_nesting_options_value(&self.escape(v));
                    let mut ignored = String::new();
                    match parse(&esc, &mut ignored) {
                        Ok(Value::Object(escaped)) => {
                            for k in verbatim {
                                parsed.insert(k.clone(), escaped.get(&k).cloned().unwrap_or(Value::Null));
                            }
                        }
                        _ => return (format!("{key}{sep}{options_string}"), inherited),
                    }
                }
                parsed
            }
            Ok(_) => {
                self.logger.warn(&format!("failed parsing options string in nesting for key {key}"));
                return (format!("{key}{sep}{options_string}"), inherited);
            }
            Err(e) => {
                self.logger.warn(&format!("failed parsing options string in nesting for key {key} {e}"));
                return (format!("{key}{sep}{options_string}"), inherited);
            }
        };
        let mut cloned = inherited;
        for (k, v) in parsed {
            cloned.insert(k, v);
        }
        if let Some(Value::String(dv)) = cloned.get("defaultValue")
            && dv.contains(&self.prefix)
        {
            cloned.remove("defaultValue");
        }
        (key, cloned)
    }
}
