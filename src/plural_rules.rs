//! CLDR plural rules, picked the way `Intl.PluralRules` picks them in Node.
//!
//! ```
//! use i18next::PluralRules;
//! assert_eq!(PluralRules::select("ru", 3.0, false), "few");
//! assert_eq!(PluralRules::select("en", 2.0, true), "two");
//! assert_eq!(PluralRules::new("ar", false).unwrap().categories(), ["zero", "one", "two", "few", "many", "other"]);
//! ```

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;

use crate::js;
use crate::locale::{InvalidLocaleError, canonicalize, data};

/// The plural categories in i18next's suffix order.
pub const ORDER: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// The CLDR operands of a number as `Intl.PluralRules` sees it (at most 3 fraction digits).
struct Operands {
    /// Integer digits, no leading zeros ("0" for zero).
    whole: String,
    /// Fraction digits after rounding to 3 places, trailing zeros removed.
    frac: String,
}

impl Operands {
    fn of(number: f64) -> Option<Operands> {
        if !number.is_finite() {
            return None;
        }
        if number == 0.0 {
            return Some(Operands { whole: "0".into(), frac: String::new() });
        }
        let (digits, point) = js::shortest_digits(number.abs());
        let (mut whole, frac_full) = if point <= 0 {
            (String::from("0"), format!("{}{}", "0".repeat((-point) as usize), digits))
        } else if point as usize >= digits.len() {
            (format!("{digits}{}", "0".repeat(point as usize - digits.len())), String::new())
        } else {
            (digits[..point as usize].to_string(), digits[point as usize..].to_string())
        };
        let mut frac: Vec<u8> = frac_full.bytes().take(3).collect();
        while frac.len() < 3 {
            frac.push(b'0');
        }
        let round_up = frac_full.as_bytes().get(3).is_some_and(|d| *d >= b'5');
        if round_up {
            // add one thousandth, carrying into the whole part
            let mut i = 3;
            let mut carry = true;
            while carry && i > 0 {
                i -= 1;
                if frac[i] == b'9' {
                    frac[i] = b'0';
                } else {
                    frac[i] += 1;
                    carry = false;
                }
            }
            if carry {
                whole = add_one(&whole);
            }
        }
        let frac = String::from_utf8(frac).unwrap().trim_end_matches('0').to_string();
        let whole = whole.trim_start_matches('0').to_string();
        Some(Operands { whole: if whole.is_empty() { "0".into() } else { whole }, frac })
    }

    fn value(&self, operand: char, modulo: Option<u64>) -> Option<u64> {
        // None means "not an integer" (n with a fraction) or too large for a range.
        match operand {
            'n' => {
                if !self.frac.is_empty() {
                    return None;
                }
                Some(match modulo {
                    Some(m) => mod_str(&self.whole, m),
                    None => self.whole.parse().unwrap_or(u64::MAX),
                })
            }
            'i' => {
                let i = mod_str(&self.whole, 1_000_000_000_000_000_000); // ICU keeps 18 integer digits
                Some(modulo.map_or(i, |m| i % m))
            }
            'v' | 'w' => Some(apply(self.frac.len() as u64, modulo)),
            'f' | 't' => Some(apply(self.frac.parse().unwrap_or(0), modulo)),
            _ => Some(0),
        }
    }
}

fn apply(v: u64, modulo: Option<u64>) -> u64 {
    modulo.map_or(v, |m| v % m)
}

fn mod_str(digits: &str, m: u64) -> u64 {
    digits.bytes().fold(0u128, |acc, d| (acc * 10 + u128::from(d - b'0')) % u128::from(m)) as u64
}

fn add_one(digits: &str) -> String {
    let mut b: Vec<u8> = digits.bytes().collect();
    let mut i = b.len();
    loop {
        if i == 0 {
            b.insert(0, b'1');
            break;
        }
        i -= 1;
        if b[i] == b'9' {
            b[i] = b'0';
        } else {
            b[i] += 1;
            break;
        }
    }
    String::from_utf8(b).unwrap()
}

struct Relation {
    operand: char,
    modulo: Option<u64>,
    negate: bool,
    ranges: Vec<(u64, u64)>,
}

/// One CLDR rule: "n % 10 = 1 and n % 100 != 11 or ...".
struct Rule {
    ors: Vec<Vec<Relation>>,
}

impl Rule {
    fn parse(expr: &str) -> Rule {
        let ors = expr
            .split(" or ")
            .map(|and_part| {
                and_part
                    .split(" and ")
                    .map(|rel| {
                        let rel = rel.trim();
                        let (lhs, negate, rhs) = if let Some((l, r)) = rel.split_once("!=") {
                            (l, true, r)
                        } else {
                            let (l, r) = rel.split_once('=').expect("plural rule relation");
                            (l, false, r)
                        };
                        let (operand, modulo) = match lhs.split_once('%') {
                            Some((o, m)) => (o.trim(), Some(m.trim().parse().expect("modulus"))),
                            None => (lhs.trim(), None),
                        };
                        let operand = operand.chars().next().unwrap_or('n');
                        let ranges = rhs
                            .split(',')
                            .map(|item| {
                                let item = item.trim();
                                match item.split_once("..") {
                                    Some((lo, hi)) => (lo.parse().unwrap(), hi.parse().unwrap()),
                                    None => {
                                        let v = item.parse().unwrap();
                                        (v, v)
                                    }
                                }
                            })
                            .collect();
                        Relation { operand: if operand == 'c' { 'e' } else { operand }, modulo, negate, ranges }
                    })
                    .collect()
            })
            .collect();
        Rule { ors }
    }

    fn matches(&self, operands: &Operands) -> bool {
        self.ors.iter().any(|ands| {
            ands.iter().all(|rel| {
                let hit = operands
                    .value(rel.operand, rel.modulo)
                    .is_some_and(|v| rel.ranges.iter().any(|(lo, hi)| *lo <= v && v <= *hi));
                hit != rel.negate
            })
        })
    }
}

/// Plural rules for one locale, cardinal or ordinal.
pub struct PluralRules {
    locale: String,
    ordinal: bool,
    rules: Vec<(String, Rule)>,
    categories: Vec<&'static str>,
}

impl PluralRules {
    /// Rules for a language tag; fails for a tag `Intl.PluralRules` would reject.
    pub fn new(locale: &str, ordinal: bool) -> Result<PluralRules, InvalidLocaleError> {
        let locale = canonicalize(locale)?;
        let table = &data()[if ordinal { "ordinal" } else { "cardinal" }];
        let key = find_rules(&locale, table);
        let rules_obj = table["rules"][&key].as_object().cloned().unwrap_or_default();
        let rules = rules_obj
            .iter()
            .filter(|(c, _)| c.as_str() != "other")
            .map(|(c, e)| (c.clone(), Rule::parse(e.as_str().unwrap_or(""))))
            .collect();
        let categories = ORDER.iter().copied().filter(|c| rules_obj.contains_key(*c)).collect();
        Ok(PluralRules { locale, ordinal, rules, categories })
    }

    /// Cached rules for a tag.
    pub fn get(locale: &str, ordinal: bool) -> Result<Arc<PluralRules>, InvalidLocaleError> {
        type Cache = Mutex<HashMap<(String, bool), Arc<PluralRules>>>;
        static CACHE: OnceLock<Cache> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let key = (locale.to_string(), ordinal);
        if let Some(found) = cache.lock().unwrap().get(&key) {
            return Ok(found.clone());
        }
        let rules = Arc::new(PluralRules::new(locale, ordinal)?);
        let mut c = cache.lock().unwrap();
        if c.len() >= 1000 {
            c.clear();
        }
        c.insert(key, rules.clone());
        Ok(rules)
    }

    /// The category for a number in a language (`"other"` for an invalid tag).
    pub fn select(locale: &str, number: f64, ordinal: bool) -> &'static str {
        PluralRules::get(locale, ordinal).map_or("other", |r| r.select_category(number))
    }

    /// The canonical locale these rules are for.
    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// Whether these are ordinal rules (1st, 2nd) rather than cardinal ones.
    pub fn is_ordinal(&self) -> bool {
        self.ordinal
    }

    /// Categories in i18next's suffix order (zero, one, two, few, many, other).
    pub fn categories(&self) -> Vec<&'static str> {
        self.categories.clone()
    }

    /// The category ("one", "few", ...) for a number.
    pub fn select_category(&self, number: f64) -> &'static str {
        let Some(operands) = Operands::of(number) else { return "other" };
        for (category, rule) in &self.rules {
            if rule.matches(&operands) {
                return ORDER.iter().copied().find(|c| c == category).unwrap_or("other");
            }
        }
        "other"
    }
}

fn find_rules(locale: &str, table: &Value) -> String {
    let lower = locale.to_ascii_lowercase();
    let mut cut = locale.len();
    for pat in ["-x-"] {
        if let Some(i) = lower.find(pat) {
            cut = cut.min(i);
        }
    }
    // a singleton subtag ("-u-", "-t-", ...) starts the extensions
    let bytes = lower.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i] == b'-' && bytes[i + 2] == b'-' && bytes[i + 1].is_ascii_alphanumeric() && bytes[i + 1] != b'x' {
            cut = cut.min(i);
            break;
        }
    }
    let base = &locale[..cut];
    let overrides = &table["overrides"];
    if let Some(v) = overrides.get(base).and_then(Value::as_str) {
        return v.to_string();
    }
    let parts: Vec<&str> = base.split('-').collect();
    for n in (1..=parts.len()).rev() {
        let candidate = parts[..n].join("-");
        if let Some(v) = overrides.get(&candidate).and_then(Value::as_str) {
            return v.to_string();
        }
        if candidate != "und" && table["rules"].get(&candidate).is_some() {
            return candidate;
        }
    }
    "en".into()
}
