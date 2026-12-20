use std::sync::Arc;

use i18next::{Hooks, I18next, PluralRules};
use serde_json::json;

#[test]
fn readme_snippets_compile_and_run() -> Result<(), Box<dyn std::error::Error>> {
    let hooks = Hooks {
        missing_key_handler: Some(Arc::new(|lngs, ns, key, fallback, _update, _options| {
            eprintln!("missing {ns}:{key} for {lngs:?} (default {fallback})");
        })),
        fallback_lng: Some(Arc::new(|code| match code {
            Some(c) if c.starts_with("de") => json!(["de", "en"]),
            _ => json!(["en"]),
        })),
        ..Hooks::default()
    };
    let i18n = I18next::with_hooks(
        json!({ "lng": "en", "fallbackLng": i18next::FALLBACK_FN, "saveMissing": true,
                "resources": { "en": { "translation": { "total": "Total: {{amount, currency(EUR)}}", "hello": "hi", "u": "{{x, uppercase}}" } } } }),
        hooks,
    );
    i18n.add_formatter("currency", |value, lng, options| {
        let code = options.get("currency").and_then(|c| c.as_str()).unwrap_or("USD");
        json!(format!("{} {:.2} ({})", code, value.as_f64().unwrap_or(0.0), lng.unwrap_or("en")))
    });
    assert_eq!(i18n.t("total", &json!({ "amount": 12.5 })), "Total: EUR 12.50 (en)");
    i18n.add_cached_formatter(
        "uppercase",
        Arc::new(|_lng, _options| Arc::new(|v| json!(v.as_str().unwrap_or("").to_uppercase()))),
    );
    assert_eq!(i18n.t("u", &json!({ "x": "abc" })), "ABC");
    i18n.add_post_processor("shout", |value, _keys, _options| value.as_str().map(|s| json!(s.to_uppercase())));
    assert_eq!(i18n.t("hello", &json!({ "postProcess": "shout" })), "HI");
    let id = i18n.on("missingKey languageChanged", |event, args| println!("{event}: {args:?}"));
    i18n.off(id);
    assert_eq!(PluralRules::select("ru", 3.0, false), "few");
    assert_eq!(PluralRules::select("en", 2.0, true), "two");
    assert_eq!(PluralRules::new("ar", false)?.categories().len(), 6);
    assert_eq!(i18next::canonicalize("zh-hant-tw")?, "zh-Hant-TW");
    let user_locale = String::from("de");
    let t = i18n.get_fixed_t(Some(&user_locale), Some("emails"), None);
    let _ = t.t("order_shipped.subject", &json!({ "id": 7 }));
    Ok(())
}
