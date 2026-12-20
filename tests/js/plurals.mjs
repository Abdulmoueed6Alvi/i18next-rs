// Prints what Intl.PluralRules picks for every CLDR locale and a set of numbers (used by tests/test_plural_rules.py).
import { createRequire } from 'node:module';
const require = createRequire(new URL('./package.json', import.meta.url));
const available = require('cldr-core/availableLocales.json').availableLocales.full;
const plurals = Object.keys(require('cldr-core/supplemental/plurals.json').supplemental['plurals-type-cardinal']);
const extra = ['en-US','de-AT','pt-PT','pt-AO','zh-Hant-TW','sr-Latn','iw','iw-IL','in','mo','xx','xx-YY','dev','en-GB-oxendict','es-419','und','tlh','ja-JP-u-ca-japanese','EN-us','zh-TW','no','nb','sh','sh-BA'];
const locs = [...new Set([...available, ...plurals, ...extra])];
const nums = [];
for (let i = 0; i < 130; i++) nums.push(i);
for (const n of [1000, 1e6, 2e6, 1000000.5, 1e21, 1.0005, 1.0004999, 1.2345, 0.0005, 2.5, 21.1, 101.1, 1.1, 0.1, 3.75, 11.999, 1e-7, 123456.7891]) nums.push(n);
let seed = 42;
const rand = () => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed / 2147483648; };
for (let i = 0; i < 80; i++) {
  const mag = Math.floor(rand() * 9);
  const digits = Math.floor(rand() * 6);
  nums.push(Number((rand() * 10 ** mag).toFixed(digits)));
}
const out = [];
for (const l of locs) for (const type of ['cardinal', 'ordinal']) {
  let r; try { r = new Intl.PluralRules(l, { type }); } catch { out.push([l, type, 'ERR']); continue; }
  out.push([l, type, r.resolvedOptions().pluralCategories.sort().join(' '), nums.map((n) => r.select(n)).join(',')]);
}
console.log(JSON.stringify({ nums, out }));
