//! One i18next instance: options, translations, the current language and `t()`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::formatter::{FactoryFn, FormatFn, Formats};
use crate::interpolator::Interpolator;
use crate::js;
use crate::language_utils::LanguageUtils;
use crate::logger::Logger;
use crate::options;
use crate::store::{self, StoreData};
use crate::translator::Ctx;
use crate::utils;
use crate::{Hooks, ListenerFn, NestingError, PostProcessFn};

const RTL_LANGUAGES: &[&str] = &[
    "ar", "shu", "sqr", "ssh", "xaa", "yhd", "yud", "aao", "abh", "abv", "acm", "acq", "acw", "acx", "acy", "adf",
    "ads", "aeb", "aec", "afb", "ajp", "apc", "apd", "arb", "arq", "ars", "ary", "arz", "auz", "avl", "ayh", "ayl",
    "ayn", "ayp", "bbz", "pga", "he", "iw", "ps", "pbt", "pbu", "pst", "prp", "prd", "ug", "ur", "ydd", "yds", "yih",
    "ji", "yi", "hbo", "men", "xmn", "fa", "jpr", "peo", "pes", "prs", "dv", "sam", "ckb",
];

fn defaults() -> Map<String, Value> {
    let v = json!({
        "debug": false,
        "ns": ["translation"],
        "defaultNS": ["translation"],
        "fallbackLng": false,
        "fallbackNS": false,
        "supportedLngs": false,
        "nonExplicitSupportedLngs": false,
        "load": "all",
        "preload": false,
        "keySeparator": ".",
        "nsSeparator": ":",
        "pluralSeparator": "_",
        "contextSeparator": "_",
        "partialBundledLanguages": false,
        "saveMissing": false,
        "updateMissing": false,
        "saveMissingTo": "fallback",
        "saveMissingPlurals": true,
        "postProcess": false,
        "postProcessPassResolved": false,
        "returnNull": false,
        "returnEmptyString": false,
        "returnObjects": false,
        "joinArrays": false,
        "appendNamespaceToMissingKey": false,
        "appendNamespaceToCIMode": false,
        "interpolation": {
            "escapeValue": true,
            "prefix": "{{",
            "suffix": "}}",
            "formatSeparator": ",",
            "unescapePrefix": "-",
            "nestingPrefix": "$t(",
            "nestingSuffix": ")",
            "nestingOptionsSeparator": ",",
            "maxReplaces": 1000,
            "skipOnVariables": true
        }
    });
    match v {
        Value::Object(m) => m,
        _ => unreachable!(),
    }
}

/// The settings a `t()` call reads; replaced as a whole when they change.
pub(crate) struct Config {
    pub options: Map<String, Value>,
    pub hooks: Hooks,
    pub lu: LanguageUtils,
    pub interpolator: Interpolator,
    pub logger: Logger,
    pub formats: Arc<Formats>,
}

#[derive(Default, Clone)]
struct LangState {
    language: Option<String>,
    languages: Option<Vec<String>>,
    resolved_language: Option<String>,
}

/// Returned by [`I18next::on`]; pass it to [`I18next::off`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ListenerId(u64);

/// An i18next instance. It is `Send + Sync`: share it (for example in an `Arc`) and call
/// `t()` from any thread.
pub struct I18next {
    cfg: RwLock<Arc<Config>>,
    user_options: RwLock<Map<String, Value>>,
    store: RwLock<Arc<RwLock<StoreData>>>,
    state: RwLock<LangState>,
    configured_lngs: RwLock<Vec<String>>,
    post_processors: RwLock<HashMap<String, PostProcessFn>>,
    listeners: RwLock<Vec<(ListenerId, String, ListenerFn)>>,
    next_listener: AtomicU64,
    formats: Arc<Formats>,
    initialized: AtomicBool,
}

impl std::fmt::Debug for I18next {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state.read().unwrap();
        f.debug_struct("I18next")
            .field("language", &state.language)
            .field("languages", &state.languages)
            .field("resolved_language", &state.resolved_language)
            .finish_non_exhaustive()
    }
}

/// Reads translation files laid out as `<dir>/<lng>/<ns>.json` into a resources object.
/// `pattern` can also be `"{{lng}}.json"` (one namespace, "translation") or `"{{ns}}/{{lng}}.json"`.
pub fn read_directory(directory: impl AsRef<Path>, pattern: &str) -> std::io::Result<Value> {
    let escaped = regex::escape(pattern)
        .replace(&regex::escape("{{lng}}"), "(?P<lng>[^/]+)")
        .replace(&regex::escape("{{ns}}"), "(?P<ns>[^/]+)");
    let re =
        Regex::new(&format!("^{escaped}$")).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let root = directory.as_ref();
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    let mut out = Map::new();
    for path in files {
        let rel: Vec<String> = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let rel = rel.join("/");
        let Some(caps) = re.captures(&rel) else { continue };
        let lng = caps.name("lng").map_or("", |m| m.as_str()).to_string();
        let ns = caps.name("ns").map_or("translation", |m| m.as_str()).to_string();
        let text = std::fs::read_to_string(&path)?;
        let data: Value = serde_json::from_str(&text)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: {e}", path.display())))?;
        let entry = out.entry(lng).or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(m) = entry {
            m.insert(ns, data);
        }
    }
    Ok(Value::Object(out))
}

impl Default for I18next {
    fn default() -> Self {
        Self::blank(Hooks::default())
    }
}

impl I18next {
    /// A new instance with these options (i18next's `createInstance` and `init`).
    pub fn new(options: Value) -> I18next {
        Self::with_hooks(options, Hooks::default())
    }

    /// A new instance with these options and function options.
    pub fn with_hooks(options: Value, hooks: Hooks) -> I18next {
        let inst = Self::blank(hooks);
        inst.init(options);
        inst
    }

    fn blank(hooks: Hooks) -> I18next {
        let options = defaults();
        let logger = Logger::new(hooks.logger.clone(), false);
        let formats: Arc<Formats> = Arc::default();
        let cfg = Config {
            lu: LanguageUtils::new(options.clone(), logger.clone()),
            interpolator: Interpolator::new(
                &options,
                &logger,
                hooks.escape.clone(),
                hooks.missing_interpolation_handler.clone(),
            ),
            options,
            hooks,
            logger,
            formats: formats.clone(),
        };
        I18next {
            cfg: RwLock::new(Arc::new(cfg)),
            user_options: RwLock::default(),
            store: RwLock::new(Arc::new(RwLock::new(StoreData::new(
                Value::Object(Map::new()),
                vec!["translation".into()],
            )))),
            state: RwLock::default(),
            configured_lngs: RwLock::default(),
            post_processors: RwLock::default(),
            listeners: RwLock::default(),
            next_listener: AtomicU64::new(1),
            formats,
            initialized: AtomicBool::new(false),
        }
    }

    pub(crate) fn config(&self) -> Arc<Config> {
        self.cfg.read().unwrap().clone()
    }

    pub(crate) fn store(&self) -> Arc<RwLock<StoreData>> {
        self.store.read().unwrap().clone()
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx { inst: self, cfg: self.config(), language: self.state.read().unwrap().language.clone() }
    }

    fn rebuild(&self, options: Map<String, Value>, hooks: Hooks) -> Arc<Config> {
        let logger = Logger::new(hooks.logger.clone(), js::truthy_opt(options.get("debug")));
        let cfg = Arc::new(Config {
            lu: LanguageUtils::new(options.clone(), logger.clone()),
            interpolator: Interpolator::new(
                &options,
                &logger,
                hooks.escape.clone(),
                hooks.missing_interpolation_handler.clone(),
            ),
            options,
            hooks,
            logger,
            formats: self.formats.clone(),
        });
        *self.cfg.write().unwrap() = cfg.clone();
        cfg
    }

    /// Merges more options into this instance, as i18next's `init` does. Translations given
    /// as `resources` replace the ones it holds.
    pub fn init(&self, options: Value) -> &Self {
        let mut opts = options::init(&options);
        if !opts.contains_key("defaultNS") && js::present(opts.get("ns")) {
            match opts.get("ns") {
                Some(Value::String(s)) => {
                    let s = s.clone();
                    opts.insert("defaultNS".into(), Value::String(s));
                }
                Some(Value::Array(a)) if !a.iter().any(|n| js::str_eq(Some(n), "translation")) => {
                    let first = a.first().cloned().unwrap_or(Value::Null);
                    opts.insert("defaultNS".into(), first);
                }
                _ => {}
            }
        }
        for k in ["ns", "fallbackLng", "fallbackNS"] {
            if let Some(Value::String(s)) = opts.get(k).filter(|v| !js::str_eq(Some(v), crate::FALLBACK_FN)) {
                let s = s.clone();
                opts.insert(k.into(), json!([s]));
            }
        }
        if let Some(Value::Array(a)) = opts.get_mut("supportedLngs")
            && !a.iter().any(|c| js::str_eq(Some(c), "cimode"))
        {
            a.push(Value::String("cimode".into()));
        }
        let user_options = {
            let mut u = self.user_options.write().unwrap();
            for (k, v) in &opts {
                u.insert(k.clone(), v.clone());
            }
            u.clone()
        };
        let old = self.config();
        let mut merged = old.options.clone();
        for (k, v) in &opts {
            merged.insert(k.clone(), v.clone());
        }
        let mut interp = match defaults().remove("interpolation") {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        for source in [old.options.get("interpolation"), opts.get("interpolation")] {
            if let Some(Value::Object(m)) = source {
                for (k, v) in m {
                    interp.insert(k.clone(), v.clone());
                }
            }
        }
        merged.insert("interpolation".into(), Value::Object(interp));
        if let Some(v) = user_options.get("keySeparator") {
            merged.insert("userDefinedKeySeparator".into(), v.clone());
        }
        if let Some(v) = user_options.get("nsSeparator") {
            merged.insert("userDefinedNsSeparator".into(), v.clone());
        }
        {
            let mut configured = self.configured_lngs.write().unwrap();
            for code in configured_codes(&user_options) {
                if !configured.contains(&code) {
                    configured.push(code);
                }
            }
        }
        let resources = merged.remove("resources").filter(js::truthy).unwrap_or_else(|| Value::Object(Map::new()));
        let ns = js::string_list(merged.get("ns"));
        *self.store.write().unwrap() = Arc::new(RwLock::new(StoreData::new(resources, ns)));
        let hooks = old.hooks.clone();
        let cfg = self.rebuild(merged, hooks);
        if js::truthy_opt(cfg.options.get("fallbackLng")) && !js::truthy_opt(cfg.options.get("lng")) {
            let codes = cfg.lu.fallback_codes(cfg.options.get("fallbackLng"), None, &cfg.hooks);
            if let Some(first) = codes.first().filter(|c| *c != "dev") {
                let mut options = cfg.options.clone();
                options.insert("lng".into(), Value::String(first.clone()));
                self.rebuild(options, cfg.hooks.clone());
            }
        }
        let cfg = self.config();
        if !js::truthy_opt(cfg.options.get("lng")) {
            cfg.logger.warn("init: no lng is defined");
        }
        self.initialized.store(true, Ordering::SeqCst);
        self.change_language_value(cfg.options.get("lng").cloned().unwrap_or(Value::Null));
        self.emit("initialized", &[Value::Object(cfg.options.clone())]);
        self
    }

    /// Replaces the function options.
    pub fn set_hooks(&self, hooks: Hooks) -> &Self {
        let cfg = self.config();
        self.rebuild(cfg.options.clone(), hooks);
        self
    }

    /// The options in effect (as i18next keeps them, without `resources`).
    pub fn options(&self) -> Map<String, Value> {
        self.config().options.clone()
    }

    // -- translating -----------------------------------------------------------------------

    /// Translates a key: the text, or the key itself when nothing is found. Objects and
    /// arrays (with `returnObjects`) come back as JSON.
    pub fn t(&self, key: &str, options: &Value) -> String {
        match self.translate(&[key], options) {
            Ok(Value::String(s)) => s,
            Ok(Value::Null) => String::new(),
            Ok(v @ (Value::Array(_) | Value::Object(_))) => v.to_string(),
            Ok(v) => js::to_js_string(&v),
            Err(e) => {
                self.config().logger.error(&e.to_string());
                key.to_string()
            }
        }
    }

    /// Translates the first key of `keys` that exists, and returns what i18next returns
    /// (text, an object or array with `returnObjects`, or the details object with
    /// `returnDetails`).
    pub fn translate(&self, keys: &[&str], options: &Value) -> Result<Value, NestingError> {
        let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
        let opt = options::translate(options);
        self.translate_opt(&keys, &opt).map(|v| v.unwrap_or(Value::Null))
    }

    pub(crate) fn translate_opt(
        &self,
        keys: &[String],
        opt: &Map<String, Value>,
    ) -> Result<Option<Value>, NestingError> {
        let ctx = self.ctx();
        ctx.run(|c| c.translate(keys, opt, None))
    }

    /// i18next's `t(...args)`: `args[0]` is the key (or a list of keys); then options, or a
    /// default value, a description and options.
    pub fn t_args(&self, args: &[Value]) -> Result<Option<Value>, NestingError> {
        let keys = match args.first() {
            None | Some(Value::Null) => return Ok(Some(Value::String(String::new()))),
            Some(Value::Array(a)) => a.iter().map(|k| js::make_string(Some(k))).collect(),
            Some(k) => vec![js::make_string(Some(k))],
        };
        let opt = options::translate(&Value::Object(overload_options(&args[1.min(args.len())..])));
        self.translate_opt(&keys, &opt)
    }

    /// Whether a key has a translation (with these options).
    pub fn exists(&self, key: &str, options: &Value) -> bool {
        self.exists_keys(&[key], options)
    }

    /// Whether any of these keys has a translation.
    pub fn exists_keys(&self, keys: &[&str], options: &Value) -> bool {
        let mut opt = options::translate(options);
        opt.entry("interpolation").or_insert_with(|| Value::Object(Map::new()));
        let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
        self.ctx().exists(&keys, &opt)
    }

    /// i18next's `exists(key, options)` with a key or a list of keys as a value.
    pub fn exists_value(&self, key: &Value, options: &Value) -> bool {
        let keys: Vec<String> = match key {
            Value::Null => return false,
            Value::Array(a) => a.iter().map(|k| js::make_string(Some(k))).collect(),
            k => vec![js::make_string(Some(k))],
        };
        let mut opt = options::translate(options);
        opt.entry("interpolation").or_insert_with(|| Value::Object(Map::new()));
        self.ctx().exists(&keys, &opt)
    }

    /// i18next's `changeLanguage(lng)` with a code, a list of codes or null.
    pub fn change_language_to(&self, lng: &Value) -> &Self {
        self.change_language_value(lng.clone());
        self
    }

    /// Changes the language (`None` keeps it, as in i18next).
    pub fn change_language(&self, lng: Option<&str>) -> &Self {
        self.change_language_value(lng.map_or(Value::Null, |l| Value::String(l.to_string())));
        self
    }

    /// Changes the language to the best of a list of codes.
    pub fn change_languages(&self, lngs: &[&str]) -> &Self {
        self.change_language_value(Value::from(lngs.to_vec()));
        self
    }

    pub(crate) fn change_language_value(&self, lng: Value) {
        let cfg = self.config();
        let mut lngs = lng;
        let supported = cfg.options.get("supportedLngs");
        if js::present(Some(&lngs)) && !js::present(supported) {
            let list = js::to_list(Some(&lngs));
            let kept: Vec<Value> = list.iter().filter(|c| !self.refused_code(c.as_str(), &cfg)).cloned().collect();
            if kept.len() < list.len() {
                lngs = Value::Array(kept);
            }
        }
        let first: Option<String> = match &lngs {
            Value::String(s) => Some(s.clone()),
            Value::Array(a) => a.first().and_then(|f| f.as_str()).map(str::to_string),
            _ => None,
        };
        let has = self.store().read().unwrap().has_language_some_translations(first.as_deref());
        let mut l = if has {
            first
        } else {
            let codes: Option<Vec<String>> = match &lngs {
                Value::String(s) => Some(vec![s.clone()]),
                Value::Array(a) => Some(a.iter().map(js::to_js_string).collect()),
                _ => None,
            };
            cfg.lu.best_match_from_codes(codes.as_deref(), &cfg.hooks)
        };
        if js::present(supported) && self.refused_code(l.as_deref(), &cfg) {
            l = cfg.lu.best_match_from_codes(Some(&[]), &cfg.hooks);
        }
        let Some(l) = l.filter(|l| !l.is_empty()) else { return };
        let languages = cfg.lu.to_resolve_hierarchy(Some(&l), None, &cfg.hooks);
        {
            let mut state = self.state.write().unwrap();
            state.language = Some(l.clone());
            state.languages = Some(languages);
            state.resolved_language = None;
            self.set_resolved_language(&mut state, &l);
        }
        self.emit("languageChanged", &[Value::String(l.clone())]);
        cfg.logger.log(&format!("languageChanged {l}"));
    }

    fn set_resolved_language(&self, state: &mut LangState, lng: &str) {
        if lng.is_empty() || lng == "cimode" || lng == "dev" {
            return;
        }
        let arc = self.store();
        let store = arc.read().unwrap();
        let Some(languages) = state.languages.as_mut() else { return };
        for l in languages.iter() {
            if l == "cimode" || l == "dev" {
                continue;
            }
            if store.has_language_some_translations(Some(l)) {
                state.resolved_language = Some(l.clone());
                break;
            }
        }
        if state.resolved_language.is_none()
            && !languages.iter().any(|l| l == lng)
            && store.has_language_some_translations(Some(lng))
        {
            state.resolved_language = Some(lng.to_string());
            languages.insert(0, lng.to_string());
        }
    }

    fn refused_code(&self, code: Option<&str>, cfg: &Config) -> bool {
        let Some(code) = code else { return false };
        if utils::is_safe_language_code(code) || self.configured_lngs.read().unwrap().iter().any(|c| c == code) {
            return false;
        }
        let short: String = code.chars().take(64).collect();
        cfg.logger.warn_once(&format!("lng:{code}"), &format!("refused the language code '{short}'"));
        true
    }

    /// The current language.
    pub fn language(&self) -> Option<String> {
        self.state.read().unwrap().language.clone()
    }

    /// The languages looked in, in order.
    pub fn languages(&self) -> Option<Vec<String>> {
        self.state.read().unwrap().languages.clone()
    }

    /// The first of [`languages`](Self::languages) that has translations.
    pub fn resolved_language(&self) -> Option<String> {
        self.state.read().unwrap().resolved_language.clone()
    }

    /// A translate function bound to a language, namespace and/or key prefix.
    pub fn get_fixed_t(&self, lng: Option<&str>, ns: Option<&str>, key_prefix: Option<&str>) -> FixedT<'_> {
        FixedT {
            inst: self,
            lng: lng.map_or(Value::Null, |l| Value::String(l.into())),
            ns: ns.map_or(Value::Null, |n| Value::String(n.into())),
            key_prefix: key_prefix.map_or(Value::Null, |p| Value::String(p.into())),
        }
    }

    /// [`get_fixed_t`](Self::get_fixed_t) with i18next's argument values: `lng` may be a
    /// list of languages, `ns` a list of namespaces.
    pub fn get_fixed_t_value(&self, lng: Value, ns: Value, key_prefix: Value) -> FixedT<'_> {
        FixedT { inst: self, lng, ns, key_prefix }
    }

    // -- resources -------------------------------------------------------------------------

    fn key_separator(&self, options: Option<&Map<String, Value>>) -> Option<String> {
        match options {
            Some(o) if o.contains_key("keySeparator") => store::separator(o.get("keySeparator")),
            _ => store::separator(self.config().options.get("keySeparator")),
        }
    }

    /// Sets one translation.
    pub fn add_resource(&self, lng: &str, ns: &str, key: &str, value: Value) -> &Self {
        self.add_resource_with(lng, ns, key, value, &Value::Null)
    }

    /// Sets one translation; `options` may set `keySeparator` and `silent`.
    pub fn add_resource_with(&self, lng: &str, ns: &str, key: &str, value: Value, options: &Value) -> &Self {
        let opts = options::init(options);
        let sep = self.key_separator(Some(&opts));
        self.store().write().unwrap().add_resource(lng, ns, key, value.clone(), sep.as_deref());
        if !js::truthy_opt(opts.get("silent")) {
            self.emit("added", &[lng.into(), ns.into(), key.into(), value]);
        }
        self
    }

    /// Sets several translations (keys may be paths like "a.b").
    pub fn add_resources(&self, lng: &str, ns: &str, resources: &Value) -> &Self {
        let sep = self.key_separator(None);
        self.store().write().unwrap().add_resources(lng, ns, resources, sep.as_deref());
        self.emit("added", &[lng.into(), ns.into(), resources.clone()]);
        self
    }

    /// Adds a namespace's translations; `deep` merges into what is there, `overwrite`
    /// replaces values when merging.
    pub fn add_resource_bundle(&self, lng: &str, ns: &str, resources: &Value, deep: bool, overwrite: bool) -> &Self {
        self.store().write().unwrap().add_resource_bundle(lng, ns, resources, deep, overwrite);
        self.emit("added", &[lng.into(), ns.into(), resources.clone()]);
        self
    }

    /// Removes a namespace's translations for a language.
    pub fn remove_resource_bundle(&self, lng: &str, ns: &str) -> &Self {
        self.store().write().unwrap().remove_resource_bundle(lng, ns);
        self.emit("removed", &[lng.into(), ns.into()]);
        self
    }

    /// One translation as stored (`None` when there is none).
    pub fn get_resource(&self, lng: &str, ns: &str, key: &str) -> Option<Value> {
        self.get_resource_with(lng, ns, key, &Value::Null)
    }

    /// [`get_resource`](Self::get_resource) with `keySeparator` / `ignoreJSONStructure` options.
    pub fn get_resource_with(&self, lng: &str, ns: &str, key: &str, options: &Value) -> Option<Value> {
        let opts = options::init(options);
        let sep = self.key_separator(Some(&opts));
        let ignore = match opts.get("ignoreJSONStructure") {
            Some(v) => js::truthy(v),
            None => self.config().options.get("ignoreJSONStructure").is_none_or(js::truthy),
        };
        self.store().read().unwrap().get_resource(lng, ns, Some(key), sep.as_deref(), ignore)
    }

    /// Whether there are translations for this language and namespace.
    pub fn has_resource_bundle(&self, lng: &str, ns: &str) -> bool {
        self.store().read().unwrap().get_resource(lng, ns, None, None, true).is_some()
    }

    /// A namespace's translations for a language (the default namespace when `ns` is `None`).
    pub fn get_resource_bundle(&self, lng: &str, ns: Option<&str>) -> Option<Value> {
        let ns = match ns {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => js::string_list(self.config().options.get("defaultNS")).into_iter().next().unwrap_or_default(),
        };
        self.store().read().unwrap().get_resource(lng, &ns, None, None, true)
    }

    /// All namespaces of a language: `{ns: {...}}`.
    pub fn get_data_by_language(&self, lng: &str) -> Option<Value> {
        js::get(&self.store().read().unwrap().data, lng).cloned()
    }

    /// All translations: `{lng: {ns: {...}}}`.
    pub fn store_data(&self) -> Value {
        self.store().read().unwrap().data.clone()
    }

    /// Adds bundles from files laid out as `<dir>/<lng>/<ns>.json` (or another
    /// [`read_directory`] pattern).
    pub fn load_directory(&self, directory: impl AsRef<Path>, pattern: &str) -> std::io::Result<&Self> {
        if let Value::Object(lngs) = read_directory(directory, pattern)? {
            for (lng, namespaces) in lngs {
                if let Value::Object(nss) = namespaces {
                    for (ns, data) in nss {
                        self.add_resource_bundle(&lng, &ns, &data, true, true);
                    }
                }
            }
        }
        Ok(self)
    }

    /// Adds namespaces to the ones keys are split on (`ns:key`).
    pub fn load_namespaces(&self, ns: &[&str]) -> &Self {
        let arc = self.store();
        let mut store = arc.write().unwrap();
        for n in ns {
            store.add_namespace(n);
        }
        self
    }

    /// Changes the namespace used for keys without one.
    pub fn set_default_namespace(&self, ns: &str) -> &Self {
        let cfg = self.config();
        let mut options = cfg.options.clone();
        options.insert("defaultNS".into(), Value::String(ns.into()));
        self.rebuild(options, cfg.hooks.clone());
        self
    }

    pub(crate) fn has_loaded_namespace(&self) -> bool {
        self.initialized.load(Ordering::SeqCst)
            && self.state.read().unwrap().languages.as_ref().is_some_and(|l| !l.is_empty())
    }

    /// "rtl" or "ltr" for a language (the current one by default).
    pub fn dir(&self, lng: Option<&str>) -> &'static str {
        let state = self.state.read().unwrap().clone();
        let lng = match lng.filter(|l| !l.is_empty()) {
            Some(l) => Some(l.to_string()),
            None => state
                .resolved_language
                .clone()
                .or_else(|| state.languages.as_ref().and_then(|l| l.first().cloned()))
                .or(state.language.clone()),
        };
        let Some(lng) = lng.filter(|l| !l.is_empty()) else { return "ltr" };
        let down = lng.to_lowercase();
        if down.find("-latn").is_some_and(|i| i > 1) {
            return "ltr";
        }
        let part = self.config().lu.language_part_from_code(&lng).to_lowercase();
        if RTL_LANGUAGES.contains(&part.as_str()) || down.find("-arab").is_some_and(|i| i > 1) { "rtl" } else { "ltr" }
    }

    // -- formats, post-processors and events ---------------------------------------------

    /// Registers a format for `"{{value, name}}"`: `f(value, lng, options)`.
    pub fn add_formatter(
        &self,
        name: &str,
        f: impl Fn(&Value, Option<&str>, &Map<String, Value>) -> Value + Send + Sync + 'static,
    ) -> &Self {
        let f: FormatFn = Arc::new(f);
        self.formats.add(name, f);
        self
    }

    /// Registers a cached format: `factory(lng, options)` returns the formatter for one
    /// value, made once per language and options.
    pub fn add_cached_formatter(&self, name: &str, factory: FactoryFn) -> &Self {
        self.formats.add_cached(name, factory);
        self
    }

    /// Registers a post-processor used with `postProcess: "name"`.
    pub fn add_post_processor(
        &self,
        name: &str,
        f: impl Fn(&Value, &[String], &Map<String, Value>) -> Option<Value> + Send + Sync + 'static,
    ) -> &Self {
        self.post_processors.write().unwrap().insert(name.to_string(), Arc::new(f));
        self
    }

    pub(crate) fn post_processor(&self, name: &str) -> Option<PostProcessFn> {
        self.post_processors.read().unwrap().get(name).cloned()
    }

    /// Listens to events ("languageChanged", "missingKey", "added", "removed",
    /// "initialized"; "*" for all). Several events can be given separated by spaces.
    pub fn on(&self, events: &str, f: impl Fn(&str, &[Value]) + Send + Sync + 'static) -> ListenerId {
        let id = ListenerId(self.next_listener.fetch_add(1, Ordering::SeqCst));
        let f: ListenerFn = Arc::new(f);
        let mut listeners = self.listeners.write().unwrap();
        for event in events.split(' ').filter(|e| !e.is_empty()) {
            listeners.push((id, event.to_string(), f.clone()));
        }
        id
    }

    /// Removes a listener added with [`on`](Self::on).
    pub fn off(&self, id: ListenerId) -> &Self {
        self.listeners.write().unwrap().retain(|(i, _, _)| *i != id);
        self
    }

    pub(crate) fn emit(&self, event: &str, args: &[Value]) {
        let listeners: Vec<ListenerFn> = self
            .listeners
            .read()
            .unwrap()
            .iter()
            .filter(|(_, e, _)| e == event || e == "*")
            .map(|(_, _, f)| f.clone())
            .collect();
        for f in listeners {
            f(event, args);
        }
    }

    /// A new instance with these options and the same translations. The translations are
    /// shared (adding to one adds to both) unless `forkResourceStore` is true, which copies
    /// them. Formats, post-processors and hooks are copied over.
    pub fn clone_instance(&self, options: Value) -> I18next {
        let mut opts = options::init(&options);
        let fork = [opts.remove("forkResourceStore"), opts.remove("fork_resource_store")]
            .iter()
            .any(|v| js::truthy_opt(v.as_ref()));
        let cfg = self.config();
        let clone = Self::blank(cfg.hooks.clone());
        let mut base = self.user_options.read().unwrap().clone();
        base.remove("resources");
        for (k, v) in &opts {
            base.insert(k.clone(), v.clone());
        }
        base.insert("resources".into(), Value::Object(Map::new()));
        let lng = opts.get("lng").cloned();
        clone.init(Value::Object(base));
        let data = if fork { Arc::new(RwLock::new(self.store().read().unwrap().clone())) } else { self.store() };
        *clone.store.write().unwrap() = data;
        for (k, v) in self.post_processors.read().unwrap().iter() {
            clone.post_processors.write().unwrap().insert(k.clone(), v.clone());
        }
        for (k, v) in self.formats.map.read().unwrap().iter() {
            clone.formats.map.write().unwrap().insert(k.clone(), v.clone());
        }
        let lng = match lng {
            Some(l) if js::truthy(&l) => l,
            _ => self.language().map_or(Value::Null, Value::String),
        };
        clone.change_language_value(lng);
        clone
    }
}

fn configured_codes(opts: &Map<String, Value>) -> Vec<String> {
    let mut codes: Vec<Value> = js::to_list(opts.get("supportedLngs").filter(|v| js::truthy(v)));
    codes.extend(js::to_list(opts.get("preload").filter(|v| js::truthy(v))));
    if let Some(Value::Object(r)) = opts.get("resources") {
        codes.extend(r.keys().map(|k| Value::String(k.clone())));
    }
    match opts.get("fallbackLng") {
        Some(fb @ (Value::String(_) | Value::Array(_))) => codes.extend(js::to_list(Some(fb))),
        Some(Value::Object(m)) => {
            for (code, list) in m {
                if code != "default" {
                    codes.push(Value::String(code.clone()));
                }
                codes.extend(js::to_list(Some(list)));
            }
        }
        _ => {}
    }
    codes.iter().map(js::to_js_string).collect()
}

/// i18next's overloadTranslationOptionHandler, as the Python port reads it.
fn overload_options(rest: &[Value]) -> Map<String, Value> {
    let Some(first) = rest.first() else { return Map::new() };
    match first {
        Value::Object(m) => m.clone(),
        Value::Null => rest.iter().skip(1).find_map(|r| r.as_object().cloned()).unwrap_or_default(),
        other => {
            let mut ret = Map::new();
            ret.insert("defaultValue".into(), Value::String(js::to_js_string(other)));
            if let Some(Value::String(d)) = rest.get(1) {
                ret.insert("tDescription".into(), Value::String(d.clone()));
            }
            if let Some(extra) = rest.iter().skip(1).find_map(|r| r.as_object()) {
                for (k, v) in extra {
                    ret.insert(k.clone(), v.clone());
                }
            }
            ret
        }
    }
}

/// What [`I18next::get_fixed_t`] returns.
pub struct FixedT<'a> {
    inst: &'a I18next,
    lng: Value,
    ns: Value,
    key_prefix: Value,
}

impl FixedT<'_> {
    /// Translates like [`I18next::t`].
    pub fn t(&self, key: &str, options: &Value) -> String {
        match self.translate(&[key], options) {
            Ok(Value::String(s)) => s,
            Ok(Value::Null) => String::new(),
            Ok(v @ (Value::Array(_) | Value::Object(_))) => v.to_string(),
            Ok(v) => js::to_js_string(&v),
            Err(_) => key.to_string(),
        }
    }

    /// Translates like [`I18next::translate`].
    pub fn translate(&self, keys: &[&str], options: &Value) -> Result<Value, NestingError> {
        let keys: Vec<Value> = keys.iter().map(|k| Value::String(k.to_string())).collect();
        let key = if keys.len() == 1 { keys[0].clone() } else { Value::Array(keys) };
        self.call(&[key, options.clone()]).map(|v| v.unwrap_or(Value::Null))
    }

    /// The fixed `t(...args)` with i18next's arguments.
    pub fn call(&self, args: &[Value]) -> Result<Option<Value>, NestingError> {
        let key = args.first().cloned().unwrap_or(Value::Null);
        let mut opt = options::translate(&Value::Object(overload_options(&args[1.min(args.len())..])));
        let (lng, lngs) = match &self.lng {
            Value::String(_) => (self.lng.clone(), Value::Null),
            other => (Value::Null, other.clone()),
        };
        if !js::truthy_opt(opt.get("lng")) {
            opt.insert("lng".into(), lng);
        }
        if !js::truthy_opt(opt.get("lngs")) {
            opt.insert("lngs".into(), lngs);
        }
        if !js::truthy_opt(opt.get("ns")) {
            opt.insert("ns".into(), self.ns.clone());
        }
        if !js::str_eq(opt.get("keyPrefix"), "") {
            let p = js::first_truthy(&[opt.get("keyPrefix"), Some(&self.key_prefix)])
                .cloned()
                .unwrap_or(self.key_prefix.clone());
            opt.insert("keyPrefix".into(), p);
        }
        let prefix = opt.get("keyPrefix").cloned().unwrap_or(Value::Null);
        let cfg = self.inst.config();
        let sep = cfg.options.get("keySeparator").filter(|v| js::truthy(v)).map_or(".".to_string(), js::to_js_string);
        let keys: Vec<String> = match (&key, js::truthy(&prefix)) {
            (Value::Array(a), true) => {
                a.iter().map(|k| format!("{}{sep}{}", js::to_js_string(&prefix), js::make_string(Some(k)))).collect()
            }
            (Value::Array(a), false) => a.iter().map(|k| js::make_string(Some(k))).collect(),
            (Value::Null, _) => return Ok(Some(Value::String(String::new()))),
            (k, true) => vec![format!("{}{sep}{}", js::to_js_string(&prefix), js::to_js_string(k))],
            (k, false) => vec![js::to_js_string(k)],
        };
        let opt = options::translate(&Value::Object(opt));
        self.inst.translate_opt(&keys, &opt)
    }
}
