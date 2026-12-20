//! Language code handling: formatting, fallbacks and the lookup order
//! ("de-AT" -> "de" -> fallbacks).

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Map, Value};

use crate::Hooks;
use crate::js;
use crate::locale::canonicalize;
use crate::logger::Logger;
use crate::utils;

pub(crate) struct LanguageUtils {
    options: Map<String, Value>,
    logger: Logger,
    formatted: Mutex<HashMap<String, String>>,
    hierarchy: Mutex<HashMap<(String, String), Vec<String>>>,
}

impl LanguageUtils {
    pub fn new(options: Map<String, Value>, logger: Logger) -> Self {
        LanguageUtils {
            options,
            logger: logger.create("languageUtils"),
            formatted: Mutex::new(HashMap::new()),
            hierarchy: Mutex::new(HashMap::new()),
        }
    }

    fn opt(&self, k: &str) -> Option<&Value> {
        self.options.get(k)
    }

    pub fn script_part_from_code(&self, code: &str) -> Option<String> {
        let code = utils::cleaned_code(code);
        if !code.contains('-') {
            return None;
        }
        let mut p: Vec<&str> = code.split('-').collect();
        if p.len() == 2 {
            return None;
        }
        p.pop();
        if p[p.len() - 1].eq_ignore_ascii_case("x") {
            return None;
        }
        Some(self.format_language_code(&p.join("-")))
    }

    pub fn language_part_from_code(&self, code: &str) -> String {
        let code = utils::cleaned_code(code);
        if code.is_empty() {
            return code;
        }
        match code.split_once('-') {
            None => self.format_language_code(&code),
            Some((first, _)) => self.format_language_code(first),
        }
    }

    pub fn format_language_code(&self, code: &str) -> String {
        if let Some(f) = self.formatted.lock().unwrap().get(code) {
            return f.clone();
        }
        let f = self.format_uncached(code);
        let mut cache = self.formatted.lock().unwrap();
        if cache.len() >= 1000 {
            cache.clear();
        }
        cache.insert(code.to_string(), f.clone());
        f
    }

    fn supported_list(&self) -> Option<&Vec<Value>> {
        match self.opt("supportedLngs") {
            Some(Value::Array(a)) if !a.is_empty() => Some(a),
            _ => None,
        }
    }

    pub fn is_supported_code(&self, code: Option<&str>) -> bool {
        let Some(list) = self.supported_list() else { return true };
        let Some(mut code) = code.map(str::to_string) else { return false };
        if js::str_eq(self.opt("load"), "languageOnly") || js::truthy_opt(self.opt("nonExplicitSupportedLngs")) {
            code = self.language_part_from_code(&code);
        }
        let formatted = self.format_language_code(&code);
        list.iter().any(|l| l.as_str().is_some_and(|l| self.format_language_code(l) == formatted))
    }

    pub fn best_match_from_codes(&self, codes: Option<&[String]>, hooks: &Hooks) -> Option<String> {
        let codes = codes?;
        let supported = js::present(self.opt("supportedLngs"));
        let mut found: Option<String> = None;
        for code in codes {
            if found.is_some() {
                break;
            }
            let cleaned = self.format_language_code(code);
            if !supported || self.is_supported_code(Some(&cleaned)) {
                found = Some(cleaned);
            }
        }
        if found.is_none() && supported {
            for code in codes {
                if found.is_some() {
                    break;
                }
                let sc_only = self.script_part_from_code(code);
                if sc_only.is_some() && self.is_supported_code(sc_only.as_deref()) {
                    found = sc_only;
                    continue;
                }
                let lng_only = self.language_part_from_code(code);
                if self.is_supported_code(Some(&lng_only)) {
                    found = Some(lng_only);
                    continue;
                }
                let list = js::string_list(self.opt("supportedLngs"));
                for l in list.iter().map(|x| self.format_language_code(x)) {
                    if l == lng_only {
                        found = Some(l);
                        break;
                    }
                    if !l.contains('-') && !lng_only.contains('-') {
                        continue;
                    }
                    if l.contains('-') && !lng_only.contains('-') && l[..l.find('-').unwrap()] == lng_only {
                        found = Some(l);
                        break;
                    }
                }
            }
        }
        found.or_else(|| self.fallback_codes(self.opt("fallbackLng"), None, hooks).into_iter().next())
    }

    pub fn fallback_codes(&self, fallbacks: Option<&Value>, code: Option<&str>, hooks: &Hooks) -> Vec<String> {
        let computed;
        let fallbacks = match (&hooks.fallback_lng, fallbacks) {
            (Some(f), Some(v)) if js::str_eq(Some(v), crate::FALLBACK_FN) => {
                computed = f(code);
                &computed
            }
            (_, Some(v)) => v,
            _ => return Vec::new(),
        };
        if !js::truthy(fallbacks) {
            return Vec::new();
        }
        match fallbacks {
            Value::String(s) => return vec![s.clone()],
            Value::Array(_) => return js::string_list(Some(fallbacks)),
            Value::Object(_) => {}
            _ => return Vec::new(),
        }
        let own = |k: &str| fallbacks.get(k).filter(|v| js::truthy(v)).cloned();
        let Some(code) = code else {
            // i18next returns fallbacks.default as it is here, so a string gives its characters
            return match own("default") {
                Some(Value::String(s)) => s.chars().map(String::from).collect(),
                other => other.map(|v| js::string_list(Some(&v))).unwrap_or_default(),
            };
        };
        let found = own(code)
            .or_else(|| self.script_part_from_code(code).and_then(|c| own(&c)))
            .or_else(|| own(&self.format_language_code(code)))
            .or_else(|| own(&self.language_part_from_code(code)))
            .or_else(|| own("default"));
        found.map(|v| js::string_list(Some(&v))).unwrap_or_default()
    }

    /// The languages to look in, in order, for a code: the code, its script and language
    /// parts and the fallbacks, filtered by supportedLngs. `fallback_code` overrides
    /// fallbackLng (`Some(Value::Bool(false))` for none).
    pub fn to_resolve_hierarchy(
        &self,
        code: Option<&str>,
        fallback_code: Option<&Value>,
        hooks: &Hooks,
    ) -> Vec<String> {
        let fallback = self.opt("fallbackLng");
        let dynamic = js::str_eq(fallback, crate::FALLBACK_FN);
        let cache_key = match (code, fallback_code) {
            (Some(c), None) if !dynamic => Some((c.to_string(), "\0undefined".to_string())),
            (Some(c), Some(Value::Bool(false))) => Some((c.to_string(), "\0false".to_string())),
            (Some(c), Some(Value::String(f))) => Some((c.to_string(), f.clone())),
            _ => None,
        };
        if let Some(k) = &cache_key
            && let Some(found) = self.hierarchy.lock().unwrap().get(k)
        {
            return found.clone();
        }
        let fallbacks = match fallback_code {
            Some(Value::Bool(false)) => Vec::new(),
            other => {
                let source = other.filter(|v| js::truthy(v)).or(fallback).filter(|v| js::truthy(v));
                self.fallback_codes(source, code, hooks)
            }
        };
        let mut codes: Vec<String> = Vec::new();
        let add = |c: Option<String>, codes: &mut Vec<String>| {
            let Some(c) = c.filter(|c| !c.is_empty()) else { return };
            if self.is_supported_code(Some(&c)) {
                codes.push(c);
            } else {
                self.logger.warn(&format!("rejecting language code not found in supportedLngs: {c}"));
            }
        };
        let load = self.opt("load").and_then(Value::as_str).unwrap_or("all");
        if let Some(code) = code {
            if code.contains('-') || code.contains('_') {
                if load != "languageOnly" {
                    add(Some(self.format_language_code(code)), &mut codes);
                }
                if load != "languageOnly" && load != "currentOnly" {
                    add(self.script_part_from_code(code), &mut codes);
                }
                if load != "currentOnly" {
                    add(Some(self.language_part_from_code(code)), &mut codes);
                }
            } else {
                add(Some(self.format_language_code(code)), &mut codes);
            }
        }
        for fc in fallbacks {
            let formatted = self.format_language_code(&fc);
            if !codes.contains(&formatted) {
                add(Some(formatted), &mut codes);
            }
        }
        if let Some(k) = cache_key {
            let mut cache = self.hierarchy.lock().unwrap();
            if cache.len() >= 1000 {
                cache.clear();
            }
            cache.insert(k, codes.clone());
        }
        codes
    }

    fn format_uncached(&self, code: &str) -> String {
        let has_subtags = code.contains('-');
        let lower_case = js::truthy_opt(self.opt("lowerCaseLng"));
        if (has_subtags || !matches!(self.opt("cleanCode"), Some(Value::Bool(false))))
            && let Ok(canonical) = canonicalize(code)
        {
            if has_subtags || canonical.eq_ignore_ascii_case(code) {
                return if lower_case { canonical.to_lowercase() } else { canonical };
            }
            return code.to_lowercase();
        }
        if lower_case || (js::truthy_opt(self.opt("cleanCode")) && !has_subtags) {
            code.to_lowercase()
        } else {
            code.to_string()
        }
    }
}
