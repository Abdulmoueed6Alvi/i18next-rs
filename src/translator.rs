//! The heart of i18next: key lookup with namespaces, fallbacks, plurals, context, objects,
//! interpolation and nesting.

use std::cell::Cell;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::formatter;
use crate::instance::{Config, I18next};
use crate::interpolator::Interpolator;
use crate::js;
use crate::plural_resolver;
use crate::store;
use crate::utils;

pub(crate) const MAX_NESTING_DEPTH: usize = 32;

const NOT_OBJECT_KEYS: &[&str] = &[
    "defaultValue",
    "ordinal",
    "context",
    "replace",
    "lng",
    "lngs",
    "fallbackLng",
    "ns",
    "keySeparator",
    "nsSeparator",
    "returnObjects",
    "returnDetails",
    "joinArrays",
    "postProcess",
    "interpolation",
];

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) struct Resolved {
    pub res: Option<Value>,
    pub used_key: Option<String>,
    pub exact_used_key: Option<String>,
    pub used_lng: Option<String>,
    pub used_ns: Option<String>,
}

type Opt = Map<String, Value>;

/// `opt.get(k)` with null read as missing (as the Python and Ruby ports do).
fn nn<'a>(m: &'a Opt, k: &str) -> Option<&'a Value> {
    m.get(k).filter(|v| !v.is_null())
}

fn truthy(m: &Opt, k: &str) -> bool {
    js::truthy_opt(m.get(k))
}

fn is_zero(count: Option<&Value>) -> bool {
    matches!(count, Some(v @ Value::Number(_)) if js::as_f64(v) == Some(0.0))
}

/// i18next's shouldHandleAsObject: anything but a string, boolean or number (null too).
fn handle_as_object(res: Option<&Value>) -> bool {
    !matches!(res, Some(Value::String(_) | Value::Bool(_) | Value::Number(_)))
}

fn has_default_value(options: &Opt) -> bool {
    options.keys().any(|k| k.starts_with("defaultValue"))
}

fn opt_str(v: Option<&Value>) -> Option<String> {
    v.filter(|v| js::truthy(v)).map(js::to_js_string)
}

/// One `t()` call: the instance, its settings and the language when the call started.
pub(crate) struct Ctx<'a> {
    pub inst: &'a I18next,
    pub cfg: Arc<Config>,
    pub language: Option<String>,
}

impl Ctx<'_> {
    fn o(&self, k: &str) -> Option<&Value> {
        self.cfg.options.get(k)
    }

    fn ot(&self, k: &str) -> bool {
        js::truthy_opt(self.o(k))
    }

    /// `opt[k]` when the call passed it, else the instance option.
    fn either<'b>(&'b self, opt: &'b Opt, k: &str) -> Option<&'b Value> {
        if opt.contains_key(k) { opt.get(k) } else { self.o(k) }
    }

    fn ns_separator(&self, opt: &Opt) -> Value {
        self.either(opt, "nsSeparator").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| Value::String(":".into()))
    }

    fn plural_sep(&self) -> String {
        js::rstr(self.o("pluralSeparator"))
    }

    pub fn run<T>(&self, f: impl FnOnce(&Self) -> T) -> Result<T, crate::NestingError> {
        let top = DEPTH.with(Cell::get) == 0;
        if top {
            FAILED.with(|c| c.set(false));
        }
        let out = f(self);
        if top && FAILED.with(Cell::get) {
            FAILED.with(|c| c.set(false));
            return Err(crate::NestingError(format!("nesting is more than {MAX_NESTING_DEPTH} levels deep")));
        }
        Ok(out)
    }

    pub fn exists(&self, keys: &[String], opt: &Opt) -> bool {
        let resolved = self.resolve(keys, opt);
        if resolved.res.is_none() {
            return false;
        }
        !(matches!(opt.get("returnObjects"), Some(Value::Bool(false))) && handle_as_object(resolved.res.as_ref()))
    }

    pub fn extract_from_key(&self, key: &str, opt: &Opt) -> (String, Vec<String>) {
        let ns_sep = self.ns_separator(opt);
        let key_sep = self.either(opt, "keySeparator");
        let namespaces = js::first_truthy(&[opt.get("ns"), self.o("defaultNS")]).cloned();
        let ns_sep_str = match &ns_sep {
            Value::String(s) => s.clone(),
            _ => String::new(),
        };
        let key_sep_str = match key_sep {
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        let would_check = js::truthy(&ns_sep) && key.contains(&js::to_js_string(&ns_sep));
        let seems_natural = would_check
            && !self.ot("userDefinedKeySeparator")
            && !truthy(opt, "keySeparator")
            && !self.ot("userDefinedNsSeparator")
            && !truthy(opt, "nsSeparator")
            && !utils::looks_like_object_path(key, &ns_sep_str, &key_sep_str);
        let list = |v: Option<&Value>| js::string_list(v);
        if would_check && !seems_natural {
            if self.cfg.interpolator.nesting_regexp.is_match(key) {
                return (key.to_string(), list(namespaces.as_ref()));
            }
            let sep = js::to_js_string(&ns_sep);
            let mut parts: Vec<&str> = key.split(sep.as_str()).collect();
            let mut namespaces = namespaces;
            let in_ns = self.inst.store().read().unwrap().ns.iter().any(|n| n == parts[0]);
            if Some(&ns_sep) != key_sep || in_ns {
                namespaces = Some(Value::String(parts.remove(0).to_string()));
            }
            let joiner = if matches!(key_sep, Some(Value::Bool(false))) { sep } else { js::rstr(key_sep) };
            return (parts.join(&joiner), list(namespaces.as_ref()));
        }
        (key.to_string(), list(namespaces.as_ref()))
    }

    fn suffix(&self, code: Option<&str>, count: &Value, ordinal: bool) -> String {
        plural_resolver::suffix(&self.cfg.lu, &self.plural_sep(), code, count, ordinal)
    }

    pub fn translate(&self, keys: &[String], opt: &Opt, last_key: Option<&[String]>) -> Option<Value> {
        let replaced = Cell::new(false);
        let mut out = self.translate_with(keys, opt, last_key, &replaced);
        if let Some(v) = out.as_mut() {
            settle_shared_replace(v, replaced.get());
        }
        out
    }

    /// `replaced` is set when `$t()` nesting changed the `replace` object of the options,
    /// which i18next does in place: the change then shows in every call that shares it.
    fn translate_with(
        &self,
        keys: &[String],
        opt: &Opt,
        last_key: Option<&[String]>,
        replaced: &Cell<bool>,
    ) -> Option<Value> {
        let mut opt = opt.clone();
        let keys: Vec<String> = keys.to_vec();
        let Some(last) = keys.last() else { return Some(Value::String(String::new())) };
        let return_details = js::truthy_opt(self.either(&opt, "returnDetails"));
        let key_separator = self.either(&opt, "keySeparator").cloned();
        let (key, namespaces) = self.extract_from_key(last, &opt);
        let namespace = namespaces.last().cloned();
        let ns_separator = js::to_js_string(&self.ns_separator(&opt));
        let lng: Option<String> = opt_str(opt.get("lng")).or_else(|| self.language.clone());
        let append_ns_cimode = truthy(&opt, "appendNamespaceToCIMode") || self.ot("appendNamespaceToCIMode");
        let ns_text = namespace.clone().unwrap_or_default();
        if lng.as_deref().is_some_and(|l| l.to_lowercase() == "cimode") {
            let res = if append_ns_cimode { format!("{ns_text}{ns_separator}{key}") } else { key.clone() };
            if return_details {
                return Some(details(
                    Some(Value::String(res)),
                    Some(&key),
                    Some(&key),
                    lng.as_deref(),
                    namespace.as_deref(),
                    self.details_params(&opt),
                ));
            }
            return Some(Value::String(res));
        }

        let resolved = self.resolve(&keys, &opt);
        let mut res = resolved.res.clone();
        let res_used_key = resolved.used_key.clone().filter(|k| !k.is_empty()).unwrap_or_else(|| key.clone());
        let res_exact_used_key =
            resolved.exact_used_key.clone().filter(|k| !k.is_empty()).unwrap_or_else(|| key.clone());
        let join_arrays = self.either(&opt, "joinArrays").cloned();
        let count = opt.get("count").cloned();
        let needs_plural = count.as_ref().is_some_and(|c| !c.is_string());
        let has_default = has_default_value(&opt);
        let sep = self.plural_sep();
        let ordinal = truthy(&opt, "ordinal");
        let count_v = count.clone().unwrap_or(Value::Null);
        let default_suffix = if needs_plural { self.suffix(lng.as_deref(), &count_v, ordinal) } else { String::new() };
        let ordinal_fallback_suffix =
            if ordinal && needs_plural { self.suffix(lng.as_deref(), &count_v, false) } else { String::new() };
        let needs_zero = needs_plural && !ordinal && is_zero(count.as_ref());
        let mut other_default = nn(&opt, "defaultValue").cloned();
        if other_default.is_none() && needs_plural {
            let k =
                if ordinal { format!("defaultValue{sep}ordinal{sep}other") } else { format!("defaultValue{sep}other") };
            other_default = nn(&opt, &k).cloned();
        }
        let count_default = nn(&opt, &format!("defaultValue{default_suffix}"))
            .or_else(|| nn(&opt, &format!("defaultValue{ordinal_fallback_suffix}")))
            .cloned()
            .or_else(|| other_default.clone());
        let default_value = if needs_zero { nn(&opt, &format!("defaultValue{sep}zero")).cloned() } else { None }
            .or_else(|| count_default.clone());

        let mut res_for_obj = res.clone();
        if !js::truthy_opt(res.as_ref()) && has_default {
            res_for_obj = default_value.clone();
        }
        let object_hit = res_for_obj.as_ref().is_some_and(|r| {
            js::truthy(r) && js::is_object(r) && !(matches!(join_arrays, Some(Value::String(_))) && r.is_array())
        });
        let object_not_returned = object_hit && !truthy(&opt, "returnObjects") && !self.ot("returnObjects");
        if object_not_returned {
            if let Some(handler) = &self.cfg.hooks.returned_object_handler {
                let mut o = opt.clone();
                o.insert("ns".into(), Value::from(namespaces.clone()));
                let r = handler(&res_used_key, res_for_obj.as_ref().unwrap(), &o);
                return Some(if return_details { self.details_from(&resolved, Some(r), &opt) } else { r });
            }
            self.cfg.logger.warn("accessing an object - but returnObjects options is not enabled!");
        }

        if object_hit && !object_not_returned {
            if js::truthy_opt(key_separator.as_ref()) {
                let key_sep = js::to_js_string(key_separator.as_ref().unwrap());
                let rfo = res_for_obj.as_ref().unwrap();
                let is_array = rfo.is_array();
                let mut copy = if is_array { Value::Array(Vec::new()) } else { Value::Object(Map::new()) };
                let new_key = if is_array { &res_exact_used_key } else { &res_used_key };
                for m in js::keys(rfo) {
                    let deep_key = format!("{new_key}{key_sep}{m}");
                    let mut sub_opt = opt.clone();
                    sub_opt.insert("joinArrays".into(), Value::Bool(false));
                    sub_opt.insert("ns".into(), Value::from(namespaces.clone()));
                    if has_default && !js::truthy_opt(res.as_ref()) {
                        let dv = if handle_as_object(default_value.as_ref()) {
                            default_value.as_ref().and_then(|d| js::get(d, &m)).cloned()
                        } else {
                            None
                        };
                        match dv {
                            None => {
                                sub_opt.remove("defaultValue");
                            }
                            Some(dv) => {
                                sub_opt.insert("defaultValue".into(), dv);
                            }
                        }
                    }
                    let child_replaced = Cell::new(false);
                    let mut value =
                        self.translate_with(std::slice::from_ref(&deep_key), &sub_opt, None, &child_replaced);
                    if child_replaced.get() {
                        mark_replace_nested(&mut opt);
                        replaced.set(true);
                    }
                    if js::strict_equal(value.as_ref(), Some(&Value::String(deep_key.clone()))) {
                        value = js::get(rfo, &m).cloned();
                    }
                    js::set(&mut copy, &m, value.unwrap_or(Value::Null));
                }
                res = Some(copy);
            }
        } else if let (Some(Value::String(joiner)), Some(Value::Array(items))) = (&join_arrays, &res) {
            let joined: Vec<String> = items.iter().map(|v| js::make_string(Some(v))).collect();
            let joined = joined.join(joiner);
            res = Some(Value::String(joined.clone()));
            if !joined.is_empty() {
                res = self.extend_translation(res, &keys, &mut opt, &resolved, last_key, replaced);
            }
        } else {
            let mut used_default = false;
            let mut used_key = false;
            if object_not_returned {
                res = None;
            }
            if !self.is_valid_lookup(res.as_ref())
                && has_default
                && !(object_not_returned && handle_as_object(default_value.as_ref()))
            {
                used_default = true;
                res = default_value.clone();
            }
            if !self.is_valid_lookup(res.as_ref()) && !(used_default && js::str_eq(res.as_ref(), "")) {
                used_key = true;
                res = Some(Value::String(key.clone()));
            }
            let no_value_fallback =
                truthy(&opt, "missingKeyNoValueFallbackToKey") || self.ot("missingKeyNoValueFallbackToKey");
            let res_for_missing = if no_value_fallback && used_key { None } else { res.clone() };
            let update_missing =
                has_default && !js::strict_equal(default_value.as_ref(), res.as_ref()) && self.ot("updateMissing");
            if !object_not_returned && (used_key || used_default || update_missing) {
                let missing_suffix = if needs_plural && !update_missing {
                    self.suffix(lng.as_deref(), &count_v, ordinal)
                } else {
                    String::new()
                };
                let shown = if update_missing { default_value.as_ref() } else { res.as_ref() };
                self.cfg.logger.log(&format!(
                    "{}: {} {} {key}{missing_suffix} {}",
                    if update_missing { "updateKey" } else { "missingKey" },
                    lng.as_deref().unwrap_or("undefined"),
                    ns_text,
                    js::make_string(shown)
                ));
                self.handle_missing(Missing {
                    opt: &opt,
                    lng: lng.clone(),
                    namespace: namespace.clone(),
                    key: &key,
                    res: res.clone(),
                    res_for_missing,
                    default_value: default_value.clone(),
                    count_default: count_default.clone(),
                    other_default: other_default.clone(),
                    default_suffix: &default_suffix,
                    needs_plural,
                    needs_zero,
                    has_default,
                    update_missing,
                });
            }
            res = self.extend_translation(res, &keys, &mut opt, &resolved, last_key, replaced);
            if used_key && js::str_eq(res.as_ref(), &key) && self.ot("appendNamespaceToMissingKey") {
                res = Some(Value::String(format!("{ns_text}{ns_separator}{key}")));
            }
            if (used_key || used_default)
                && let Some(parse_missing) = &self.cfg.hooks.parse_missing_key_handler
            {
                let shown_key = if self.ot("appendNamespaceToMissingKey") {
                    format!("{ns_text}{ns_separator}{key}")
                } else {
                    key.clone()
                };
                let dv = if used_default { res.clone() } else { None };
                res = Some(parse_missing(&shown_key, dv.as_ref(), &opt));
            }
        }
        if return_details {
            return Some(self.details_from(&resolved, res, &opt));
        }
        res
    }

    fn extend_translation(
        &self,
        res: Option<Value>,
        keys: &[String],
        opt: &mut Opt,
        resolved: &Resolved,
        last_key: Option<&[String]>,
        replaced: &Cell<bool>,
    ) -> Option<Value> {
        let mut res = res;
        if !truthy(opt, "skipInterpolation") {
            let custom;
            let ip: &Interpolator = if let Some(Value::Object(per_call)) = opt.get("interpolation") {
                let mut merged = self.cfg.options.clone();
                let mut interp = match self.o("interpolation") {
                    Some(Value::Object(m)) => m.clone(),
                    _ => Map::new(),
                };
                for (k, v) in per_call {
                    interp.insert(k.clone(), v.clone());
                }
                merged.insert("interpolation".into(), Value::Object(interp));
                custom = Interpolator::new(
                    &merged,
                    &self.cfg.logger,
                    self.cfg.hooks.escape.clone(),
                    self.cfg.hooks.missing_interpolation_handler.clone(),
                );
                &custom
            } else {
                &self.cfg.interpolator
            };
            let per_call_skip = match opt.get("interpolation") {
                Some(Value::Object(m)) => m.get("skipOnVariables").cloned(),
                _ => None,
            };
            let skip_on_variables = match (&res, per_call_skip) {
                (Some(Value::String(_)), None) => {
                    self.o("interpolation").and_then(|i| js::get(i, "skipOnVariables")).is_some_and(js::truthy)
                }
                (Some(Value::String(_)), Some(v)) => js::truthy(&v),
                _ => false,
            };
            let count_nesting = |r: &Option<Value>| match r {
                Some(Value::String(s)) if s.contains(&ip.nesting_prefix_text) => ip.nesting_regexp.find_iter(s).count(),
                _ => 0,
            };
            let nest_before = if skip_on_variables { count_nesting(&res) } else { 0 };
            let replace = opt.get("replace");
            let mut data: Value = match replace {
                Some(r) if js::truthy(r) && !r.is_string() => r.clone(),
                _ => Value::Object(opt.clone()),
            };
            if let Some(Value::Object(defaults)) = self.o("interpolation").and_then(|i| js::get(i, "defaultVariables"))
            {
                let mut merged = defaults.clone();
                if let Value::Object(d) = &data {
                    for (k, v) in d {
                        merged.insert(k.clone(), v.clone());
                    }
                }
                data = Value::Object(merged);
            }
            let lng = opt_str(opt.get("lng")).or_else(|| self.language.clone()).or_else(|| resolved.used_lng.clone());
            let fmt = self.format_call(&ip.format_separator);
            if let Some(r) = &res {
                res = Some(ip.interpolate(r, &data, lng.as_deref(), opt, None, &fmt));
            }
            if skip_on_variables && matches!(res, Some(Value::String(_))) {
                let nest_after = count_nesting(&res);
                if nest_before < nest_after {
                    opt.insert("nest".into(), Value::Bool(false));
                }
            }
            if !truthy(opt, "lng") && js::truthy_opt(resolved.res.as_ref()) {
                let l = self.language.clone().or_else(|| resolved.used_lng.clone());
                opt.insert("lng".into(), l.map_or(Value::Null, Value::String));
            }
            if !matches!(opt.get("nest"), Some(Value::Bool(false)))
                && let Some(r) = &res
            {
                let opt_ref: &Opt = opt;
                let context = truthy(opt_ref, "context");
                let mut fc = |k: &str, o: Opt| -> Option<Value> {
                    if let Some(last) = last_key
                        && last.first().is_some_and(|l| l == k)
                        && !context
                    {
                        self.cfg.logger.warn(&format!(
                            "It seems you are nesting recursively key: {k} in key: {}",
                            keys.first().map_or("", String::as_str)
                        ));
                        return None;
                    }
                    self.nested_translate(k, &o, keys)
                };
                let nests = matches!(r, Value::String(s) if ip.nesting_regexp.is_match(s));
                res = Some(ip.nest(r, &mut fc, opt_ref, &fmt));
                if nests && matches!(opt.get("replace"), Some(Value::Object(_))) {
                    mark_replace_nested(opt);
                    replaced.set(true);
                }
            }
        }
        self.post_process(res, keys, opt, resolved)
    }

    fn format_call<'s>(
        &'s self,
        separator: &'s str,
    ) -> impl Fn(Option<Value>, Option<&str>, Option<&str>, &Opt) -> Option<Value> + 's {
        move |value, f, lng, options| {
            let value = value?;
            Some(formatter::format(&self.cfg.formats, &self.cfg.logger, separator, value, f, lng, options))
        }
    }

    fn nested_translate(&self, key: &str, options: &Opt, keys: &[String]) -> Option<Value> {
        let depth = DEPTH.with(Cell::get) + 1;
        if depth > MAX_NESTING_DEPTH || FAILED.with(Cell::get) {
            FAILED.with(|c| c.set(true));
            return None;
        }
        DEPTH.with(|c| c.set(depth));
        let out = self.translate(&[key.to_string()], options, Some(keys));
        DEPTH.with(|c| c.set(depth - 1));
        out
    }

    pub fn resolve(&self, keys: &[String], opt: &Opt) -> Resolved {
        let mut found: Option<Value> = None;
        let (mut used_key, mut exact_used_key, mut used_lng, mut used_ns) = (None, None, None, None);
        let sep = self.plural_sep();
        let context_sep = opt_str(self.o("contextSeparator")).unwrap_or_else(|| "_".into());
        let ordinal = truthy(opt, "ordinal");
        let count = opt.get("count").cloned().unwrap_or(Value::Null);
        for k in keys {
            if self.is_valid_lookup(found.as_ref()) {
                break;
            }
            let (key, mut namespaces) = self.extract_from_key(k, opt);
            used_key = Some(key.clone());
            if self.ot("fallbackNS") {
                namespaces.extend(js::string_list(self.o("fallbackNS")));
            }
            let needs_plural = opt.get("count").is_some_and(|c| !c.is_string());
            let needs_zero = needs_plural && !ordinal && is_zero(opt.get("count"));
            let context = opt.get("context");
            let needs_context =
                matches!(context, Some(Value::String(_) | Value::Number(_))) && !js::str_eq(context, "");
            let context_text = js::make_string(context);
            let codes: Vec<String> = if truthy(opt, "lngs") {
                js::string_list(opt.get("lngs"))
            } else {
                let code = opt_str(opt.get("lng")).or_else(|| self.language.clone());
                self.cfg.lu.to_resolve_hierarchy(code.as_deref(), opt.get("fallbackLng"), &self.cfg.hooks)
            };
            for ns in &namespaces {
                if self.is_valid_lookup(found.as_ref()) {
                    break;
                }
                used_ns = Some(ns.clone());
                for code in &codes {
                    if self.is_valid_lookup(found.as_ref()) {
                        break;
                    }
                    used_lng = Some(code.clone());
                    let mut final_keys = vec![key.clone()];
                    let plural_suffix =
                        if needs_plural { self.suffix(Some(code), &count, ordinal) } else { String::new() };
                    let zero_suffix = format!("{sep}zero");
                    let ordinal_prefix = format!("{sep}ordinal{sep}");
                    if needs_plural {
                        if ordinal && plural_suffix.starts_with(&ordinal_prefix) {
                            final_keys.push(format!("{key}{}", plural_suffix.replacen(&ordinal_prefix, &sep, 1)));
                        }
                        final_keys.push(format!("{key}{plural_suffix}"));
                        if needs_zero {
                            final_keys.push(format!("{key}{zero_suffix}"));
                        }
                    }
                    if needs_context {
                        let context_key = format!("{key}{context_sep}{context_text}");
                        final_keys.push(context_key.clone());
                        if needs_plural {
                            if ordinal && plural_suffix.starts_with(&ordinal_prefix) {
                                final_keys
                                    .push(format!("{context_key}{}", plural_suffix.replacen(&ordinal_prefix, &sep, 1)));
                            }
                            final_keys.push(format!("{context_key}{plural_suffix}"));
                            if needs_zero {
                                final_keys.push(format!("{context_key}{zero_suffix}"));
                            }
                        }
                    }
                    if needs_plural {
                        let other_suffix =
                            if ordinal { format!("{ordinal_prefix}other") } else { format!("{sep}other") };
                        if plural_suffix != other_suffix {
                            if needs_context {
                                final_keys.insert(0, format!("{key}{context_sep}{context_text}{other_suffix}"));
                            }
                            final_keys.insert(0, format!("{key}{other_suffix}"));
                        }
                    }
                    while let Some(possible) = final_keys.pop() {
                        if possible.is_empty() {
                            break;
                        }
                        if self.is_valid_lookup(found.as_ref()) {
                            continue;
                        }
                        found = self.get_resource(code, ns, &possible, opt);
                        exact_used_key = Some(possible);
                    }
                }
            }
        }
        Resolved { res: found, used_key, exact_used_key, used_lng, used_ns }
    }

    pub fn is_valid_lookup(&self, res: Option<&Value>) -> bool {
        match res {
            None => false,
            Some(Value::Null) => self.ot("returnNull"),
            Some(Value::String(s)) if s.is_empty() => self.ot("returnEmptyString"),
            Some(_) => true,
        }
    }

    fn get_resource(&self, code: &str, ns: &str, key: &str, opt: &Opt) -> Option<Value> {
        let key_sep = store::separator(self.either(opt, "keySeparator").or(Some(&Value::String(".".into()))));
        let ignore_json = self.either(opt, "ignoreJSONStructure").is_none_or(js::truthy);
        self.inst.store().read().unwrap().get_resource(code, ns, Some(key), key_sep.as_deref(), ignore_json)
    }

    pub fn used_params(&self, options: &Opt) -> Opt {
        let replace = options.get("replace");
        let use_replace = replace.is_some_and(|r| js::truthy(r) && !r.is_string());
        let mut data: Opt = match replace {
            Some(Value::Object(r)) if use_replace => r.clone(),
            _ if use_replace => Map::new(),
            _ => options.clone(),
        };
        if use_replace && let Some(c) = options.get("count") {
            data.insert("count".into(), c.clone());
        }
        if let Some(Value::Object(defaults)) = self.o("interpolation").and_then(|i| js::get(i, "defaultVariables")) {
            let mut merged = defaults.clone();
            for (k, v) in data {
                merged.insert(k, v);
            }
            data = merged;
        }
        if !use_replace {
            data.retain(|k, _| !NOT_OBJECT_KEYS.contains(&k.as_str()));
        }
        data
    }

    /// used_params for a details object. When i18next returns the `replace` object itself
    /// (no count, no default variables), later in-place changes to it show there too, so
    /// it is marked and settled when the call ends.
    fn details_params(&self, options: &Opt) -> Opt {
        let mut data = self.used_params(options);
        let shared = matches!(options.get("replace"), Some(Value::Object(_)))
            && !options.contains_key("count")
            && !matches!(self.o("interpolation").and_then(|i| js::get(i, "defaultVariables")), Some(d) if js::truthy(d));
        if shared {
            data.insert(SHARED_REPLACE.into(), Value::Bool(true));
        }
        data
    }

    fn details_from(&self, resolved: &Resolved, res: Option<Value>, opt: &Opt) -> Value {
        details(
            res,
            resolved.used_key.as_deref(),
            resolved.exact_used_key.as_deref(),
            resolved.used_lng.as_deref(),
            resolved.used_ns.as_deref(),
            self.details_params(opt),
        )
    }

    fn post_process(&self, res: Option<Value>, keys: &[String], opt: &Opt, resolved: &Resolved) -> Option<Value> {
        let names = match opt.get("postProcess") {
            Some(v) if js::truthy(v) => Some(v),
            _ => self.o("postProcess"),
        };
        let names: Vec<String> = match names {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) => a.iter().map(js::to_js_string).collect(),
            _ => return res,
        };
        let mut value = match res {
            None | Some(Value::Null) => return res,
            Some(v) => v,
        };
        if names.is_empty() || matches!(opt.get("applyPostProcessor"), Some(Value::Bool(false))) {
            return Some(value);
        }
        let mut pp_options = opt.clone();
        if self.ot("postProcessPassResolved") {
            let mut r = Map::new();
            r.insert("res".into(), resolved.res.clone().unwrap_or(Value::Null));
            r.insert("usedKey".into(), resolved.used_key.clone().map_or(Value::Null, Value::String));
            r.insert("exactUsedKey".into(), resolved.exact_used_key.clone().map_or(Value::Null, Value::String));
            r.insert("usedLng".into(), resolved.used_lng.clone().map_or(Value::Null, Value::String));
            r.insert("usedNS".into(), resolved.used_ns.clone().map_or(Value::Null, Value::String));
            r.insert("usedParams".into(), Value::Object(self.used_params(opt)));
            let mut o = Map::new();
            o.insert("i18nResolved".into(), Value::Object(r));
            for (k, v) in opt {
                o.insert(k.clone(), v.clone());
            }
            pp_options = o;
        }
        for name in names {
            let processor = self.inst.post_processor(&name);
            let Some(processor) = processor else {
                self.cfg.logger.warn_once(
                    &format!("postProcess:{name}"),
                    &format!("postProcess: '{name}' is not registered on this i18next instance"),
                );
                continue;
            };
            if let Some(out) = processor(&value, keys, &pp_options) {
                value = out;
            }
        }
        Some(value)
    }

    fn handle_missing(&self, m: Missing<'_>) {
        if !self.ot("saveMissing") {
            return;
        }
        let sep = self.plural_sep();
        let current = opt_str(m.opt.get("lng")).or_else(|| self.language.clone());
        let hooks = &self.cfg.hooks;
        let fallback_lngs = self.cfg.lu.fallback_codes(self.o("fallbackLng"), current.as_deref(), hooks);
        let save_to = self.o("saveMissingTo");
        let lngs: Vec<Option<String>> =
            if js::str_eq(save_to, "fallback") && fallback_lngs.first().is_some_and(|f| !f.is_empty()) {
                fallback_lngs.into_iter().map(Some).collect()
            } else if js::str_eq(save_to, "all") {
                self.cfg.lu.to_resolve_hierarchy(current.as_deref(), None, hooks).into_iter().map(Some).collect()
            } else {
                vec![current.clone()]
            };
        let deliver = |l: Vec<Option<String>>, k: String, specific_default: Option<Value>| {
            let for_missing = if m.has_default && !js::strict_equal(specific_default.as_ref(), m.res.as_ref()) {
                specific_default
            } else {
                m.res_for_missing.clone()
            };
            let for_missing = for_missing.unwrap_or(Value::Null);
            let ns = m.namespace.clone().unwrap_or_default();
            if let Some(handler) = &hooks.missing_key_handler {
                handler(&l, &ns, &k, &for_missing, m.update_missing, m.opt);
            } else if let Some(Some(first)) = l.first()
                && !first.is_empty()
                && !k.is_empty()
                && self.inst.has_loaded_namespace()
            {
                self.inst.add_resource(first, &ns, &k, for_missing.clone());
            }
            let lngs_value = Value::Array(l.iter().map(|x| x.clone().map_or(Value::Null, Value::String)).collect());
            self.inst.emit(
                "missingKey",
                &[
                    lngs_value,
                    m.namespace.clone().map_or(Value::Null, Value::String),
                    Value::String(k),
                    m.res.clone().unwrap_or(Value::Null),
                ],
            );
        };
        if self.ot("saveMissingPlurals") && m.needs_plural {
            for language in lngs {
                let mut suffixes =
                    plural_resolver::suffixes(&self.cfg.lu, &sep, language.as_deref(), truthy(m.opt, "ordinal"));
                let zero_default = nn(m.opt, &format!("defaultValue{sep}zero"));
                let zero = format!("{sep}zero");
                if m.needs_zero && zero_default.is_some() && !suffixes.contains(&zero) {
                    suffixes.push(zero);
                }
                for suffix in suffixes {
                    let value = nn(m.opt, &format!("defaultValue{suffix}"))
                        .cloned()
                        .or_else(|| {
                            if suffix == m.default_suffix { m.count_default.clone() } else { m.other_default.clone() }
                        })
                        .or_else(|| m.default_value.clone());
                    deliver(vec![language.clone()], format!("{}{suffix}", m.key), value);
                }
            }
        } else {
            deliver(lngs, m.key.to_string(), m.default_value.clone());
        }
    }
}

const SHARED_REPLACE: &str = "\u{0}i18next:shared-replace";

/// Removes the marks [`Ctx::details_params`] left, applying the in-place change of the
/// shared `replace` object where it happened.
fn settle_shared_replace(v: &mut Value, replaced: bool) {
    match v {
        Value::Object(m) => {
            if m.remove(SHARED_REPLACE).is_some() && replaced {
                m.insert("applyPostProcessor".into(), Value::Bool(false));
                m.remove("defaultValue");
            }
            for x in m.values_mut() {
                settle_shared_replace(x, replaced);
            }
        }
        Value::Array(a) => {
            for x in a {
                settle_shared_replace(x, replaced);
            }
        }
        _ => {}
    }
}

/// What i18next's nest() does to `options.replace` in place.
fn mark_replace_nested(opt: &mut Opt) {
    if let Some(Value::Object(r)) = opt.get_mut("replace") {
        r.insert("applyPostProcessor".into(), Value::Bool(false));
        r.remove("defaultValue");
    }
}

struct Missing<'a> {
    opt: &'a Opt,
    #[allow(dead_code)]
    lng: Option<String>,
    namespace: Option<String>,
    key: &'a str,
    res: Option<Value>,
    res_for_missing: Option<Value>,
    default_value: Option<Value>,
    count_default: Option<Value>,
    other_default: Option<Value>,
    default_suffix: &'a str,
    needs_plural: bool,
    needs_zero: bool,
    has_default: bool,
    update_missing: bool,
}

/// What `t()` returns with `returnDetails`.
pub(crate) fn details(
    res: Option<Value>,
    used_key: Option<&str>,
    exact_used_key: Option<&str>,
    used_lng: Option<&str>,
    used_ns: Option<&str>,
    used_params: Opt,
) -> Value {
    let s = |v: Option<&str>| v.map_or(Value::Null, |x| Value::String(x.to_string()));
    let mut m = Map::new();
    m.insert("res".into(), res.unwrap_or(Value::Null));
    m.insert("usedKey".into(), s(used_key));
    m.insert("exactUsedKey".into(), s(exact_used_key));
    m.insert("usedLng".into(), s(used_lng));
    m.insert("usedNS".into(), s(used_ns));
    m.insert("usedParams".into(), Value::Object(used_params));
    Value::Object(m)
}
