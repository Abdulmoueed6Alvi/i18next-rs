//! Picks the plural suffix (_one, _few, _ordinal_two, ...) for a language and count.

use std::sync::Arc;

use serde_json::Value;

use crate::js;
use crate::language_utils::LanguageUtils;
use crate::plural_rules::{ORDER, PluralRules};
use crate::utils;

pub(crate) enum Rule {
    Real(Arc<PluralRules>),
    /// Used when the language code is not a valid tag (like i18next's dummyRule).
    Dummy,
}

impl Rule {
    fn select(&self, count: &Value) -> &'static str {
        match self {
            Rule::Real(r) => r.select_category(count_number(count)),
            Rule::Dummy => {
                if matches!(count, Value::Number(_)) && js::as_f64(count) == Some(1.0) {
                    "one"
                } else {
                    "other"
                }
            }
        }
    }

    fn categories(&self) -> Vec<&'static str> {
        match self {
            Rule::Real(r) => r.categories(),
            Rule::Dummy => vec!["one", "other"],
        }
    }
}

/// JavaScript's Number(count) for the values a count can be.
fn count_number(count: &Value) -> f64 {
    match count {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(_) => js::as_f64(count).unwrap_or(f64::NAN),
        Value::String(s) => js::to_number(s).unwrap_or(f64::NAN),
        Value::Array(a) if a.is_empty() => 0.0,
        Value::Array(a) if a.len() == 1 => count_number(&Value::String(js::to_js_string(&a[0]))),
        _ => f64::NAN,
    }
}

pub(crate) fn rule(lu: &LanguageUtils, code: Option<&str>, ordinal: bool) -> Rule {
    // Intl.PluralRules(undefined) uses the default locale (en in Node).
    let code = code.unwrap_or("en");
    let cleaned = utils::cleaned_code(if code == "dev" { "en" } else { code });
    match PluralRules::get(&cleaned, ordinal) {
        Ok(r) => Rule::Real(r),
        Err(_) => {
            if !code.contains('-') && !code.contains('_') {
                return Rule::Dummy;
            }
            rule(lu, Some(&lu.language_part_from_code(code)), ordinal)
        }
    }
}

pub(crate) fn suffixes(lu: &LanguageUtils, prepend: &str, code: Option<&str>, ordinal: bool) -> Vec<String> {
    let mut cats = rule(lu, code, ordinal).categories();
    cats.sort_by_key(|c| ORDER.iter().position(|o| o == c));
    let ord = if ordinal { format!("ordinal{prepend}") } else { String::new() };
    cats.into_iter().map(|c| format!("{prepend}{ord}{c}")).collect()
}

pub(crate) fn suffix(lu: &LanguageUtils, prepend: &str, code: Option<&str>, count: &Value, ordinal: bool) -> String {
    let count = match count {
        Value::Bool(true) => Value::from(1),
        Value::Bool(false) | Value::Null => Value::from(0),
        other => other.clone(),
    };
    let ord = if ordinal { format!("ordinal{prepend}") } else { String::new() };
    format!("{prepend}{ord}{}", rule(lu, code, ordinal).select(&count))
}
