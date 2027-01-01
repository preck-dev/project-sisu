// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Intl`, on both engines (issue #516, decision record 0003 section 10).
//!
//! The six scripts of the target sites that stopped on `ReferenceError: Intl is not defined` on Boa
//! (`docs/measurements/boa-vs-spidermonkey/gaps-495.md`) call `Intl.DateTimeFormat` (positions 49 and 150),
//! `Intl.NumberFormat` (120), `Intl.PluralRules` (169), `Intl.ListFormat` and `Intl.getCanonicalLocales` (36),
//! and one (102) only names `Intl`. Each line below is a call of that kind, with the answer that
//! SpiderMonkey gives, so the same source passes on both engines.
//!
//! Every locale and time zone is named in the script: what `Intl` does where the script names none is the
//! host's choice (`preck/js/tests/intl_defaults.rs`, Boa only).
//!
//! What Boa 0.22 did not do, and issue #523 added (the fork's topics `intl-numeric-date`, `intl-number-style`,
//! `intl-date-time-parts`, `intl-relative-time-format`, `array-locale-separator`, `intl-display-names` and
//! `intl-duration-format`): `style: 'currency'` (it
//! was a `TypeError: unimplemented`), `style: 'percent'` (the number was formatted as a plain one),
//! `formatToParts` (not defined), the numeric date forms (the short pattern: `1/15/20` for SpiderMonkey's
//! `1/15/2020`), `Intl.RelativeTimeFormat`, the separator of `Array.prototype.toLocaleString`, and
//! `Intl.DisplayNames` and `Intl.DurationFormat`. The lines
//! after "Issue #523" below are those. What is still not done is in section 10 of the decision record.
//!
//! Issue #525: every format with a time threw a `RangeError` on Boa for `zh-TW`, `zh-HK` and `zh-Hant` (the bundled
//! data had a form that ICU4X 2.1 cannot read). The lines after "Issue #525" below are those.
//!
//! Issue #526: `NaN` and the infinities threw in `NumberFormat`, and `hour12`, `hourCycle`, the calendar of Thailand
//! and Iran, the era and the two-digit year had no effect. The lines after "Issue #526" below are those.
//!
//! Issue #2659: the locale that a page reads back lost its region (`de` for `de-DE`), and a date said `latn` for the
//! Arabic digits that it wrote. The lines after "Issue #2659" below are those, with two of the three calls of
//! issue #619 that threw.

use std::ffi::CString;

use js::context::JSContext;
use js::jsval::UndefinedValue;
use js::realm::CurrentRealm;
use js::rooted;
use js::rust::{CompileOptionsWrapper, HandleObject, evaluate_script};

/// What each line is about, and an expression that is `true` when the engine answers as SpiderMonkey does.
const CHECKS: &[(&str, &str)] = &[
    // The six scripts: what they name.
    ("typeof Intl", "typeof Intl === 'object'"),
    (
        "tag",
        "Object.prototype.toString.call(Intl) === '[object Intl]'",
    ),
    (
        "the constructors",
        "['DateTimeFormat', 'NumberFormat', 'PluralRules', 'ListFormat', 'Collator', 'Locale']\
         .every(name => typeof Intl[name] === 'function')",
    ),
    (
        "getCanonicalLocales",
        "typeof Intl.getCanonicalLocales === 'function'",
    ),
    // Position 36: getCanonicalLocales and ListFormat.
    (
        "getCanonicalLocales of a list",
        "JSON.stringify(Intl.getCanonicalLocales(['EN-us', 'sv-se', 'en-US'])) === '[\"en-US\",\"sv-SE\"]'",
    ),
    (
        "getCanonicalLocales of a string",
        "JSON.stringify(Intl.getCanonicalLocales('de-de')) === '[\"de-DE\"]'",
    ),
    (
        "getCanonicalLocales of nothing",
        "Intl.getCanonicalLocales().length === 0",
    ),
    (
        "getCanonicalLocales of a bad tag",
        "(() => { try { Intl.getCanonicalLocales('en_US'); return false; } catch (e) { return e instanceof RangeError; } })()",
    ),
    (
        "ListFormat conjunction",
        "new Intl.ListFormat('en-US', { style: 'long', type: 'conjunction' }).format(['a', 'b', 'c']) === 'a, b, and c'",
    ),
    (
        "ListFormat disjunction",
        "new Intl.ListFormat('en-US', { type: 'disjunction' }).format(['a', 'b']) === 'a or b'",
    ),
    (
        "ListFormat in German",
        "new Intl.ListFormat('de', { type: 'conjunction' }).format(['a', 'b', 'c']) === 'a, b und c'",
    ),
    // Positions 49 and 150: DateTimeFormat.
    (
        "DateTimeFormat, a long date",
        "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', year: 'numeric', month: 'long', day: 'numeric' }).format(new Date(Date.UTC(2020, 0, 15, 12))) === 'January 15, 2020'",
    ),
    (
        "DateTimeFormat, a time in a named zone",
        "new Intl.DateTimeFormat('en-US', { timeZone: 'America/New_York', hour: 'numeric', minute: '2-digit' }).format(new Date(Date.UTC(2020, 0, 15, 12))) === '7:00 AM'",
    ),
    (
        "DateTimeFormat, the zone of a script that reads it",
        "new Intl.DateTimeFormat('en-US', { timeZone: 'Europe/Stockholm' }).resolvedOptions().timeZone === 'Europe/Stockholm'",
    ),
    (
        "DateTimeFormat, resolvedOptions",
        "(() => { const o = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC' }).resolvedOptions(); return o.locale === 'en-US' && o.timeZone === 'UTC' && o.calendar === 'gregory' && o.numberingSystem === 'latn'; })()",
    ),
    (
        "DateTimeFormat, an unknown zone",
        "(() => { try { new Intl.DateTimeFormat('en-US', { timeZone: 'Mars/Olympus' }); return false; } catch (e) { return e instanceof RangeError; } })()",
    ),
    (
        "DateTimeFormat, a locale that is asked for and not there",
        "new Intl.DateTimeFormat('xx-YY', { timeZone: 'UTC' }).resolvedOptions().locale.length > 0",
    ),
    // Position 120: NumberFormat.
    (
        "NumberFormat, grouping",
        "new Intl.NumberFormat('en-US').format(1234567.891) === '1,234,567.891'",
    ),
    (
        "NumberFormat, grouping in German",
        "new Intl.NumberFormat('de-DE').format(1234567.891) === '1.234.567,891'",
    ),
    (
        "NumberFormat, compact",
        "new Intl.NumberFormat('en-US', { notation: 'compact' }).format(1234) === '1.2K'",
    ),
    (
        "NumberFormat, compact, long",
        "new Intl.NumberFormat('en-US', { notation: 'compact', compactDisplay: 'long' }).format(1234567) === '1.2 million'",
    ),
    (
        "NumberFormat, fraction digits",
        "new Intl.NumberFormat('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 }).format(3) === '3.00'",
    ),
    (
        "toLocaleString of a number",
        "(1234.5).toLocaleString('en-US') === '1,234.5'",
    ),
    // Position 169: PluralRules.
    (
        "PluralRules, cardinal",
        "new Intl.PluralRules('en-US').select(1) === 'one' && new Intl.PluralRules('en-US').select(2) === 'other'",
    ),
    (
        "PluralRules, ordinal",
        "(() => { const r = new Intl.PluralRules('en-US', { type: 'ordinal' }); return [1, 2, 3, 4, 11, 21].map(n => r.select(n)).join() === 'one,two,few,other,other,one'; })()",
    ),
    (
        "PluralRules, Russian",
        "new Intl.PluralRules('ru').select(3) === 'few'",
    ),
    (
        "PluralRules, resolvedOptions",
        "new Intl.PluralRules('en-US').resolvedOptions().pluralCategories.slice().sort().join() === 'one,other'",
    ),
    // Issue #523: what Boa 0.22 lacked.
    (
        "NumberFormat, currency",
        "new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }).format(1234.5) === '$1,234.50'",
    ),
    (
        "NumberFormat, currency in German",
        "new Intl.NumberFormat('de-DE', { style: 'currency', currency: 'EUR' }).format(1234.5) === '1.234,50\\u00a0\\u20ac'",
    ),
    (
        "NumberFormat, percent",
        "new Intl.NumberFormat('en-US', { style: 'percent' }).format(0.256) === '26%'",
    ),
    (
        "NumberFormat, unit",
        "new Intl.NumberFormat('en-US', { style: 'unit', unit: 'kilometer-per-hour' }).format(50) === '50 km/h'",
    ),
    (
        "NumberFormat, formatToParts",
        "new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }).formatToParts(1234.5).map(p => p.type + ':' + p.value).join('|') === 'currency:$|integer:1|group:,|integer:234|decimal:.|fraction:50'",
    ),
    (
        "DateTimeFormat, a numeric date",
        "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC' }).format(new Date(Date.UTC(2020, 0, 15, 12))) === '1/15/2020'",
    ),
    (
        "DateTimeFormat, a numeric date in German",
        "new Intl.DateTimeFormat('de-DE', { timeZone: 'UTC' }).format(new Date(Date.UTC(2020, 0, 15, 12))) === '15.1.2020'",
    ),
    (
        "toLocaleDateString",
        "new Date(Date.UTC(2020, 0, 15, 12)).toLocaleDateString('en-US', { timeZone: 'UTC' }) === '1/15/2020'",
    ),
    (
        "DateTimeFormat, formatToParts",
        "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC' }).formatToParts(new Date(Date.UTC(2020, 0, 15, 12))).map(p => p.type + ':' + p.value).join('|') === 'month:1|literal:/|day:15|literal:/|year:2020'",
    ),
    (
        "RelativeTimeFormat, numeric auto",
        "new Intl.RelativeTimeFormat('en', { numeric: 'auto' }).format(-1, 'day') === 'yesterday'",
    ),
    (
        "RelativeTimeFormat, plural",
        "new Intl.RelativeTimeFormat('en').format(3, 'hour') === 'in 3 hours'",
    ),
    (
        "RelativeTimeFormat, German",
        "new Intl.RelativeTimeFormat('de').format(-2, 'day') === 'vor 2 Tagen'",
    ),
    (
        "toLocaleString of an array",
        "['a', 'b'].toLocaleString() === 'a,b' && [1234.5, 2].toLocaleString('en-US') === '1,234.5,2'",
    ),
    (
        "DisplayNames, a region",
        "new Intl.DisplayNames('en', { type: 'region' }).of('US') === 'United States'",
    ),
    (
        "DisplayNames, a language in German",
        "new Intl.DisplayNames(['de'], { type: 'language' }).of('fr') === 'Franz\\u00f6sisch'",
    ),
    (
        "DisplayNames, a currency and a script",
        "new Intl.DisplayNames('en', { type: 'currency' }).of('EUR') === 'Euro' && new Intl.DisplayNames('en', { type: 'script' }).of('Latn') === 'Latin'",
    ),
    (
        "DisplayNames, a code without a name",
        "new Intl.DisplayNames('en', { type: 'region' }).of('XY') === 'XY' && new Intl.DisplayNames('en', { type: 'region', fallback: 'none' }).of('XY') === undefined",
    ),
    (
        "DisplayNames, a code whose conversion writes to the object",
        "(() => { const names = new Intl.DisplayNames('en', { type: 'region' }); return names.of({ toString() { names.x = 1; return 'US'; } }) === 'United States'; })()",
    ),
    (
        "DurationFormat, the test of a page",
        "'DurationFormat' in Intl",
    ),
    (
        "DurationFormat, short and long",
        "new Intl.DurationFormat('en').format({ hours: 1, minutes: 30 }) === '1 hr, 30 min' && new Intl.DurationFormat('en', { style: 'long' }).format({ hours: 1, minutes: 30 }) === '1 hour, 30 minutes'",
    ),
    (
        "DurationFormat, digital",
        "new Intl.DurationFormat('en', { style: 'digital' }).format({ hours: 1, minutes: 2, seconds: 3 }) === '1:02:03'",
    ),
    // Other parts of the locale data.
    (
        "Collator",
        "new Intl.Collator('sv').compare('\\u00e4', 'z') > 0 && new Intl.Collator('de').compare('\\u00e4', 'z') < 0",
    ),
    (
        "case mapping of a locale",
        "'I'.toLocaleLowerCase('tr') === '\\u0131' && 'i'.toLocaleUpperCase('tr') === '\\u0130'",
    ),
    (
        "normalize",
        "'\\u1E9B\\u0323'.normalize('NFC').length === 2 && '\\u1E9B\\u0323'.normalize('NFKD').length === 3",
    ),
    (
        "supportedLocalesOf",
        "Intl.NumberFormat.supportedLocalesOf(['en-US', 'xx-YY']).join() === 'en-US'",
    ),
    // Issue #525: a format with a time threw a `RangeError` for Traditional Chinese on Boa (the bundled data had a
    // form that ICU4X 2.1 cannot read). The text has AM and PM (the characters U+4E0A U+5348, not the flexible day
    // period of CLDR 48 that gives U+51CC U+6668 for 3 o'clock), and an ordinary space between the date and the time
    // (CLDR 48 has a thin space, U+2009, for these locales; V8 gives it, SpiderMonkey does not).
    (
        "toLocaleString, zh-TW",
        "new Date(Date.UTC(2020, 11, 20, 3, 23, 16)).toLocaleString('zh-TW', { timeZone: 'UTC' }) === '2020/12/20 \\u4e0a\\u53483:23:16'",
    ),
    (
        "toLocaleString, zh-HK",
        "new Date(Date.UTC(2020, 11, 20, 3, 23, 16)).toLocaleString('zh-HK', { timeZone: 'UTC' }) === '20/12/2020 \\u4e0a\\u53483:23:16'",
    ),
    (
        "toLocaleTimeString, zh-TW",
        "new Date(Date.UTC(2020, 11, 20, 15, 4, 5)).toLocaleTimeString('zh-TW', { timeZone: 'UTC' }) === '\\u4e0b\\u53483:04:05'",
    ),
    (
        "DateTimeFormat, hour and minute, zh-Hant",
        "new Intl.DateTimeFormat('zh-Hant', { hour: 'numeric', minute: 'numeric', timeZone: 'UTC' }).format(new Date(Date.UTC(2020, 11, 20, 3, 23, 16))) === '\\u4e0a\\u53483:23'",
    ),
    (
        "DateTimeFormat, hour, zh-TW",
        "new Intl.DateTimeFormat('zh-TW', { hour: 'numeric', timeZone: 'UTC' }).format(new Date(Date.UTC(2020, 11, 20, 3, 23, 16))) === '\\u4e0a\\u53483\\u6642'",
    ),
    (
        "DateTimeFormat, hour, German",
        "new Intl.DateTimeFormat('de-AT', { hour: 'numeric', timeZone: 'UTC' }).format(new Date(Date.UTC(2020, 11, 20, 3, 23, 16))) === '03 Uhr'",
    ),
    // Issue #525, a weekday with a time: the patterns of Traditional Chinese had a literal B (`星期日B3:23`) and
    // the formatter of a weekday and an hour panicked (debug) for them. The lines are the weekday (short and long) with an
    // hour, with an hour and a minute, and with seconds, at 3:23:16 and 15:04:05.
    (
        "weekday and time, zh-TW",
        "[[{weekday:'short',hour:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'short',hour:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 0, '\\u661f\\u671f\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 1, '\\u661f\\u671f\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483:23'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483:04'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 0, '\\u661f\\u671f\\u65e5\\u4e0a\\u53483:23'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 1, '\\u661f\\u671f\\u4e09\\u4e0b\\u53483:04'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483:23:16'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483:04:05']].every(([options, date, text]) => new Intl.DateTimeFormat('zh-TW', { ...options, timeZone: 'UTC' }).format(date === 0 ? Date.UTC(2020, 11, 20, 3, 23, 16) : Date.UTC(2020, 0, 15, 15, 4, 5)) === text)",
    ),
    (
        "weekday and time, zh-Hant",
        "[[{weekday:'short',hour:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'short',hour:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 0, '\\u661f\\u671f\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 1, '\\u661f\\u671f\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483:23'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483:04'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 0, '\\u661f\\u671f\\u65e5\\u4e0a\\u53483:23'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 1, '\\u661f\\u671f\\u4e09\\u4e0b\\u53483:04'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483:23:16'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483:04:05']].every(([options, date, text]) => new Intl.DateTimeFormat('zh-Hant', { ...options, timeZone: 'UTC' }).format(date === 0 ? Date.UTC(2020, 11, 20, 3, 23, 16) : Date.UTC(2020, 0, 15, 15, 4, 5)) === text)",
    ),
    (
        "weekday and time, zh-Hant-MY",
        "[[{weekday:'short',hour:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'short',hour:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 0, '\\u661f\\u671f\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 1, '\\u661f\\u671f\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483:23'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483:04'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 0, '\\u661f\\u671f\\u65e5\\u4e0a\\u53483:23'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 1, '\\u661f\\u671f\\u4e09\\u4e0b\\u53483:04'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483:23:16'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483:04:05']].every(([options, date, text]) => new Intl.DateTimeFormat('zh-Hant-MY', { ...options, timeZone: 'UTC' }).format(date === 0 ? Date.UTC(2020, 11, 20, 3, 23, 16) : Date.UTC(2020, 0, 15, 15, 4, 5)) === text)",
    ),
    (
        "weekday and time, zh-HK",
        "[[{weekday:'short',hour:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'short',hour:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 0, '\\u661f\\u671f\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 1, '\\u661f\\u671f\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 0, '\\u9031\\u65e5 \\u4e0a\\u53483:23'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 1, '\\u9031\\u4e09 \\u4e0b\\u53483:04'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 0, '\\u661f\\u671f\\u65e5 \\u4e0a\\u53483:23'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 1, '\\u661f\\u671f\\u4e09 \\u4e0b\\u53483:04'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 0, '\\u9031\\u65e5 \\u4e0a\\u53483:23:16'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 1, '\\u9031\\u4e09 \\u4e0b\\u53483:04:05']].every(([options, date, text]) => new Intl.DateTimeFormat('zh-HK', { ...options, timeZone: 'UTC' }).format(date === 0 ? Date.UTC(2020, 11, 20, 3, 23, 16) : Date.UTC(2020, 0, 15, 15, 4, 5)) === text)",
    ),
    (
        "weekday and time, zh-MO",
        "[[{weekday:'short',hour:'numeric'}, 0, '\\u9031\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'short',hour:'numeric'}, 1, '\\u9031\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 0, '\\u661f\\u671f\\u65e5\\u4e0a\\u53483\\u6642'], [{weekday:'long',hour:'numeric'}, 1, '\\u661f\\u671f\\u4e09\\u4e0b\\u53483\\u6642'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 0, '\\u9031\\u65e5 \\u4e0a\\u53483:23'], [{weekday:'short',hour:'numeric',minute:'numeric'}, 1, '\\u9031\\u4e09 \\u4e0b\\u53483:04'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 0, '\\u661f\\u671f\\u65e5 \\u4e0a\\u53483:23'], [{weekday:'long',hour:'numeric',minute:'numeric'}, 1, '\\u661f\\u671f\\u4e09 \\u4e0b\\u53483:04'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 0, '\\u9031\\u65e5 \\u4e0a\\u53483:23:16'], [{weekday:'short',hour:'numeric',minute:'numeric',second:'numeric'}, 1, '\\u9031\\u4e09 \\u4e0b\\u53483:04:05']].every(([options, date, text]) => new Intl.DateTimeFormat('zh-MO', { ...options, timeZone: 'UTC' }).format(date === 0 ? Date.UTC(2020, 11, 20, 3, 23, 16) : Date.UTC(2020, 0, 15, 15, 4, 5)) === text)",
    ),
    // Issue #526: the smaller differences. A value that is missing must not stop a script.
    (
        "NumberFormat, NaN and the infinities",
        "[NaN, Infinity, -Infinity].map(n => new Intl.NumberFormat('en-US').format(n)).join(' ') === 'NaN \\u221e -\\u221e'",
    ),
    (
        "NumberFormat, a missing price",
        "Number(undefined).toLocaleString('en-US', { style: 'currency', currency: 'USD' }) === '$NaN'",
    ),
    (
        "NumberFormat, NaN in Russian",
        "new Intl.NumberFormat('ru-RU').format(NaN) === '\\u043d\\u0435\\u00a0\\u0447\\u0438\\u0441\\u043b\\u043e'",
    ),
    (
        "DateTimeFormat, hour12 false",
        "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', hour: 'numeric', minute: 'numeric', hour12: false }).format(Date.UTC(2020, 0, 15, 21, 4)) === '21:04'",
    ),
    (
        "DateTimeFormat, hourCycle",
        "(() => { const f = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', hour: 'numeric', minute: 'numeric', hourCycle: 'h23' }); return f.format(Date.UTC(2020, 0, 15, 21, 4)) === '21:04' && f.resolvedOptions().hourCycle === 'h23'; })()",
    ),
    (
        "DateTimeFormat, hour12 true where the locale writes 24 hours",
        "new Intl.DateTimeFormat('en-GB', { timeZone: 'UTC', hour: 'numeric', minute: 'numeric', hour12: true }).format(Date.UTC(2020, 0, 15, 21, 4)) === '9:04 pm'",
    ),
    (
        "DateTimeFormat, the hour cycle of the locale, named, with a weekday",
        "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', weekday: 'long', hour: 'numeric', minute: 'numeric', hour12: true }).format(Date.UTC(2020, 0, 15, 21, 4)) === 'Wednesday 9:04 PM'",
    ),
    (
        "DateTimeFormat, the calendar of Thailand",
        "(() => { const f = new Intl.DateTimeFormat('th-TH', { timeZone: 'UTC' }); return f.resolvedOptions().calendar === 'buddhist' && f.format(Date.UTC(2020, 0, 15, 12)) === '15/1/2563'; })()",
    ),
    (
        "DateTimeFormat, the calendar of Iran",
        "new Intl.DateTimeFormat('fa-IR', { timeZone: 'UTC' }).resolvedOptions().calendar === 'persian'",
    ),
    (
        "DateTimeFormat, the era",
        "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', era: 'short', year: 'numeric', month: 'numeric', day: 'numeric' }).format(Date.UTC(2020, 0, 15, 12)) === '1/15/2020 AD'",
    ),
    (
        "DateTimeFormat, a two-digit year",
        "new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', year: '2-digit' }).format(Date.UTC(2020, 0, 15, 12)) === '20'",
    ),
    // Issue #2659: the locale that a page reads back keeps its region. `Intl.Collator` has ICU's shorter list of
    // locales, so that it gives `de`.
    (
        "resolvedOptions, the region of the locale",
        "['NumberFormat', 'DateTimeFormat', 'PluralRules', 'ListFormat', 'RelativeTimeFormat', 'Segmenter', 'DurationFormat', 'DisplayNames']\
         .every(name => ['de-DE', 'es-ES', 'fa-IR', 'hi-IN', 'my-MM'].every(locale => new Intl[name](locale, name === 'DisplayNames' ? { type: 'region' } : {}).resolvedOptions().locale === locale))",
    ),
    (
        "resolvedOptions, the region of the locale of a Collator",
        "new Intl.Collator('de-DE').resolvedOptions().locale === 'de' && new Intl.Collator('de-AT').resolvedOptions().locale === 'de-AT'",
    ),
    (
        "resolvedOptions, a region that the language does not have",
        "new Intl.NumberFormat('de-US').resolvedOptions().locale === 'de'",
    ),
    (
        "supportedLocalesOf, regions",
        "['NumberFormat', 'DateTimeFormat', 'Collator', 'PluralRules', 'ListFormat', 'RelativeTimeFormat', 'Segmenter', 'DurationFormat', 'DisplayNames']\
         .every(name => Intl[name].supportedLocalesOf(['de-DE', 'und', 'de-US', 'xx-YY']).join() === 'de-DE,de-US')",
    ),
    (
        "NumberFormat, the formats of a region",
        "['de-AT', 'de-CH', 'en-IN', 'pt-PT', 'es-MX'].map(locale => new Intl.NumberFormat(locale).format(1234567.5).replace(/\\u00a0/g, ' ').replace(/\\u2019/g, \"'\")).join('|') === \"1 234 567,5|1'234'567.5|12,34,567.5|1 234 567,5|1,234,567.5\"",
    ),
    (
        "DateTimeFormat, the digits of Egypt",
        "(() => { const f = new Intl.DateTimeFormat('ar-EG', { timeZone: 'UTC' }); return f.resolvedOptions().numberingSystem === 'arab' && f.format(Date.UTC(2026, 2, 5)) === '\\u0665\\u200f/\\u0663\\u200f/\\u0662\\u0660\\u0662\\u0666'; })()",
    ),
    (
        "DateTimeFormat, numberingSystem",
        "(() => { const f = new Intl.DateTimeFormat('ar-EG', { timeZone: 'UTC', numberingSystem: 'latn' }); return f.resolvedOptions().numberingSystem === 'latn' && f.format(Date.UTC(2026, 2, 5)) === '5\\u200f/3\\u200f/2026'; })()",
    ),
    (
        "NumberFormat, the percent sign of Egypt",
        "new Intl.NumberFormat('ar-EG', { style: 'percent' }).format(0.25) === '\\u0662\\u0665\\u066a\\u061c'",
    ),
    // Two of the three calls of issue #619. The third, a year or a month with a time and no day, still throws on Boa.
    (
        "DateTimeFormat, hourCycle h24",
        "(() => { const f = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', hour: '2-digit', minute: '2-digit', hourCycle: 'h24' }); return f.format(Date.UTC(2026, 2, 5, 0, 4)) === '24:04' && f.format(Date.UTC(2026, 2, 5, 12, 4)) === '12:04' && f.resolvedOptions().hourCycle === 'h24'; })()",
    ),
    (
        "DateTimeFormat, an unknown calendar is the locale's",
        "[['de-DE', 'gregory', '5.3.2026'], ['th-TH', 'buddhist', '5/3/2569']].every(([locale, calendar, text]) => { const f = new Intl.DateTimeFormat(locale + '-u-ca-nonsense', { timeZone: 'UTC', calendar: 'nonsense' }); return f.resolvedOptions().calendar === calendar && f.format(Date.UTC(2026, 2, 5)) === text; })",
    ),
];

/// Runs `code` in `global`; `Ok` with what it gave if it is a boolean, `Err` if it threw or gave another value.
fn truth_of(cx: &mut JSContext, global: HandleObject, code: &str) -> Result<bool, &'static str> {
    rooted!(&in(cx) let mut value = UndefinedValue());
    let options = CompileOptionsWrapper::new(cx, CString::new("intl").expect("no nul"), 1);
    if evaluate_script(cx, global, code, value.handle_mut(), options).is_err() {
        // SAFETY: a live context; the error is not wanted.
        unsafe { js::rust::wrappers2::JS_ClearPendingException(cx) };
        return Err("threw");
    }
    let value = value.get();
    if value.is_boolean() {
        Ok(value.to_boolean())
    } else {
        Err("gave something that is not a boolean")
    }
}

fn intl(cx: &mut JSContext) {
    let current = CurrentRealm::assert(cx).global().get();
    rooted!(&in(cx) let global = current);
    let mut failed = Vec::new();
    for (name, code) in CHECKS {
        match truth_of(cx, global.handle(), code) {
            Ok(true) => {},
            Ok(false) => failed.push(format!("{name}: false")),
            Err(why) => failed.push(format!("{name}: {why}")),
        }
    }
    assert!(failed.is_empty(), "lines that failed: {failed:#?}");
}

#[test]
fn the_calls_that_the_target_sites_make_of_intl() {
    preck_js_check::run(intl);
}
