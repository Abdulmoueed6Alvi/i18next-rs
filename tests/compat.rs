//! Runs the same scenarios through i18next 27.2.15 (Node) and through this crate, and
//! expects the same answer for every call.
//!
//! Needs Node and `npm ci` in tests/js. I18NEXT_SEEDS (default "1,2,3") and I18NEXT_CASES
//! (default 300) set the random scenarios.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use i18next::{Hooks, I18next};
use serde_json::{Map, Value, json};

fn js_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/js")
}

fn node_available() -> bool {
    js_dir().join("node_modules/i18next").is_dir() && Command::new("node").arg("--version").output().is_ok()
}

fn node(args: &[&str]) -> Vec<Value> {
    let out = Command::new("node").arg(js_dir().join("compat.mjs")).args(args).output().expect("node runs");
    assert!(out.status.success(), "compat.mjs failed: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("compat.mjs prints JSON")
}

/// `String(v)` in JavaScript for the values the scenarios use.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Number(n) => js_number(n.as_f64().unwrap_or(f64::NAN)),
        Value::Array(a) => {
            a.iter().map(|x| if x.is_null() { String::new() } else { js_string(x) }).collect::<Vec<_>>().join(",")
        }
        Value::Object(_) => "[object Object]".into(),
        Value::Bool(b) => b.to_string(),
    }
}

fn js_number(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f == f.trunc() && f.abs() < 1e21 {
        return format!("{}", f as i64);
    }
    let v: Value = serde_json::from_str(&format!("{f}")).unwrap_or(Value::Null);
    match v {
        Value::Number(n) => n.to_string(),
        _ => format!("{f}"),
    }
}

/// `JSON.stringify` for flat data (numbers in JavaScript form).
fn js_json(v: &Value) -> String {
    match v {
        Value::Number(n) => js_number(n.as_f64().unwrap_or(f64::NAN)),
        Value::Array(a) => format!("[{}]", a.iter().map(js_json).collect::<Vec<_>>().join(",")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter().map(|(k, x)| format!("{}:{}", Value::String(k.clone()), js_json(x))).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

const IGNORED_OPT_KEYS: &[&str] = &[
    "interpolationkey",
    "lng",
    "lngs",
    "ns",
    "count",
    "context",
    "replace",
    "defaultValue",
    "formatParams",
    "interpolation",
    "returnObjects",
    "joinArrays",
    "keyPrefix",
    "nsSeparator",
    "keySeparator",
    "ordinal",
];

fn to_fixed(v: &Value, digits: usize) -> String {
    let num = match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => s.trim().parse().unwrap_or(if s.trim().is_empty() { 0.0 } else { f64::NAN }),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Null => 0.0,
        _ => f64::NAN,
    };
    if num.is_nan() { "NaN".into() } else { format!("{num:.digits$}") }
}

fn build(init: &Value, log: Arc<Mutex<Vec<Value>>>) -> I18next {
    let mut opts = init.as_object().cloned().unwrap_or_default();
    let mut hooks = Hooks::default();
    if opts.get("missingKeyHandler") == Some(&json!("$record")) {
        opts.remove("missingKeyHandler");
        hooks.missing_key_handler = Some(Arc::new(move |lngs, ns, key, fallback, update, _o| {
            let lngs: Vec<Value> = lngs.iter().map(|l| l.clone().map_or(Value::Null, Value::String)).collect();
            log.lock().unwrap().push(json!([lngs, ns, key, fallback, update]));
        }));
    }
    if opts.get("parseMissingKeyHandler") == Some(&json!("$parse")) {
        opts.remove("parseMissingKeyHandler");
        hooks.parse_missing_key_handler = Some(Arc::new(|key, dv, _o| {
            Value::String(format!("PARSED:{key}:{}", dv.map_or("undefined".to_string(), js_string)))
        }));
    }
    if opts.get("missingInterpolationHandler") == Some(&json!("$mih")) {
        opts.remove("missingInterpolationHandler");
        hooks.missing_interpolation_handler = Some(Arc::new(|_s, m, _o| Value::String(format!("MISSING({})", m[1]))));
    }
    if opts.get("returnedObjectHandler") == Some(&json!("$roh")) {
        opts.remove("returnedObjectHandler");
        hooks.returned_object_handler = Some(Arc::new(|key, value, _o| {
            let n = match value {
                Value::Object(m) => m.len(),
                Value::Array(a) => a.len(),
                _ => 0,
            };
            Value::String(format!("OBJECT:{key}:{n}"))
        }));
    }
    if let Some(Value::Object(interp)) = opts.get_mut("interpolation")
        && interp.get("escape") == Some(&json!("$upper"))
    {
        interp.remove("escape");
        hooks.escape = Some(Arc::new(|s| Value::String(js_string(s).to_uppercase())));
    }
    let inst = I18next::with_hooks(Value::Object(opts), hooks);
    inst.add_post_processor("reverse", |v, _, _| match v {
        Value::String(s) => Some(Value::String(s.chars().rev().collect())),
        other => Some(other.clone()),
    });
    inst.add_post_processor("bracket", |v, _, _| {
        Some(Value::String(format!("[{}]", if v.is_null() { String::new() } else { js_string(v) })))
    });
    inst.add_formatter("uppercase", |v, _, _| Value::String(js_string(v).to_uppercase()));
    inst.add_formatter("wrap", |v, _, o| {
        let side = |k: &str, d: &str| o.get(k).filter(|x| !x.is_null()).map_or(d.to_string(), js_string);
        Value::String(format!("{}{}{}", side("left", "("), js_string(v), side("right", ")")))
    });
    inst.add_formatter("lng", |v, l, _| Value::String(format!("{}@{}", js_string(v), l.unwrap_or("undefined"))));
    inst.add_formatter("fixed", |v, _, o| {
        let digits = o.get("digits").and_then(Value::as_f64).unwrap_or(2.0) as usize;
        Value::String(to_fixed(v, digits))
    });
    inst.add_formatter("opt", |v, _, o| {
        let mut pairs: Vec<(&String, &Value)> = o
            .iter()
            .filter(|(k, x)| !IGNORED_OPT_KEYS.contains(&k.as_str()) && !x.is_object() && !x.is_array() && !x.is_null())
            .collect();
        pairs.sort_by(|a, b| a.0.cmp(b.0));
        let list: Vec<Value> = pairs.into_iter().map(|(k, x)| json!([k, x])).collect();
        Value::String(format!("{}|{}", js_string(v), js_json(&Value::Array(list))))
    });
    inst
}

const UNDEF: &str = "$undefined";

fn undef() -> Value {
    json!({ UNDEF: true })
}

fn arg_str(args: &[Value], i: usize) -> Option<String> {
    match args.get(i) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn call(inst: &I18next, log: &Arc<Mutex<Vec<Value>>>, method: &str, args: &[Value]) -> Result<Value, ()> {
    let none = Value::Null;
    Ok(match method {
        "t" => inst.t_args(args).map_err(|_| ())?.unwrap_or_else(undef),
        "exists" => Value::Bool(inst.exists_value(args.first().unwrap_or(&none), args.get(1).unwrap_or(&none))),
        "changeLanguage" => {
            inst.change_language_to(args.first().unwrap_or(&none));
            Value::Null
        }
        "fixedT" => {
            let fixed = args.first().and_then(Value::as_array).cloned().unwrap_or_default();
            let get = |i: usize| fixed.get(i).cloned().unwrap_or(Value::Null);
            let f = inst.get_fixed_t_value(get(0), get(1), get(2));
            f.call(&args[1..]).map_err(|_| ())?.unwrap_or_else(undef)
        }
        "dir" => Value::String(inst.dir(args.first().and_then(Value::as_str)).into()),
        "state" => json!({
            "language": inst.language(),
            "languages": inst.languages(),
            "resolvedLanguage": inst.resolved_language()
        }),
        "missing" => Value::Array(std::mem::take(&mut *log.lock().unwrap())),
        "getResource" => {
            let (Some(l), Some(n)) = (arg_str(args, 0), arg_str(args, 1)) else { return Err(()) };
            let key = args.get(2).map(|k| if k.is_null() { String::new() } else { js_string(k) }).unwrap_or_default();
            inst.get_resource_with(&l, &n, &key, args.get(3).unwrap_or(&none)).unwrap_or_else(undef)
        }
        "addResourceBundle" => {
            let (Some(l), Some(n)) = (arg_str(args, 0), arg_str(args, 1)) else { return Err(()) };
            let flag = |i: usize| args.get(i).is_some_and(|v| v.as_bool().unwrap_or(!v.is_null()));
            inst.add_resource_bundle(&l, &n, args.get(2).unwrap_or(&none), flag(3), flag(4));
            Value::Null
        }
        "addResource" => {
            let (Some(l), Some(n), Some(k)) = (arg_str(args, 0), arg_str(args, 1), arg_str(args, 2)) else {
                return Err(());
            };
            inst.add_resource_with(
                &l,
                &n,
                &k,
                args.get(3).cloned().unwrap_or(Value::Null),
                args.get(4).unwrap_or(&none),
            );
            Value::Null
        }
        "store" => inst.store_data(),
        _ => panic!("unknown call {method}"),
    })
}

fn run_case(case: &Value) -> Vec<Value> {
    let log = Arc::new(Mutex::new(Vec::new()));
    let inst = build(&case["init"], log.clone());
    let mut out = Vec::new();
    for c in case["calls"].as_array().unwrap() {
        let c = c.as_array().unwrap();
        let method = c[0].as_str().unwrap();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| call(&inst, &log, method, &c[1..])));
        out.push(match r {
            Ok(Ok(v)) => v,
            _ => json!({ "$error": true }),
        });
    }
    out
}

fn is_undef(v: &Value) -> bool {
    v.is_null() || v == &undef()
}

/// Values compare like JSON: 2 == 2.0. Inside objects, undefined (from JS) and null match.
fn same(a: &Value, b: &Value, nested: bool) -> bool {
    if nested && is_undef(a) && is_undef(b) {
        return true;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let mut kx: Vec<&String> = x.keys().collect();
            let mut ky: Vec<&String> = y.keys().collect();
            kx.sort();
            ky.sort();
            kx == ky && x.iter().all(|(k, v)| same(v, &y[k], true))
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q, nested)),
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

fn compare(cases: &[Value]) -> (usize, Vec<String>) {
    let mut calls = 0;
    let mut failures = Vec::new();
    for case in cases {
        let mine = run_case(case);
        for (i, want) in case["results"].as_array().unwrap().iter().enumerate() {
            calls += 1;
            if !same(want, &mine[i], false) {
                let mut init = case["init"].as_object().cloned().unwrap_or_default();
                init.remove("resources");
                failures.push(format!(
                    "{}: {}\ninit: {}\ni18next: {}\nrust:    {}",
                    case.get("name").and_then(Value::as_str).unwrap_or("random case"),
                    case["calls"][i],
                    Value::Object(init),
                    want,
                    mine[i]
                ));
            }
        }
    }
    (calls, failures)
}

fn report(calls: usize, failures: &[String]) {
    if !failures.is_empty() {
        let shown: Vec<&String> = failures.iter().take(5).collect();
        panic!(
            "{} of {calls} calls differ from i18next:\n\n{}",
            failures.len(),
            shown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n\n")
        );
    }
}

#[test]
fn hand_written_scenarios() {
    if !node_available() {
        eprintln!("skipped: run `npm ci` in tests/js (needs Node)");
        return;
    }
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenarios.json");
    let cases = node(&[path.to_str().unwrap()]);
    let (calls, failures) = compare(&cases);
    report(calls, &failures);
    assert!(calls > 200);
}

#[test]
fn random_scenarios() {
    if !node_available() {
        eprintln!("skipped: run `npm ci` in tests/js (needs Node)");
        return;
    }
    let seeds = std::env::var("I18NEXT_SEEDS").unwrap_or_else(|_| "1,2,3".into());
    let count = std::env::var("I18NEXT_CASES").unwrap_or_else(|_| "300".into());
    let mut total = 0;
    let mut failures = Vec::new();
    for seed in seeds.split(',') {
        let cases = node(&["--random", seed.trim(), &count]);
        let (calls, f) = compare(&cases);
        total += calls;
        failures.extend(f);
    }
    eprintln!("{total} random calls compared");
    report(total, &failures);
}

#[allow(dead_code)]
fn _unused(_: Map<String, Value>) {}
