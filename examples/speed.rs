//! Rough timing of t():  cargo run --release --example speed
use std::time::Instant;

use i18next::I18next;
use serde_json::json;

fn main() {
    let i18n = I18next::new(json!({
        "lng": "de", "fallbackLng": "en",
        "resources": {
            "en": { "translation": { "hello": "Hello {{name}}!", "items_one": "{{count}} item", "items_other": "{{count}} items", "nested": "$t(hello) and more" } },
            "de": { "translation": { "items_one": "{{count}} Artikel", "items_other": "{{count}} Artikel" } }
        }
    }));
    let opts = json!({ "name": "Ada" });
    let plural = json!({ "count": 3 });
    let n: u32 = std::env::var("N").ok().and_then(|v| v.parse().ok()).unwrap_or(200_000);
    for (label, key, o) in [("simple", "hello", &opts), ("plural", "items", &plural), ("nested", "nested", &opts)] {
        let start = Instant::now();
        let mut len = 0;
        for _ in 0..n {
            len += i18n.t(key, o).len();
        }
        let per = start.elapsed().as_secs_f64() / f64::from(n) * 1e6;
        println!("{label:7} {per:.2} µs per t() ({len})");
    }
}
