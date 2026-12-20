//! Holds the translations: data[lng][ns] = nested object of strings.

use serde_json::{Map, Value};

use crate::js;
use crate::utils;

#[derive(Clone, Default)]
pub(crate) struct StoreData {
    pub data: Value,
    pub ns: Vec<String>,
}

/// A key separator as an option value: `false` (or "") means keys are not split.
pub(crate) fn separator(v: Option<&Value>) -> Option<String> {
    match v {
        Some(v) if js::truthy(v) => Some(js::to_js_string(v)),
        _ => None,
    }
}

impl StoreData {
    pub fn new(data: Value, ns: Vec<String>) -> StoreData {
        let data = if data.is_object() { data } else { Value::Object(Map::new()) };
        StoreData { data, ns }
    }

    pub fn add_namespace(&mut self, ns: &str) {
        if !self.ns.iter().any(|n| n == ns) {
            self.ns.push(ns.to_string());
        }
    }

    pub fn get_resource(
        &self,
        lng: &str,
        ns: &str,
        key: Option<&str>,
        key_sep: Option<&str>,
        ignore_json: bool,
    ) -> Option<Value> {
        let mut path = vec![lng.to_string(), ns.to_string()];
        let key = key.filter(|k| !k.is_empty());
        if let Some(k) = key {
            match key_sep {
                Some(sep) => path.extend(k.split(sep).map(str::to_string)),
                None => path.push(k.to_string()),
            }
        }
        let result = utils::get_path(&self.data, &path);
        let Some(k) = key else { return result };
        if matches!(result, Some(ref v) if !v.is_null()) || !ignore_json {
            return result;
        }
        let bundle = js::get(&self.data, lng).and_then(|l| js::get(l, ns));
        utils::deep_find(bundle, k, key_sep)
    }

    pub fn add_resource(&mut self, lng: &str, ns: &str, key: &str, value: Value, key_sep: Option<&str>) {
        let mut path = vec![lng.to_string(), ns.to_string()];
        if !key.is_empty() {
            match key_sep {
                Some(sep) => path.extend(key.split(sep).map(str::to_string)),
                None => path.push(key.to_string()),
            }
        }
        self.add_namespace(ns);
        utils::set_path(&mut self.data, &path, value);
    }

    pub fn add_resources(&mut self, lng: &str, ns: &str, resources: &Value, key_sep: Option<&str>) {
        if let Value::Object(m) = resources {
            for (k, v) in m {
                if k == "__proto__" || k == "constructor" {
                    continue;
                }
                self.add_resource(lng, ns, k, v.clone(), key_sep);
            }
        }
    }

    pub fn add_resource_bundle(&mut self, lng: &str, ns: &str, resources: &Value, deep: bool, overwrite: bool) {
        let path = vec![lng.to_string(), ns.to_string()];
        self.add_namespace(ns);
        let mut pack = match utils::get_path(&self.data, &path) {
            Some(p) if js::truthy(&p) => p,
            _ => Value::Object(Map::new()),
        };
        let resources = if resources.is_null() { Value::Object(Map::new()) } else { resources.clone() };
        if deep {
            utils::deep_extend(&mut pack, &resources, overwrite);
        } else if let (Value::Object(p), Value::Object(r)) = (&mut pack, &resources) {
            for (k, v) in r {
                p.insert(k.clone(), v.clone());
            }
        }
        utils::set_path(&mut self.data, &path, pack);
    }

    pub fn remove_resource_bundle(&mut self, lng: &str, ns: &str) {
        if let Some(Value::Object(l)) = js::get_mut(&mut self.data, lng) {
            l.remove(ns);
        }
        self.ns.retain(|n| n != ns);
    }

    pub fn has_language_some_translations(&self, lng: Option<&str>) -> bool {
        let Some(lng) = lng.filter(|l| !l.is_empty()) else { return false };
        match js::get(&self.data, lng) {
            Some(Value::Object(m)) => m.values().any(|b| {
                js::truthy(b)
                    && !matches!(b, Value::Object(o) if o.is_empty())
                    && !matches!(b, Value::Array(a) if a.is_empty())
                    && !matches!(b, Value::String(s) if s.is_empty())
            }),
            _ => false,
        }
    }
}
