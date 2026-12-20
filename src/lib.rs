//! A Rust port of [i18next](https://www.i18next.com) 27.2.15: the same translation files,
//! the same `t()` answers.
//!
//! ```
//! use i18next::I18next;
//! use serde_json::json;
//!
//! let i18n = I18next::new(json!({
//!     "lng": "de",
//!     "fallbackLng": "en",
//!     "resources": {
//!         "en": { "translation": { "inbox_one": "{{count}} message", "inbox_other": "{{count}} messages" } },
//!         "de": { "translation": { "inbox_one": "{{count}} Nachricht", "inbox_other": "{{count}} Nachrichten" } }
//!     }
//! }));
//! assert_eq!(i18n.t("inbox", &json!({ "count": 3 })), "3 Nachrichten");
//! assert_eq!(i18n.t("inbox", &json!({ "count": 1, "lng": "en" })), "1 message");
//! ```
//!
//! Options are i18next's own (`fallbackLng`, `interpolation`, ...); snake_case names
//! (`fallback_lng`) work too. Functions (handlers, formats, post-processors) are set with
//! [`Hooks`] and the `add_*` methods.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod formatter;
mod instance;
mod interpolator;
mod js;
mod language_utils;
pub mod locale;
mod logger;
mod options;
mod plural_resolver;
pub mod plural_rules;
mod store;
mod translator;
mod utils;

use std::sync::Arc;

use serde_json::{Map, Value};

pub use formatter::{FactoryFn, FormatFn, ValueFn};
pub use instance::{FixedT, I18next, ListenerId, read_directory};
pub use interpolator::{EscapeFn, MissingInterpolationFn};
pub use locale::{InvalidLocaleError, canonicalize};
pub use logger::LogFn;
pub use plural_rules::PluralRules;

/// The i18next version whose behaviour this crate follows.
pub const I18NEXT_VERSION: &str = "27.2.15";

/// Put this string in the `fallbackLng` option to use [`Hooks::fallback_lng`].
pub const FALLBACK_FN: &str = "\u{0}i18next:fallbackLng-function";

/// `missingKeyHandler(lngs, ns, key, fallbackValue, updateMissing, options)`.
pub type MissingKeyFn = Arc<dyn Fn(&[Option<String>], &str, &str, &Value, bool, &Map<String, Value>) + Send + Sync>;
/// `parseMissingKeyHandler(key, defaultValue, options) -> shown text`.
pub type ParseMissingKeyFn = Arc<dyn Fn(&str, Option<&Value>, &Map<String, Value>) -> Value + Send + Sync>;
/// `returnedObjectHandler(key, value, options) -> result`.
pub type ReturnedObjectFn = Arc<dyn Fn(&str, &Value, &Map<String, Value>) -> Value + Send + Sync>;
/// A `fallbackLng` function: `(code) -> fallbacks` (a string, a list or an object).
pub type FallbackLngFn = Arc<dyn Fn(Option<&str>) -> Value + Send + Sync>;
/// A post-processor: `(value, keys, options) -> new value` (`None` keeps the value).
pub type PostProcessFn = Arc<dyn Fn(&Value, &[String], &Map<String, Value>) -> Option<Value> + Send + Sync>;
/// An event listener: `(event, args)`.
pub type ListenerFn = Arc<dyn Fn(&str, &[Value]) + Send + Sync>;

/// The options of i18next that are functions.
#[derive(Clone, Default)]
pub struct Hooks {
    /// Called for each missing key when `saveMissing` is on.
    pub missing_key_handler: Option<MissingKeyFn>,
    /// Changes what is shown for a missing key.
    pub parse_missing_key_handler: Option<ParseMissingKeyFn>,
    /// Called for a `{{variable}}` with no value.
    pub missing_interpolation_handler: Option<MissingInterpolationFn>,
    /// Called when a key holds an object and `returnObjects` is off.
    pub returned_object_handler: Option<ReturnedObjectFn>,
    /// Replaces the HTML escaping of interpolated values (`interpolation.escape`).
    pub escape: Option<EscapeFn>,
    /// A `fallbackLng` function, used when `fallbackLng` is [`FALLBACK_FN`].
    pub fallback_lng: Option<FallbackLngFn>,
    /// Receives log lines (`debug: true`) instead of standard error.
    pub logger: Option<LogFn>,
}

/// `$t()` nesting that goes around in a loop (i18next itself overflows the stack).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NestingError(pub String);

impl std::fmt::Display for NestingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NestingError {}
