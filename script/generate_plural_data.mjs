// Regenerates data/plurals.json from CLDR (cldr-core) and from what
// Node's Intl.PluralRules / Intl.getCanonicalLocales actually do, so that the crate
// picks the same plural category as i18next in Node.
//
//   cd tests/js && npm install && cd ../.. && node script/generate_plural_data.mjs
import { createRequire } from 'node:module';
import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const here = path.dirname(fileURLToPath(import.meta.url));
const require = createRequire(path.join(here, '..', 'tests', 'js', 'package.json'));
const cardinalData = require('cldr-core/supplemental/plurals.json').supplemental;
const ordinalData = require('cldr-core/supplemental/ordinals.json').supplemental;
const aliases = require('cldr-core/supplemental/aliases.json').supplemental.metadata.alias;
const available = require('cldr-core/availableLocales.json').availableLocales.full;
const parents = require('cldr-core/supplemental/parentLocales.json').supplemental.parentLocales.parentLocale;

const strip = (rule) => rule.split('@')[0].trim();
const rulesOf = (table) => {
  const out = {};
  for (const [loc, rules] of Object.entries(table)) {
    const r = {};
    for (const [k, v] of Object.entries(rules)) r[k.replace('pluralRule-count-', '')] = strip(v);
    out[loc] = r;
  }
  return out;
};

const samples = [];
for (let i = 0; i <= 220; i++) samples.push(i);
for (const n of [1000, 1001, 1100, 10000, 100000, 1000000, 1000001, 2000000, 10000000, 1e9, 1e12]) samples.push(n);
for (let i = 0; i <= 40; i++) for (const d of [0.1, 0.5, 0.01, 0.25, 0.001, 0.125]) samples.push(i + d);
const signature = (pr) => samples.map((n) => pr.select(n)).join(',');

const allKeys = [...Object.keys(cardinalData['plurals-type-cardinal']), ...Object.keys(ordinalData['plurals-type-ordinal'])];
const build = (table, type) => {
  const rules = rulesOf(table);
  const sigToKey = new Map();
  for (const key of Object.keys(rules)) {
    let pr;
    try { pr = new Intl.PluralRules(key, { type }); } catch { continue; }
    const sig = signature(pr);
    if (!sigToKey.has(sig)) sigToKey.set(sig, key);
  }
  const candidates = new Set([...allKeys, ...available, ...Object.keys(parents), 'und']);
  const locales = {};
  const misses = [];
  for (const loc of [...candidates].sort()) {
    let pr;
    try { pr = new Intl.PluralRules(loc, { type }); } catch { continue; }
    const sig = signature(pr);
    // Prefer the CLDR entry of the locale itself or of its truncations when it matches.
    const parts = Intl.getCanonicalLocales(loc)[0].split('-');
    let key;
    for (let n = parts.length; n > 0 && !key; n--) {
      const k = parts.slice(0, n).join('-');
      if (rules[k]) {
        const own = new Intl.PluralRules(k, { type });
        if (signature(own) === sig) key = k;
      }
    }
    if (!key) key = sigToKey.get(sig);
    if (!key) { misses.push(loc); continue; }
    locales[loc] = key;
  }
  // Drop entries that the runtime lookup (truncate from the end) already finds.
  const lookup = (loc) => {
    const parts = loc.split('-');
    for (let n = parts.length; n > 0; n--) {
      const k = parts.slice(0, n).join('-');
        if (rules[k] && k !== 'und') return k;
    }
    return 'en';
  };
  const overrides = {};
  for (const [loc, key] of Object.entries(locales)) {
    const canon = Intl.getCanonicalLocales(loc)[0];
    const found = lookup(canon);
    if (found === key) continue;
    // Only keep an override when the rules really behave differently.
    if (signature(new Intl.PluralRules(found, { type })) !== signature(new Intl.PluralRules(key, { type }))) {
      overrides[canon] = key;
    }
  }
  const used = new Set([...Object.keys(rules)]);
  return { rules: Object.fromEntries([...used].sort().map((k) => [k, rules[k]])), overrides, misses };
};

const cardinal = build(cardinalData['plurals-type-cardinal'], 'cardinal');
const ordinal = build(ordinalData['plurals-type-ordinal'], 'ordinal');

// Language and region aliases, as Node's Intl.getCanonicalLocales applies them.
const languageAliases = {};
for (const from of Object.keys(aliases.languageAlias)) {
  if (!/^[a-z]{2,3}$|^[a-z]{5,8}$/.test(from)) continue;
  let to;
  try { to = Intl.getCanonicalLocales(from)[0]; } catch { continue; }
  if (to !== from) languageAliases[from] = to;
}
const regionAliases = {};
for (const from of Object.keys(aliases.territoryAlias)) {
  if (!/^[A-Z]{2}$|^[0-9]{3}$/.test(from)) continue;
  let to;
  try { to = Intl.getCanonicalLocales(`und-${from}`)[0]; } catch { continue; }
  const region = to.split('-').pop();
  if (region !== from && /^[A-Z]{2}$|^[0-9]{3}$/.test(region)) regionAliases[from] = region;
}

const out = {
  source: `CLDR ${cardinalData.version._cldrVersion} (cldr-core), checked against Node ${process.versions.node} ICU ${process.versions.icu}`,
  cardinal: { rules: cardinal.rules, overrides: cardinal.overrides },
  ordinal: { rules: ordinal.rules, overrides: ordinal.overrides },
  languageAliases,
  regionAliases,
};
writeFileSync(path.join(here, '..', 'data', 'plurals.json'), `${JSON.stringify(out)}\n`);
console.log('cardinal rules', Object.keys(cardinal.rules).length, 'overrides', Object.keys(cardinal.overrides).length, 'misses', cardinal.misses.length);
console.log('ordinal rules', Object.keys(ordinal.rules).length, 'overrides', Object.keys(ordinal.overrides).length, 'misses', ordinal.misses.length);
console.log('language aliases', Object.keys(languageAliases).length, 'region aliases', Object.keys(regionAliases).length);
console.log('cardinal overrides sample', Object.entries(cardinal.overrides).slice(0, 15));
console.log('ordinal overrides sample', Object.entries(ordinal.overrides).slice(0, 15));
