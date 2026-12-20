//! Plural rules and language tags, checked against Node's Intl (CLDR 48) where Node is
//! available, plus fixed cases that run everywhere.

use std::path::PathBuf;
use std::process::Command;

use i18next::{InvalidLocaleError, PluralRules, canonicalize};
use serde_json::Value;

fn node_json(script: &str) -> Option<Value> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/js");
    if !dir.join("node_modules/cldr-core").is_dir() {
        eprintln!("skipped: run `npm ci` in tests/js (needs Node)");
        return None;
    }
    let out = Command::new("node").arg(dir.join(script)).output().ok()?;
    assert!(out.status.success(), "{script} failed: {}", String::from_utf8_lossy(&out.stderr));
    Some(serde_json::from_slice(&out.stdout).expect("JSON"))
}

#[test]
fn english() {
    assert_eq!(PluralRules::select("en", 1.0, false), "one");
    assert_eq!(PluralRules::select("en", 0.0, false), "other");
    assert_eq!(PluralRules::select("en", 1.5, false), "other");
    assert_eq!(PluralRules::new("en", false).unwrap().categories(), ["one", "other"]);
}

#[test]
fn english_ordinals() {
    for (n, cat) in [
        (1, "one"),
        (2, "two"),
        (3, "few"),
        (4, "other"),
        (11, "other"),
        (12, "other"),
        (13, "other"),
        (21, "one"),
        (22, "two"),
        (23, "few"),
        (101, "one"),
        (111, "other"),
    ] {
        assert_eq!(PluralRules::select("en", f64::from(n), true), cat, "{n}");
    }
}

#[test]
fn slavic_and_arabic() {
    assert_eq!(PluralRules::new("ru", false).unwrap().categories(), ["one", "few", "many", "other"]);
    assert_eq!(PluralRules::select("ru", 21.0, false), "one");
    assert_eq!(PluralRules::select("ru", 22.0, false), "few");
    assert_eq!(PluralRules::select("ru", 11.0, false), "many");
    assert_eq!(PluralRules::select("ru", 1.5, false), "other");
    assert_eq!(PluralRules::new("ar", false).unwrap().categories(), ["zero", "one", "two", "few", "many", "other"]);
    assert_eq!(PluralRules::select("ar", 0.0, false), "zero");
    assert_eq!(PluralRules::select("ar-EG", 11.0, false), "many");
}

#[test]
fn regional_rules() {
    assert_eq!(PluralRules::select("pt-PT", 1.0, false), "one");
    assert_eq!(PluralRules::select("pt-BR", 0.0, false), "one");
    assert_eq!(PluralRules::select("pt-PT", 0.0, false), "other");
    assert_eq!(PluralRules::new("de-AT", false).unwrap().categories(), ["one", "other"]);
    assert_eq!(PluralRules::new("ja-JP", false).unwrap().categories(), ["other"]);
}

#[test]
fn rounds_to_three_fraction_digits_like_intl() {
    assert_eq!(PluralRules::select("en", 1.0004, false), "one");
    assert_eq!(PluralRules::select("en", 1.0005, false), "other");
}

#[test]
fn rejects_malformed_tags() {
    assert!(PluralRules::new("e", false).is_err());
    assert!(PluralRules::new("en--US", false).is_err());
}

#[test]
fn canonical_case_and_aliases() {
    assert_eq!(canonicalize("EN-us").unwrap(), "en-US");
    assert_eq!(canonicalize("zh-hant-tw").unwrap(), "zh-Hant-TW");
    assert_eq!(canonicalize("SR-LATN-rs").unwrap(), "sr-Latn-RS");
    assert_eq!(canonicalize("es-419").unwrap(), "es-419");
    assert_eq!(canonicalize("iw-IL").unwrap(), "he-IL");
    assert_eq!(canonicalize("in").unwrap(), "id");
    assert_eq!(canonicalize("de-DD").unwrap(), "de-DE");
    for tag in ["e", "abcd", "en--US", "en-a", "1234", "en-US-x"] {
        let r: Result<String, InvalidLocaleError> = canonicalize(tag);
        assert!(r.is_err(), "{tag}");
    }
}

#[test]
fn matches_intl_plural_rules_for_every_cldr_locale() {
    let Some(data) = node_json("plurals.mjs") else { return };
    let nums: Vec<f64> = data["nums"].as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect();
    let mut checked = 0;
    for row in data["out"].as_array().unwrap() {
        let locale = row[0].as_str().unwrap();
        let ordinal = row[1] == "ordinal";
        if row[2] == "ERR" {
            assert!(PluralRules::new(locale, ordinal).is_err(), "{locale} should be refused");
            continue;
        }
        let rules = PluralRules::new(locale, ordinal).unwrap_or_else(|e| panic!("{locale}: {e:?}"));
        let mut cats = rules.categories();
        cats.sort_unstable();
        assert_eq!(cats.join(" "), row[2].as_str().unwrap(), "{locale} {} categories", row[1]);
        let mine: Vec<&str> = nums.iter().map(|n| rules.select_category(*n)).collect();
        assert_eq!(mine.join(","), row[3].as_str().unwrap(), "{locale} {}", row[1]);
        checked += 1;
    }
    assert!(checked > 1500, "{checked}");
}

#[test]
fn matches_intl_get_canonical_locales() {
    // A few dozen rare composite aliases (sign languages, old variants) are not applied.
    let Some(pairs) = node_json("locales.mjs") else { return };
    let pairs = pairs.as_array().unwrap();
    let same = pairs.iter().filter(|p| canonicalize(p[0].as_str().unwrap()).ok().as_deref() == p[1].as_str()).count();
    assert!(same as f64 / pairs.len() as f64 > 0.98, "{same} of {}", pairs.len());
    eprintln!("{same} of {} tags canonicalized like Intl", pairs.len());
}
