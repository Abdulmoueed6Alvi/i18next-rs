use std::sync::{Arc, Mutex};

use i18next::{Hooks, I18next, read_directory};
use serde_json::{Value, json};

fn resources() -> Value {
    json!({
        "en": {
            "translation": {
                "welcome": "Welcome, {{name}}!",
                "inbox": {
                    "title": "Inbox",
                    "count_one": "{{count}} message",
                    "count_other": "{{count}} messages",
                    "count_zero": "No messages"
                },
                "greeting": "Hi $t(user.name)",
                "user": { "name": "{{first}} {{last}}" },
                "role_admin": "Administrator",
                "role": "Member",
                "price": "Total: {{amount, money}}",
                "price_cached": "Total: {{amount, money2(currency: EUR)}}",
                "tags": ["rust", "serde"],
                "nested_html": "<b>{{- html}}</b>"
            },
            "mail": { "subject": "Hello from {{app}}" }
        },
        "de": {
            "translation": {
                "welcome": "Willkommen, {{name}}!",
                "inbox": { "count_one": "{{count}} Nachricht", "count_other": "{{count}} Nachrichten" }
            }
        },
        "ru": {
            "translation": {
                "inbox": {
                    "count_one": "{{count}} сообщение",
                    "count_few": "{{count}} сообщения",
                    "count_many": "{{count}} сообщений",
                    "count_other": "{{count}} сообщения"
                }
            }
        }
    })
}

fn i18n() -> I18next {
    I18next::new(json!({ "lng": "en", "fallback_lng": "en", "ns": ["translation", "mail"], "resources": resources() }))
}

#[test]
fn basic_lookup_and_interpolation() {
    let i = i18n();
    assert_eq!(i.t("welcome", &json!({ "name": "Ada" })), "Welcome, Ada!");
    assert_eq!(i.t("welcome", &json!({ "name": "<b>" })), "Welcome, &lt;b&gt;!");
    assert_eq!(i.t("nested_html", &json!({ "html": "<i>x</i>" })), "<b><i>x</i></b>");
    assert_eq!(i.t("inbox.title", &Value::Null), "Inbox");
    assert_eq!(i.t("mail:subject", &json!({ "app": "Shop" })), "Hello from Shop");
    assert_eq!(i.t("subject", &json!({ "ns": "mail", "app": "Shop" })), "Hello from Shop");
}

#[test]
fn plurals_and_languages() {
    let i = i18n();
    let t = |o: Value| i.t("inbox.count", &o);
    assert_eq!(t(json!({ "count": 0 })), "No messages");
    assert_eq!(t(json!({ "count": 1 })), "1 message");
    assert_eq!(t(json!({ "count": 4 })), "4 messages");
    assert_eq!(t(json!({ "count": 4, "lng": "de" })), "4 Nachrichten");
    assert_eq!(t(json!({ "count": 0, "lng": "de-CH" })), "0 Nachrichten");
    assert_eq!(t(json!({ "count": 21, "lng": "ru" })), "21 сообщение");
    assert_eq!(t(json!({ "count": 5, "lng": "ru" })), "5 сообщений");
    assert_eq!(t(json!({ "count": 2.5 })), "2.5 messages");
    assert_eq!(t(json!({ "count": 3.0 })), "3 messages");
}

#[test]
fn context_nesting_and_defaults() {
    let i = i18n();
    assert_eq!(i.t("role", &json!({ "context": "admin" })), "Administrator");
    assert_eq!(i.t("role", &json!({ "context": "guest" })), "Member");
    assert_eq!(i.t("greeting", &json!({ "first": "Ada", "last": "Lovelace" })), "Hi Ada Lovelace");
    assert_eq!(i.t_args(&[json!("missing.key"), json!("Fallback text")]).unwrap(), Some(json!("Fallback text")));
    assert_eq!(i.t("missing.key", &json!({ "default_value": "Hi {{name}}", "name": "Bo" })), "Hi Bo");
    assert_eq!(i.t("missing.key", &Value::Null), "missing.key");
    assert_eq!(i.translate(&["nope", "welcome"], &json!({ "name": "Ada" })).unwrap(), json!("Welcome, Ada!"));
}

#[test]
fn objects_and_arrays() {
    let i = i18n();
    assert_eq!(i.translate(&["tags"], &json!({ "return_objects": true })).unwrap(), json!(["rust", "serde"]));
    assert_eq!(i.t("tags", &json!({ "join_arrays": ", " })), "rust, serde");
    assert_eq!(i.translate(&["inbox"], &json!({ "returnObjects": true })).unwrap()["title"], "Inbox");
    assert_eq!(i.t("inbox", &Value::Null), "inbox");
}

#[test]
fn change_language_and_fallbacks() {
    let i = i18n();
    i.change_language(Some("de-AT"));
    assert_eq!(i.language().as_deref(), Some("de-AT"));
    assert_eq!(i.languages().unwrap(), ["de-AT", "de", "en"]);
    assert_eq!(i.resolved_language().as_deref(), Some("de"));
    assert_eq!(i.t("welcome", &json!({ "name": "Ada" })), "Willkommen, Ada!");
    assert_eq!(i.t("inbox.title", &Value::Null), "Inbox");
}

#[test]
fn fixed_t() {
    let i = i18n();
    let de = i.get_fixed_t(Some("de"), None, None);
    assert_eq!(de.t("welcome", &json!({ "name": "Bo" })), "Willkommen, Bo!");
    let inbox = i.get_fixed_t(Some("ru"), None, Some("inbox"));
    assert_eq!(inbox.t("count", &json!({ "count": 3 })), "3 сообщения");
    let mail = i.get_fixed_t(None, Some("mail"), None);
    assert_eq!(mail.t("subject", &json!({ "app": "X" })), "Hello from X");
}

#[test]
fn exists() {
    let i = i18n();
    assert!(i.exists("welcome", &Value::Null));
    assert!(i.exists("mail:subject", &Value::Null));
    assert!(!i.exists("nope", &Value::Null));
    assert!(i.exists("inbox.count", &json!({ "count": 3 })));
}

#[test]
fn formatters() {
    let i = i18n();
    i.add_formatter("money", |v, lng, o| {
        json!(format!("${:.2} ({}, {})", v.as_f64().unwrap(), lng.unwrap(), o["interpolationkey"].as_str().unwrap()))
    });
    assert_eq!(i.t("price", &json!({ "amount": 5 })), "Total: $5.00 (en, amount)");
    let made = Arc::new(Mutex::new(Vec::new()));
    let made2 = made.clone();
    i.add_cached_formatter(
        "money2",
        Arc::new(move |lng, options| {
            made2.lock().unwrap().push(lng.to_string());
            let currency = options["currency"].as_str().unwrap().to_string();
            let lng = lng.to_string();
            Arc::new(move |v| json!(format!("{currency} {v} {lng}")))
        }),
    );
    assert_eq!(i.t("price_cached", &json!({ "amount": 3 })), "Total: EUR 3 en");
    assert_eq!(i.t("price_cached", &json!({ "amount": 4 })), "Total: EUR 4 en");
    assert_eq!(*made.lock().unwrap(), ["en"]);
}

#[test]
fn unknown_formatter_leaves_value() {
    assert_eq!(i18n().t("price", &json!({ "amount": 7 })), "Total: 7");
}

#[test]
fn post_processors() {
    let i = i18n();
    i.add_post_processor("shout", |v, _, _| v.as_str().map(|s| json!(s.to_uppercase())));
    i.add_post_processor("brackets", |v, _, _| Some(json!(format!("[{}]", v.as_str().unwrap_or("")))));
    assert_eq!(i.t("welcome", &json!({ "name": "Ada", "post_process": "shout" })), "WELCOME, ADA!");
    assert_eq!(i.t("inbox.title", &json!({ "postProcess": ["brackets", "shout"] })), "[INBOX]");
}

#[test]
fn missing_key_handler_and_events() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let events = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let hooks = Hooks {
        missing_key_handler: Some(Arc::new(move |lngs, ns, key, fallback, _update, _o| {
            s.lock().unwrap().push(json!([lngs, ns, key, fallback]));
        })),
        ..Hooks::default()
    };
    let i = I18next::with_hooks(
        json!({ "lng": "de", "fallbackLng": "en", "resources": resources(), "saveMissing": true }),
        hooks,
    );
    let e = events.clone();
    i.on("missingKey languageChanged", move |event, args| e.lock().unwrap().push(json!([event, args])));
    i.t("new.key", &json!({ "defaultValue": "New" }));
    i.change_language(Some("en"));
    assert_eq!(*seen.lock().unwrap(), [json!([["en"], "translation", "new.key", "New"])]);
    assert_eq!(
        *events.lock().unwrap(),
        [json!(["missingKey", [["en"], "translation", "new.key", "New"]]), json!(["languageChanged", ["en"]])]
    );
}

#[test]
fn save_missing_without_handler_adds_to_store() {
    let i = I18next::new(json!({ "lng": "en", "resources": { "en": { "translation": {} } }, "saveMissing": true }));
    assert_eq!(i.t("fresh", &json!({ "defaultValue": "Fresh" })), "Fresh");
    assert_eq!(i.get_resource("en", "translation", "fresh"), Some(json!("Fresh")));
}

#[test]
fn return_details() {
    let d = i18n().translate(&["inbox.count"], &json!({ "count": 2, "lng": "de", "returnDetails": true })).unwrap();
    assert_eq!(d["res"], "2 Nachrichten");
    assert_eq!(d["usedLng"], "de");
    assert_eq!(d["exactUsedKey"], "inbox.count_other");
    assert_eq!(d["usedParams"], json!({ "count": 2 }));
}

#[test]
fn resources_api() {
    let i = i18n();
    i.add_resource("en", "translation", "added.key", json!("Added"));
    i.add_resources("en", "translation", &json!({ "bulk": "Bulk {{x}}" }));
    i.add_resource_bundle("fr", "translation", &json!({ "welcome": "Bienvenue, {{name}} !" }), true, true);
    assert_eq!(i.t("added.key", &Value::Null), "Added");
    assert_eq!(i.t("bulk", &json!({ "x": 1 })), "Bulk 1");
    assert_eq!(i.t("welcome", &json!({ "lng": "fr", "name": "Zoé" })), "Bienvenue, Zoé !");
    assert!(i.has_resource_bundle("fr", "translation"));
    assert_eq!(i.get_resource_bundle("fr", Some("translation")), Some(json!({ "welcome": "Bienvenue, {{name}} !" })));
    i.remove_resource_bundle("fr", "translation");
    assert!(!i.has_resource_bundle("fr", "translation"));
}

#[test]
fn load_directory() {
    let dir = std::env::temp_dir().join(format!("i18next-rs-test-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("es")).unwrap();
    std::fs::write(dir.join("es/translation.json"), r#"{"welcome": "¡Hola, {{name}}!"}"#).unwrap();
    std::fs::write(dir.join("es/common.json"), r#"{"ok": "Vale"}"#).unwrap();
    let i = I18next::new(json!({ "lng": "es", "fallbackLng": "en", "resources": resources() }));
    i.load_directory(&dir, "{{lng}}/{{ns}}.json").unwrap();
    assert_eq!(i.t("welcome", &json!({ "name": "Eva" })), "¡Hola, Eva!");
    assert_eq!(i.t("common:ok", &Value::Null), "Vale");
    assert_eq!(i.t("inbox.title", &Value::Null), "Inbox");
    assert_eq!(
        read_directory(&dir, "{{lng}}/{{ns}}.json").unwrap(),
        json!({ "es": { "common": { "ok": "Vale" }, "translation": { "welcome": "¡Hola, {{name}}!" } } })
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn snake_case_and_camel_case_options() {
    let a = I18next::new(
        json!({ "lng": "en", "key_separator": false, "resources": { "en": { "translation": { "a.b": "flat" } } } }),
    );
    assert_eq!(a.t("a.b", &Value::Null), "flat");
    let c = I18next::new(json!({
        "lng": "en",
        "interpolation": { "escape_value": false, "default_variables": { "app": "Shop" } },
        "resources": { "en": { "translation": { "x": "{{name}} @ {{app}}" } } }
    }));
    assert_eq!(c.t("x", &json!({ "name": "<b>" })), "<b> @ Shop");
}

#[test]
fn interpolation_data_keeps_its_names() {
    let i = I18next::new(
        json!({ "lng": "en", "resources": { "en": { "translation": { "x": "{{user_name}} / {{order.total_price}}" } } } }),
    );
    assert_eq!(i.t("x", &json!({ "user_name": "Ann", "order": { "total_price": 9 } })), "Ann / 9");
}

#[test]
fn dir() {
    let i = i18n();
    assert_eq!(i.dir(Some("ar")), "rtl");
    assert_eq!(i.dir(Some("he-IL")), "rtl");
    assert_eq!(i.dir(Some("de")), "ltr");
    assert_eq!(i.dir(Some("uz-Latn")), "ltr");
    assert_eq!(i.dir(Some("ur")), "rtl");
    assert_eq!(i.dir(None), "ltr");
}

#[test]
fn clone_instance() {
    let i = i18n();
    let clone = i.clone_instance(json!({ "lng": "de" }));
    assert_eq!(clone.language().as_deref(), Some("de"));
    assert_eq!(i.language().as_deref(), Some("en"));
    assert_eq!(clone.t("welcome", &json!({ "name": "A" })), "Willkommen, A!");
    clone.add_resource("de", "translation", "shared", json!("shared store"));
    assert_eq!(i.t("shared", &json!({ "lng": "de" })), "shared store");
    let forked = i.clone_instance(json!({ "forkResourceStore": true }));
    forked.add_resource("en", "translation", "only_fork", json!("fork"));
    assert_eq!(i.t("only_fork", &Value::Null), "only_fork");
    assert_eq!(forked.t("only_fork", &Value::Null), "fork");
}

#[test]
fn cimode() {
    let i = I18next::new(json!({ "lng": "cimode", "resources": resources() }));
    assert_eq!(i.t("welcome", &json!({ "name": "x" })), "welcome");
}

#[test]
fn nesting_loop_is_an_error() {
    let i =
        I18next::new(json!({ "lng": "en", "resources": { "en": { "translation": { "a": "$t(b)", "b": "$t(a)" } } } }));
    assert_eq!(i.t("a", &Value::Null), ""); // i18next stops a direct loop and inserts nothing
    assert!(i.translate(&["a"], &json!({ "context": "x" })).is_err());
    assert_eq!(i.t("a", &json!({ "context": "x" })), "a");
    // The instance still works afterwards.
    assert_eq!(i.t("b", &json!({})), "");
}

#[test]
fn debug_logging() {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let l = lines.clone();
    let hooks = Hooks {
        logger: Some(Arc::new(move |_level, line| l.lock().unwrap().push(line.to_string()))),
        ..Hooks::default()
    };
    let i =
        I18next::with_hooks(json!({ "lng": "en", "debug": true, "resources": { "en": { "translation": {} } } }), hooks);
    i.t("nope", &Value::Null);
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("missingKey")));
}

#[test]
fn shared_between_threads() {
    let i = Arc::new(i18n());
    let handles: Vec<_> = (0..8)
        .map(|n| {
            let i = i.clone();
            std::thread::spawn(move || {
                for k in 0..500 {
                    let count = n * 1000 + k;
                    let lng = if k % 2 == 0 { "de" } else { "ru" };
                    let out = i.t("inbox.count", &json!({ "count": count, "lng": lng }));
                    assert!(out.starts_with(&count.to_string()), "{out}");
                    if k % 100 == 0 {
                        i.add_resource("en", "translation", &format!("t{n}_{k}"), json!("x"));
                    }
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(i.t("t3_200", &Value::Null), "x");
}

#[test]
fn fallback_lng_function() {
    let hooks = Hooks {
        fallback_lng: Some(Arc::new(|code| {
            if code.is_some_and(|c| c.starts_with("de")) { json!(["de", "en"]) } else { json!(["en"]) }
        })),
        ..Hooks::default()
    };
    let i = I18next::with_hooks(
        json!({ "lng": "de-CH", "fallbackLng": i18next::FALLBACK_FN, "resources": resources() }),
        hooks,
    );
    assert_eq!(i.languages().unwrap(), ["de-CH", "de", "en"]);
    assert_eq!(i.t("inbox.title", &Value::Null), "Inbox");
}

#[test]
fn version() {
    assert_eq!(i18next::I18NEXT_VERSION, "27.2.15");
}
