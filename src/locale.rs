//! What i18next gets from `Intl.getCanonicalLocales`: a check that a language tag is well
//! formed, canonical letter case, and the common language and region aliases.

use std::sync::OnceLock;

use serde_json::Value;

/// A language tag that `Intl` would reject (a RangeError in JavaScript).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidLocaleError(pub String);

impl std::fmt::Display for InvalidLocaleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid language tag: {}", self.0)
    }
}

impl std::error::Error for InvalidLocaleError {}

/// The bundled CLDR plural rules and alias tables.
pub fn data() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| serde_json::from_str(include_str!("../data/plurals.json")).expect("bundled plural data"))
}

fn alpha(s: &str, lens: &[usize]) -> bool {
    lens.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_language(s: &str) -> bool {
    alpha(s, &[2, 3, 5, 6, 7, 8])
}

fn is_script(s: &str) -> bool {
    alpha(s, &[4])
}

fn is_region(s: &str) -> bool {
    alpha(s, &[2]) || (s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
}

fn is_variant(s: &str) -> bool {
    let alnum = s.bytes().all(|b| b.is_ascii_alphanumeric());
    alnum && ((5..=8).contains(&s.len()) || (s.len() == 4 && s.as_bytes()[0].is_ascii_digit()))
}

fn is_singleton(s: &str) -> bool {
    s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() && !s.eq_ignore_ascii_case("x")
}

fn is_ext_part(s: &str) -> bool {
    (2..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_private_part(s: &str) -> bool {
    (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn capitalize(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// `Intl.getCanonicalLocales(tag)[0]`.
pub fn canonicalize(tag: &str) -> Result<String, InvalidLocaleError> {
    let err = || InvalidLocaleError(tag.to_string());
    if tag.is_empty() {
        return Err(err());
    }
    let mut parts: std::collections::VecDeque<&str> = tag.split('-').collect();
    let language = parts.pop_front().ok_or_else(err)?;
    if !is_language(language) {
        return Err(err());
    }
    let mut language = language.to_ascii_lowercase();
    let mut script: Option<String> = None;
    let mut region: Option<String> = None;
    if parts.front().is_some_and(|p| is_script(p)) {
        script = parts.pop_front().map(capitalize);
    }
    if parts.front().is_some_and(|p| is_region(p)) {
        region = parts.pop_front().map(str::to_ascii_uppercase);
    }
    let mut variants: Vec<String> = Vec::new();
    while parts.front().is_some_and(|p| is_variant(p)) {
        variants.push(parts.pop_front().unwrap().to_ascii_lowercase());
    }
    let mut uniq = variants.clone();
    uniq.sort();
    uniq.dedup();
    if uniq.len() != variants.len() {
        return Err(err());
    }
    let mut extensions: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    while let Some(singleton) = parts.pop_front() {
        if singleton.eq_ignore_ascii_case("x") {
            if parts.is_empty() || !parts.iter().all(|p| is_private_part(p)) {
                return Err(err());
            }
            extensions.push("x".into());
            extensions.push(parts.iter().map(|p| p.to_ascii_lowercase()).collect::<Vec<_>>().join("-"));
            break;
        }
        if !is_singleton(singleton) {
            return Err(err());
        }
        let singleton = singleton.to_ascii_lowercase();
        if seen.contains(&singleton) {
            return Err(err());
        }
        seen.push(singleton.clone());
        let mut body = vec![singleton];
        while parts.front().is_some_and(|p| is_ext_part(p)) {
            body.push(parts.pop_front().unwrap().to_ascii_lowercase());
        }
        if body.len() == 1 {
            return Err(err());
        }
        extensions.push(body.join("-"));
    }

    let d = data();
    if let Some(alias) = d["languageAliases"].get(&language).and_then(Value::as_str) {
        let mut alias_parts = alias.split('-');
        language = alias_parts.next().unwrap_or_default().to_string();
        for p in alias_parts {
            if is_script(p) {
                script.get_or_insert_with(|| p.to_string());
            } else if is_region(p) {
                region.get_or_insert_with(|| p.to_string());
            }
        }
    }
    if let Some(r) = &region
        && let Some(a) = d["regionAliases"].get(r).and_then(Value::as_str)
    {
        region = Some(a.to_string());
    }
    variants.sort();
    let mut out = vec![language];
    out.extend(script);
    out.extend(region);
    out.extend(variants);
    out.extend(extensions);
    Ok(out.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-"))
}
