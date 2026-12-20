//! The same locales/<lng>/translation.json files a React app loads with i18next, read on
//! the Rust side (for example in an Axum or Actix handler, or a background job).
//!
//!     cargo run --example shared_locales

use std::sync::Arc;

use i18next::I18next;
use serde_json::json;

fn main() -> std::io::Result<()> {
    let i18n = Arc::new(I18next::new(json!({ "lng": "en", "fallbackLng": "en" })));
    i18n.load_directory(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/locales"), "{{lng}}/{{ns}}.json")?;

    println!("{}", i18n.t("welcome", &json!({ "name": "Ada" })));
    println!("{}", i18n.t("cart.items", &json!({ "count": 0 })));
    println!("{}", i18n.t("cart.items", &json!({ "count": 3 })));
    println!("{}", i18n.t("order.shipped", &json!({ "id": 1042, "context": "express" })));
    println!("{}", i18n.t("footer", &json!({})));

    // One fixed translator per request keeps the language out of shared state, and the
    // instance can be shared by every thread.
    let worker = {
        let i18n = Arc::clone(&i18n);
        std::thread::spawn(move || {
            let de = i18n.get_fixed_t(Some("de"), None, None);
            println!("{}", de.t("welcome", &json!({ "name": "Jonas" })));
            println!("{}", de.t("cart.items", &json!({ "count": 1 })));
            println!("{}", de.t("footer", &json!({}))); // falls back to English
        })
    };
    worker.join().expect("worker thread");

    let ur = i18n.get_fixed_t(Some("ur"), None, None);
    println!("{} ({})", ur.t("cart.items", &json!({ "count": 2 })), i18n.dir(Some("ur")));
    Ok(())
}
