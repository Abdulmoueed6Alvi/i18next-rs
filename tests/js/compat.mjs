// Runs i18next on test scenarios and prints what it returns, as JSON.
//   node test/js/compat.mjs <scenarios.json>          hand-written scenarios
//   node test/js/compat.mjs --random <seed> <count>   random scenarios
import i18next from 'i18next';
import { readFileSync } from 'node:fs';

const UNDEF = { $undefined: true };

const reverseProcessor = { type: 'postProcessor', name: 'reverse', process: (v) => (typeof v === 'string' ? [...v].reverse().join('') : v) };
const bracketProcessor = { type: 'postProcessor', name: 'bracket', process: (v) => `[${v}]` };

const formatters = {
  uppercase: (v) => String(v).toUpperCase(),
  wrap: (v, lng, o) => `${o.left ?? '('}${v}${o.right ?? ')'}`,
  lng: (v, lng) => `${v}@${lng}`,
  fixed: (v, lng, o) => Number(v).toFixed(o.digits ?? 2),
  opt: (v, lng, o) => `${v}|${JSON.stringify(Object.keys(o).filter((k) => !['interpolationkey', 'lng', 'lngs', 'ns', 'count', 'context', 'replace', 'defaultValue', 'formatParams', 'interpolation', 'returnObjects', 'joinArrays', 'keyPrefix', 'nsSeparator', 'keySeparator', 'ordinal'].includes(k) && typeof o[k] !== 'object').sort().map((k) => [k, o[k]]))}`,
};

function functionsIn(init, log) {
  const opts = { ...init };
  if (opts.missingKeyHandler === '$record') {
    opts.missingKeyHandler = (lngs, ns, key, fallback, update) => { log.push([lngs.map((l) => (l === undefined ? null : l)), ns, key, fallback === undefined ? null : fallback, update]); };
  }
  if (opts.parseMissingKeyHandler === '$parse') opts.parseMissingKeyHandler = (key, dv) => `PARSED:${key}:${dv === undefined ? 'undefined' : dv}`;
  if (opts.missingInterpolationHandler === '$mih') opts.missingInterpolationHandler = (str, match) => `MISSING(${match[1]})`;
  if (opts.returnedObjectHandler === '$roh') opts.returnedObjectHandler = (key, value) => `OBJECT:${key}:${Object.keys(value).length}`;
  if (opts.interpolation && opts.interpolation.escape === '$upper') opts.interpolation = { ...opts.interpolation, escape: (s) => String(s).toUpperCase() };
  return opts;
}

const clean = (v) => {
  if (v === undefined) return UNDEF;
  if (v === null || typeof v !== 'object') return v;
  if (Array.isArray(v)) return Array.from(v, (x) => clean(x));
  const out = {};
  for (const [k, x] of Object.entries(v)) out[k] = clean(x);
  return out;
};

export function runCase(c) {
  const log = [];
  const inst = i18next.createInstance();
  inst.use(reverseProcessor).use(bracketProcessor);
  inst.init(functionsIn(c.init, log));
  for (const [name, fn] of Object.entries(formatters)) inst.services.formatter.add(name, fn);
  const results = [];
  for (const call of c.calls) {
    try {
      const [method, ...args] = call;
      let r;
      switch (method) {
        case 't': r = inst.t(...args); break;
        case 'exists': r = inst.exists(...args); break;
        case 'changeLanguage': inst.changeLanguage(args[0]); r = null; break;
        case 'fixedT': r = inst.getFixedT(...args[0])(...args.slice(1)); break;
        case 'dir': r = inst.dir(args[0]); break;
        case 'state': r = { language: inst.language ?? null, languages: inst.languages ?? null, resolvedLanguage: inst.resolvedLanguage ?? null }; break;
        case 'missing': r = log.splice(0); break;
        case 'getResource': r = inst.getResource(...args); break;
        case 'addResourceBundle': inst.addResourceBundle(...args); r = null; break;
        case 'addResource': inst.addResource(...args); r = null; break;
        case 'store': r = inst.store.data; break;
        default: throw new Error(`unknown call ${method}`);
      }
      results.push(clean(r));
    } catch (e) {
      results.push({ $error: true });
    }
  }
  return results;
}

// ---------- random scenarios ----------
function rng(seed) {
  let s = seed >>> 0;
  return () => { s = (s + 0x6d2b79f5) >>> 0; let t = s; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}

export function randomCase(r) {
  const pick = (a) => a[Math.floor(r() * a.length)];
  const chance = (p) => r() < p;
  const words = ['apple', 'item', 'user', 'name', 'title', 'deep', 'a', 'b', 'x1'];
  const vars = ['name', 'count', 'user.name', 'thing', 'n', 'html', 'missing'];
  const lngs = ['en', 'de', 'ru', 'ar', 'ja', 'pl', 'fr', 'pt-BR', 'en-GB', 'cy', 'he'];
  const text = (depth) => {
    let s = '';
    const n = 1 + Math.floor(r() * 4);
    for (let i = 0; i < n; i++) {
      const k = r();
      if (k < 0.35) s += pick(['Hi ', 'there ', 'ok', '!', ' & ', '<b>', 'x']);
      else if (k < 0.6) s += `{{${pick(vars)}}}`;
      else if (k < 0.7) s += `{{- ${pick(vars)}}}`;
      else if (k < 0.78) s += `{{${pick(vars)}, ${pick(['uppercase', 'wrap', 'lng', 'wrap(left: <; right: >)', 'unknownfmt', 'uppercase, wrap'])}}}`;
      else if (k < 0.9 && depth < 2) s += `$t(${pick(['k0', 'k1', 'g.k2', 'p', 'ctx', 'arr', 'k0, {"name": "N"}', 'p, {"count": 3}', "k1, {'thing': '{{name}}'}", 'k0, uppercase', 'nope'])})`;
      else s += pick(['', ' ', '{{', '}}', '$t(', ')']);
    }
    return s;
  };
  const bundle = () => {
    const b = { k0: text(0), k1: text(1), g: { k2: text(1), [pick(words)]: text(0) }, p_one: `one ${text(1)}`, p_other: `other {{count}}`, p_few: 'few {{count}}', p_many: 'many {{count}}', p_zero: chance(0.5) ? 'zero!' : undefined, ctx_male: 'he {{name}}', ctx_female_one: 'she one', ctx_female_other: 'she {{count}}', ctx: 'neutral', arr: ['a {{name}}', 'b', '$t(k0)'], obj: { x: 'X {{name}}', y: { z: 'Z' } }, empty: '', nul: null, num: 42, bool: true, 'flat.key': 'flat', 'with space': 'spaced: {{name}}', 'ord_ordinal_one': '{{count}}st', 'ord_ordinal_two': '{{count}}nd', 'ord_ordinal_few': '{{count}}rd', 'ord_ordinal_other': '{{count}}th' };
    for (const k of Object.keys(b)) if (b[k] === undefined || chance(0.1)) delete b[k];
    return b;
  };
  const resources = {};
  for (const l of lngs) if (chance(0.5)) resources[l] = { translation: bundle(), ...(chance(0.4) ? { common: bundle() } : {}) };
  resources.en = resources.en || { translation: bundle() };
  const init = { resources, lng: pick([...lngs, 'de-AT', 'xx', undefined]), fallbackLng: pick(['en', ['de', 'en'], { 'de-AT': ['de'], default: ['en'] }, false, 'ru']) };
  if (chance(0.2)) init.ns = ['translation', 'common'];
  if (chance(0.15)) init.fallbackNS = 'common';
  if (chance(0.1)) init.returnEmptyString = true;
  if (chance(0.1)) init.returnNull = true;
  if (chance(0.1)) init.returnObjects = true;
  if (chance(0.1)) init.joinArrays = '\n';
  if (chance(0.15)) init.interpolation = { escapeValue: chance(0.5), skipOnVariables: chance(0.5), ...(chance(0.3) ? { defaultVariables: { thing: 'DEF', name: 'DefName' } } : {}) };
  if (chance(0.1)) init.load = pick(['languageOnly', 'currentOnly']);
  if (chance(0.1)) init.saveMissing = true, init.missingKeyHandler = '$record';
  if (chance(0.1)) init.appendNamespaceToMissingKey = true;
  if (chance(0.05)) init.keySeparator = false;
  if (chance(0.05)) init.nsSeparator = pick([false, '::', '|']);
  if (chance(0.05)) init.contextSeparator = '#';
  if (chance(0.05)) init.interpolation = { ...(init.interpolation || {}), prefix: '__', suffix: '__' };
  if (chance(0.05)) init.interpolation = { ...(init.interpolation || {}), unescapePrefix: '!', nestingPrefix: '@(', nestingSuffix: ')@' };
  if (chance(0.05)) init.returnDetails = true;
  if (chance(0.05)) init.supportedLngs = ['en', 'de', 'ru'], init.nonExplicitSupportedLngs = chance(0.5);
  if (chance(0.05)) init.lowerCaseLng = true;
  if (chance(0.05)) init.missingInterpolationHandler = '$mih';
  if (chance(0.05)) init.parseMissingKeyHandler = '$parse';
  if (chance(0.05)) init.returnedObjectHandler = '$roh';
  if (chance(0.05)) init.missingKeyNoValueFallbackToKey = true;
  if (chance(0.04)) init.lng = 'cimode', init.appendNamespaceToCIMode = chance(0.5);
  if (init.lng === undefined) delete init.lng;
  const calls = [];
  const keys = ['k0', 'k1', 'g.k2', 'p', 'ctx', 'arr', 'obj', 'obj.y', 'empty', 'nul', 'num', 'bool', 'flat.key', 'with space', 'nope', 'common:k0', 'common:p', 'ord', 'g', 'obj.y.z', 'arr.1', 'translation:k1'];
  const data = () => {
    const o = {};
    if (chance(0.6)) o.name = pick(['Ada', '<i>x</i>', '{{name}}', '$t(k0)', 'O\'Neil "q"', '']);
    if (chance(0.5)) o.count = pick([0, 1, 2, 3, 5, 11, 21, 101, 1.5, -1, 1000000, '3', null]);
    if (chance(0.3)) o.user = { name: pick(['Bo', '<u>']) };
    if (chance(0.2)) o.thing = pick([7, true, ['a', 'b'], { k: 1 }]);
    if (chance(0.2)) o.context = pick(['male', 'female', '', 'other', 3]);
    if (chance(0.1)) o.ordinal = true;
    if (chance(0.15)) o.defaultValue = pick(['Def {{name}}', '', 'plain']);
    if (chance(0.1)) o.defaultValue_one = 'Def one';
    if (chance(0.1)) o.lng = pick(lngs);
    if (chance(0.1)) o.ns = pick(['common', ['common', 'translation']]);
    if (chance(0.08)) o.returnObjects = true;
    if (chance(0.05)) o.joinArrays = ', ';
    if (chance(0.05)) o.keySeparator = false;
    if (chance(0.05)) o.interpolation = { escapeValue: false };
    if (chance(0.05)) o.replace = { name: 'Rep', count: 2 };
    if (chance(0.05)) o.postProcess = pick(['reverse', ['bracket', 'reverse']]);
    if (chance(0.05)) o.skipInterpolation = true;
    if (chance(0.05)) o.formatParams = { count: { left: '{', right: '}' }, name: { lng: 'zz' } };
    if (chance(0.03)) o.nsSeparator = '|';
    if (chance(0.03)) o.interpolation = { skipOnVariables: false };
    return o;
  };
  const n = 4 + Math.floor(r() * 8);
  for (let i = 0; i < n; i++) {
    const k = r();
    if (k < 0.8) calls.push(['t', chance(0.1) ? [pick(keys), pick(keys)] : pick(keys), data()]);
    else if (k < 0.88) calls.push(['exists', pick(keys), data()]);
    else if (k < 0.91) calls.push(['changeLanguage', pick([...lngs, 'de-AT', 'xx', 'EN-us', 'pt_BR', 'zh-hant-tw'])]);
    else if (k < 0.95) calls.push(['fixedT', [pick([...lngs, ['de', 'en']]), pick(['translation', 'common', undefined]), pick(['g', 'obj', undefined, 'obj.y'])], pick(['k2', 'x', 'z', 'k0', 'y']), data()]);
    else calls.push(['state']);
  }
  calls.push(['missing']);
  return { init, calls };
}

const [, , mode, a, b] = process.argv;
let cases;
if (mode === '--random') {
  const r = rng(Number(a));
  cases = Array.from({ length: Number(b) }, () => randomCase(r));
} else {
  cases = JSON.parse(readFileSync(mode, 'utf8'));
}
cases = JSON.parse(JSON.stringify(cases));
// i18next changes some option objects in place (replace), so keep the calls as they were sent.
const out = cases.map((c) => { const sent = JSON.parse(JSON.stringify(c)); return { ...sent, results: runCase(c) }; });
process.stdout.write(JSON.stringify(out));
