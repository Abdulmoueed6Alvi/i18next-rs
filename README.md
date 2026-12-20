# i18next for Rust

[![CI](https://github.com/Abdulmoueed6Alvi/i18next-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/Abdulmoueed6Alvi/i18next-rs/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/i18next.svg)](https://crates.io/crates/i18next)
[![docs.rs](https://docs.rs/i18next/badge.svg)](https://docs.rs/i18next)

A Rust port of [i18next](https://www.i18next.com), the translation library most React, Vue, Svelte and
Next.js apps use. Your Rust backend reads the **same i18next JSON files** as your frontend and gets the
same answers: keys, namespaces, plurals, context, interpolation, `$t()` nesting and fallback languages.

Typical use: an Axum, Actix or Tauri app with an i18next frontend that also sends emails, push
notifications, PDFs or API error messages. Instead of keeping a second copy of every string in Fluent or
gettext files, point this crate at `public/locales` and call `t` with the keys the frontend already uses.

```rust
use i18next::I18next;
use serde_json::json;

let i18n = I18next::new(json!({ "lng": "en", "fallbackLng": "en" }));
i18n.load_directory("public/locales", "{{lng}}/{{ns}}.json")?;  // public/locales/<lng>/<ns>.json

i18n.t("welcome", &json!({ "name": "Ada" }));                   // "Welcome back, Ada!"
i18n.t("cart.items", &json!({ "count": 0 }));                   // "Your cart is empty"   (cart.items_zero)
i18n.t("cart.items", &json!({ "count": 3 }));                   // "3 items in your cart" (cart.items_other)
i18n.t("cart.items", &json!({ "count": 3, "lng": "ru" }));      // Russian one/few/many/other, as in the browser
i18n.t("order.shipped", &json!({ "id": 7, "context": "express" }));
i18n.t("footer", &json!({}));                                   // "Thanks for shopping with $t(brand)" is nested
```

- Behaves like **i18next 27.2.15**. The test suite runs every scenario through i18next itself in Node
  and through this crate: 212 hand-written calls and thousands of random ones (random translation files,
  options, languages and data) must give the same result. Before the first release, about 380,000 random
  calls matched, with no difference.
- Plural forms come from **CLDR 48**, picked the way `Intl.PluralRules` picks them in Node, for every CLDR
  locale, cardinal and ordinal. Checked against Node for over 1,500 locale and type pairs.
- One instance can be shared by every thread (`I18next` is `Send + Sync`); `t()` takes `&self`.
- Two dependencies: `serde_json` and `regex`. No unsafe code. Rust 1.88 or newer.

Until now Rust had i18next tooling (key extractors, type generators) but no crate that runs i18next's
lookup at runtime, so a backend had to convert the files to another format and accept different plural
and fallback behaviour.

## Install

```sh
cargo add i18next serde_json
```

## Translation files

Use the files your frontend already has. The default layout is the one `i18next-http-backend` loads:

```text
public/locales/
  en/translation.json
  en/common.json
  de/translation.json
```

```rust
let i18n = I18next::new(json!({ "lng": "en", "fallbackLng": "en", "ns": ["translation", "common"] }));
i18n.load_directory("public/locales", "{{lng}}/{{ns}}.json")?;
i18n.load_directory("locales", "{{lng}}.json")?;             // locales/en.json, one namespace
let all = i18next::read_directory("public/locales", "{{lng}}/{{ns}}.json")?; // {"en": {"translation": {...}}}
```

Or pass the resources directly, or embed them in the binary with `include_str!`:

```rust
let i18n = I18next::new(json!({
    "lng": "en",
    "fallbackLng": "en",
    "resources": {
        "en": { "translation": serde_json::from_str::<serde_json::Value>(include_str!("../locales/en.json"))? },
        "de": { "translation": { "hello": "Hallo {{name}}" } }
    }
}));
```

## What works

| Feature | Example |
| --- | --- |
| Nested and flat keys | `t("inbox.title", ..)`, `{"flat.key": "..."}` |
| Namespaces | `t("common:save", ..)`, `{"ns": "common"}`, `fallbackNS` |
| Interpolation, escaped by default | `"Hi {{name}}"`, `"{{- html}}"`, `"{{user.name}}"`, `interpolation.defaultVariables` |
| Plurals (CLDR) | `key_one`, `key_few`, `key_many`, `key_other`, `key_zero` for 0 |
| Ordinals | `{"count": 2, "ordinal": true}` → `place_ordinal_two` |
| Context | `{"context": "female"}`, `friend_female_one` |
| Nesting | `"$t(brand)"`, `"$t(key, {\"count\": {{n}} })"`, `"$t(key, uppercase)"` |
| Defaults | `{"defaultValue": "..."}`, `{"defaultValue_one": "..."}` |
| Fallbacks | `"fallbackLng": "en"`, `["de", "en"]`, `{"de-CH": ["de"], "default": ["en"]}`, or a function |
| Language codes | `de-AT` → `de` → fallbacks, `load`, `supportedLngs`, `lowerCaseLng` |
| Objects and arrays | `{"returnObjects": true}`, `{"joinArrays": ", "}` |
| Several keys | `i18n.translate(&["error.E42", "error.unknown"], &opts)` |
| Missing keys | `saveMissing`, `Hooks::missing_key_handler`, `Hooks::parse_missing_key_handler` |
| Details | `{"returnDetails": true}` → `{res, usedKey, exactUsedKey, usedLng, usedNS, usedParams}` |
| Text direction | `i18n.dir(Some("ar"))` → `"rtl"` |

Options are i18next's own JSON (`fallbackLng`, `returnObjects`), so a config shared with the frontend
works as it is; snake_case names (`fallback_lng`, `return_objects`) are accepted too. In `t()` options,
every key that is not an option is interpolation data: `{"user_name": "Ann"}` fills `{{user_name}}`.

`t()` returns a `String`. `translate()` returns what i18next returns as a `serde_json::Value` (an
object or array with `returnObjects`), and an error for `$t()` nesting that loops (i18next itself
overflows the stack there; `t()` returns the key and logs the error).

## Languages per request

`change_language` sets the language of the instance. In a server, where requests share one instance,
pass `lng` on each call or take a fixed translator for the request:

```rust
use std::sync::Arc;

// at startup
let i18n = Arc::new(I18next::new(json!({ "fallbackLng": "en", "ns": ["translation", "emails"] })));
i18n.load_directory("frontend/public/locales", "{{lng}}/{{ns}}.json")?;

// in a handler or job
let t = i18n.get_fixed_t(Some(&user.locale), Some("emails"), None);   // language, namespace, key prefix
t.t("order_shipped.subject", &json!({ "id": order.id }));

i18n.t("errors.not_found", &json!({ "lng": accept_language }));       // or pass lng on each call
```

## Function options: `Hooks`

The i18next options that are functions are set with `Hooks`:

```rust
use std::sync::Arc;
use i18next::{Hooks, I18next};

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
let i18n = I18next::with_hooks(json!({ "fallbackLng": i18next::FALLBACK_FN, "saveMissing": true }), hooks);
```

`Hooks` also has `parse_missing_key_handler`, `missing_interpolation_handler`,
`returned_object_handler`, `escape` (instead of HTML escaping) and `logger` (where `debug: true`
writes; standard error by default).

## Formats

i18next's built-in formats (`number`, `currency`, `datetime`, `relativetime`, `list`) use the browser's
`Intl` API, which Rust does not have. Register the formats your strings use:

```rust
i18n.add_formatter("currency", |value, lng, options| {
    let code = options.get("currency").and_then(|c| c.as_str()).unwrap_or("USD");
    json!(format!("{} {:.2} ({})", code, value.as_f64().unwrap_or(0.0), lng.unwrap_or("en")))
});
i18n.t("total", &json!({ "amount": 12.5 }));   // "Total: {{amount, currency(EUR)}}"

// cached: the factory runs once per language and options and returns the formatter
i18n.add_cached_formatter("uppercase", Arc::new(|_lng, _options| Arc::new(|v| json!(v.as_str().unwrap_or("").to_uppercase()))));
```

The function gets the value, the language and the options from the format string, the call's options and
`formatParams`. A format that is not registered leaves the value as it is (i18next logs a warning when
`debug` is on).

## Post-processors and events

```rust
i18n.add_post_processor("shout", |value, _keys, _options| value.as_str().map(|s| json!(s.to_uppercase())));
i18n.t("hello", &json!({ "postProcess": "shout" }));

let id = i18n.on("missingKey languageChanged", |event, args| println!("{event}: {args:?}"));
i18n.off(id);
```

## Plural rules on their own

```rust
use i18next::PluralRules;

PluralRules::select("ru", 3.0, false);                       // "few"
PluralRules::select("en", 2.0, true);                        // "two" (ordinal: 2nd)
PluralRules::new("ar", false)?.categories();                 // ["zero", "one", "two", "few", "many", "other"]
i18next::canonicalize("zh-hant-tw")?;                        // "zh-Hant-TW", like Intl.getCanonicalLocales
```

## Not included

- Loading over HTTP (backends), language detection and caching plugins: read the files with
  `load_directory`, or add them with `add_resource_bundle`, and take the language from the request.
- The `Intl` formats (see Formats).
- Async init: everything is synchronous, the files are read once at startup.

## Speed

On one core of the machine it was built on, a `t()` with interpolation takes about 5 µs, a plural about
6 µs and a lookup with one `$t()` nesting about 11 µs (`cargo run --release --example speed`).

## Tests

```sh
cd tests/js && npm ci && cd ../..
cargo test --release
I18NEXT_SEEDS=1,2,3,4,5,6,7,8 I18NEXT_CASES=500 cargo test --release --test compat
```

`tests/compat.rs` runs i18next 27.2.15 in Node (`tests/js/compat.mjs`) on the hand-written scenarios in
`tests/fixtures/scenarios.json` and on random ones, then runs the same calls here and compares every
result. Without Node those tests are skipped. `node script/generate_plural_data.mjs` rebuilds
`data/plurals.json` from CLDR.

## License

MIT. Ported from i18next (MIT, © i18next). The plural data comes from Unicode CLDR (Unicode License v3).
See LICENSE and NOTICE. Not affiliated with the i18next project.
