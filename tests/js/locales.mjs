// Prints what Intl.getCanonicalLocales returns for many language tags (used by tests/test_locale.py).
import { createRequire } from 'node:module';
const require = createRequire(new URL('./package.json', import.meta.url));
const available = require('cldr-core/availableLocales.json').availableLocales.full;
const al = require('cldr-core/supplemental/aliases.json').supplemental.metadata.alias;
const tags = new Set(available);
for (const k of Object.keys(al.languageAlias)) { tags.add(k); tags.add(k + '-US'); tags.add(k + '-Latn-GB'); }
for (const k of Object.keys(al.territoryAlias)) tags.add('en-' + k);
['EN','en-us','EN_US','zh-hant-tw','sr-latn-rs','de-DE-1996','en-a-foo-b-bar','en-x-private','x-foo','en--US','e','abcd','en-US-u-ca-gregory','en-u-ca-gregory-nu-latn','de-u-co-phonebk','en-GB-oxendict-x-y','ja-Jpan-JP-u-ca-japanese','i-klingon','art-lojban','zh-min-nan','en-US-POSIX','en-variant-variant','en-a-x','dev','cimode','root','und-US','aaaaaaaaa','en-001','es-419','en-Latn-US-fonipa-fonapi','en-u-kn','en-t-zh'].forEach(t => tags.add(t));
const out = [...tags].map(t => { try { return [t, Intl.getCanonicalLocales(t)[0]]; } catch { return [t, null]; } });
console.log(JSON.stringify(out));
