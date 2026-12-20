//! Turns snake_case option names into the camelCase keys i18next uses.

use serde_json::{Map, Value};

const INIT_KEYS: &[&str] = &[
    "lng",
    "fallbackLng",
    "fallbackNS",
    "defaultNS",
    "ns",
    "supportedLngs",
    "nonExplicitSupportedLngs",
    "load",
    "preload",
    "lowerCaseLng",
    "cleanCode",
    "keySeparator",
    "nsSeparator",
    "pluralSeparator",
    "contextSeparator",
    "saveMissing",
    "updateMissing",
    "saveMissingTo",
    "saveMissingPlurals",
    "postProcess",
    "postProcessPassResolved",
    "returnNull",
    "returnEmptyString",
    "returnObjects",
    "returnDetails",
    "joinArrays",
    "appendNamespaceToMissingKey",
    "appendNamespaceToCIMode",
    "ignoreJSONStructure",
    "missingKeyNoValueFallbackToKey",
    "interpolation",
    "resources",
    "debug",
    "partialBundledLanguages",
];

const T_KEYS: &[&str] = &[
    "defaultValue",
    "count",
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
    "skipInterpolation",
    "ordinal",
    "keyPrefix",
    "nest",
    "applyPostProcessor",
    "appendNamespaceToCIMode",
    "missingKeyNoValueFallbackToKey",
    "ignoreJSONStructure",
    "formatParams",
    "tDescription",
];

const INTERPOLATION_KEYS: &[&str] = &[
    "escapeValue",
    "useRawValueToEscape",
    "prefix",
    "suffix",
    "formatSeparator",
    "unescapePrefix",
    "unescapeSuffix",
    "nestingPrefix",
    "nestingSuffix",
    "nestingOptionsSeparator",
    "maxReplaces",
    "skipOnVariables",
    "alwaysFormat",
    "defaultVariables",
];

/// `fallbackLng` -> `fallback_lng`, `ignoreJSONStructure` -> `ignore_json_structure`.
pub fn underscore(name: &str) -> String {
    let name = name.replace("JSON", "Json").replace("CIMode", "Cimode").replace("NS", "Ns");
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn lookup(keys: &'static [&'static str], name: &str) -> Option<&'static str> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    type Names = HashMap<String, &'static str>;
    static TABLES: OnceLock<[Names; 3]> = OnceLock::new();
    let tables = TABLES.get_or_init(|| {
        let table = |keys: &'static [&'static str]| -> Names {
            keys.iter().flat_map(|k| [(k.to_string(), *k), (underscore(k), *k)]).collect()
        };
        [table(INIT_KEYS), table(T_KEYS), table(INTERPOLATION_KEYS)]
    });
    let i = if std::ptr::eq(keys, INIT_KEYS) {
        0
    } else if std::ptr::eq(keys, T_KEYS) {
        1
    } else {
        2
    };
    tables[i].get(name).copied()
}

pub fn init(options: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    if let Value::Object(m) = options {
        for (k, v) in m {
            let key = lookup(INIT_KEYS, k).map(str::to_string).unwrap_or_else(|| k.clone());
            let v = if key == "interpolation" { interpolation(v) } else { v.clone() };
            out.insert(key, v);
        }
    }
    out
}

pub fn interpolation(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| {
                    (lookup(INTERPOLATION_KEYS, k).map(str::to_string).unwrap_or_else(|| k.clone()), v.clone())
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// t() options: known names may be snake_case; everything else is interpolation data and
/// keeps its name. `default_value_one` -> `defaultValue_one`.
pub fn translate(options: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    if let Value::Object(m) = options {
        for (k, v) in m {
            let key = if let Some(known) = lookup(T_KEYS, k) {
                known.to_string()
            } else if let Some(rest) = k.strip_prefix("default_value") {
                format!("defaultValue{rest}")
            } else {
                k.clone()
            };
            let v = if key == "interpolation" { interpolation(v) } else { v.clone() };
            out.insert(key, v);
        }
    }
    out
}
