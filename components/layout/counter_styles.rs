/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Counter styles: the predefined ones, those of `@counter-style` and `symbols()`.
//! <https://drafts.csswg.org/css-counter-styles-3/>
//!
//! Names are looked up in the style sheets of the document; those of shadow trees are
//! not looked at.

use smallvec::{SmallVec, smallvec};
use style::Atom;
use style::context::SharedStyleContext;
use style::counter_style::{
    CounterBound, CounterRange, CounterStyle, CounterStyleRule, Symbol, SymbolsType, System,
};
use style::stylesheets::Origin;

/// The longest run of one symbol that a representation has before the fallback style is used.
const MAX_SYMBOL_REPEATS: usize = 100;
/// The longest chain of `extends` or `fallback` that is followed.
const MAX_CHAIN: usize = 32;

#[derive(Clone)]
enum Algorithm<'a> {
    Cyclic(Vec<&'a str>),
    Numeric(Vec<&'a str>),
    Alphabetic(Vec<&'a str>),
    Symbolic(Vec<&'a str>),
    /// The value of the first symbol.
    Fixed(i32, Vec<&'a str>),
    Additive(Vec<(u32, &'a str)>),
    /// A numeric system whose ten digits follow each other in Unicode.
    Digits(char),
    Chinese(&'static Chinese),
    Ethiopic,
}

#[derive(Clone, Copy)]
enum Range<'a> {
    Auto,
    Between(i32, i32),
    Any(&'a [CounterRange]),
}

#[derive(Clone)]
struct Style<'a> {
    algorithm: Algorithm<'a>,
    negative: (&'a str, &'a str),
    prefix: &'a str,
    suffix: &'a str,
    range: Range<'a>,
    pad: (usize, &'a str),
    /// `None` is `decimal`.
    fallback: Option<Atom>,
}

impl<'a> Style<'a> {
    fn new(algorithm: Algorithm<'a>) -> Self {
        Style {
            algorithm,
            negative: ("-", ""),
            prefix: "",
            suffix: ". ",
            range: Range::Auto,
            pad: (0, ""),
            fallback: None,
        }
    }

    fn suffix(mut self, suffix: &'a str) -> Self {
        self.suffix = suffix;
        self
    }

    fn range(mut self, from: i32, to: i32) -> Self {
        self.range = Range::Between(from, to);
        self
    }

    fn apply(&mut self, rule: &'a CounterStyleRule) {
        let descriptors = rule.descriptors();
        if let Some(negative) = &descriptors.negative {
            self.negative = (
                symbol_str(&negative.0),
                negative.1.as_ref().map_or("", symbol_str),
            );
        }
        if let Some(prefix) = &descriptors.prefix {
            self.prefix = symbol_str(prefix);
        }
        if let Some(suffix) = &descriptors.suffix {
            self.suffix = symbol_str(suffix);
        }
        if let Some(range) = &descriptors.range {
            self.range = match &*range.0 {
                [] => Range::Auto,
                ranges => Range::Any(ranges),
            };
        }
        if let Some(pad) = &descriptors.pad {
            let length = pad.0.resolve().unwrap_or(0).max(0) as usize;
            self.pad = (length, symbol_str(&pad.1));
        }
        if let Some(fallback) = &descriptors.fallback {
            self.fallback = Some((fallback.0).0.clone());
        }
    }

    fn in_range(&self, value: i32) -> bool {
        match self.range {
            Range::Auto => match self.algorithm {
                Algorithm::Alphabetic(_) | Algorithm::Symbolic(_) | Algorithm::Ethiopic => {
                    value >= 1
                },
                Algorithm::Additive(_) => value >= 0,
                Algorithm::Chinese(_) => (-9999..=9999).contains(&value),
                _ => true,
            },
            Range::Between(from, to) => (from..=to).contains(&value),
            Range::Any(ranges) => ranges.iter().any(|range| {
                let bound = |bound: &CounterBound, infinite| match bound {
                    CounterBound::Integer(integer) => integer.resolve().unwrap_or(infinite),
                    CounterBound::Infinite => infinite,
                };
                (bound(&range.start, i32::MIN)..=bound(&range.end, i32::MAX)).contains(&value)
            }),
        }
    }

    /// <https://drafts.csswg.org/css-counter-styles-3/#generate-a-counter>, without the
    /// fallback: `None` where this style cannot write the value.
    fn represent(&self, value: i32) -> Option<String> {
        if !self.in_range(value) {
            return None;
        }
        let negative =
            value < 0 && !matches!(self.algorithm, Algorithm::Cyclic(_) | Algorithm::Fixed(..));
        // Only the systems with a negative sign are given the absolute value.
        let absolute = value.unsigned_abs();
        let mut text = match &self.algorithm {
            Algorithm::Cyclic(symbols) => {
                let count = symbols.len() as i64;
                let index = (i64::from(value) - 1).checked_rem_euclid(count)?;
                symbols[index as usize].to_owned()
            },
            Algorithm::Fixed(first, symbols) => {
                let index = usize::try_from(i64::from(value) - i64::from(*first)).ok()?;
                symbols.get(index)?.to_string()
            },
            Algorithm::Numeric(digits) => numeric(absolute, digits)?,
            Algorithm::Alphabetic(letters) => alphabetic(absolute, letters)?,
            Algorithm::Symbolic(symbols) => {
                let count = symbols.len() as u32;
                let index = absolute.checked_sub(1)?;
                let repeats = index.checked_div(count)? as usize + 1;
                if repeats > MAX_SYMBOL_REPEATS {
                    return None;
                }
                symbols[(index % count) as usize].repeat(repeats)
            },
            Algorithm::Additive(tuples) => additive(absolute, tuples)?,
            Algorithm::Digits(zero) => digits_from(absolute, *zero),
            Algorithm::Chinese(characters) => characters.write(absolute)?,
            Algorithm::Ethiopic => ethiopic(absolute),
        };

        let (length, symbol) = self.pad;
        let mut used = text.chars().count();
        if negative {
            used += self.negative.0.chars().count() + self.negative.1.chars().count();
        }
        let padding = length.saturating_sub(used);
        if padding > MAX_SYMBOL_REPEATS {
            return None;
        }
        if padding > 0 {
            text.insert_str(0, &symbol.repeat(padding));
        }
        if negative {
            text.insert_str(0, self.negative.0);
            text.push_str(self.negative.1);
        }
        Some(text)
    }
}

fn symbol_str(symbol: &Symbol) -> &str {
    match symbol {
        Symbol::String(string) => string,
        Symbol::Ident(ident) => &ident.0,
    }
}

/// A numeric system: the digits of `value`, the first of `digits` being zero.
fn numeric(value: u32, digits: &[&str]) -> Option<String> {
    let base = u32::try_from(digits.len()).ok().filter(|base| *base > 1)?;
    let mut rest = value;
    let mut result = Vec::new();
    loop {
        result.push(digits[(rest % base) as usize]);
        rest /= base;
        if rest == 0 {
            break;
        }
    }
    Some(result.into_iter().rev().collect())
}

fn digits_from(value: u32, zero: char) -> String {
    value
        .to_string()
        .chars()
        .map(|digit| {
            digit
                .to_digit(10)
                .and_then(|digit| char::from_u32(zero as u32 + digit))
                .unwrap_or(digit)
        })
        .collect()
}

/// An alphabetic system (a, b, …, z, aa, …), which has no zero.
fn alphabetic(value: u32, letters: &[&str]) -> Option<String> {
    let count = u32::try_from(letters.len())
        .ok()
        .filter(|count| *count > 1)?;
    let mut rest = Some(value).filter(|value| *value > 0)?;
    let mut result = Vec::new();
    while rest > 0 {
        rest -= 1;
        result.push(letters[(rest % count) as usize]);
        rest /= count;
    }
    Some(result.into_iter().rev().collect())
}

/// <https://drafts.csswg.org/css-counter-styles-3/#additive-system>
fn additive(value: u32, tuples: &[(u32, &str)]) -> Option<String> {
    if value == 0 {
        return tuples
            .iter()
            .find(|(weight, _)| *weight == 0)
            .map(|(_, symbol)| symbol.to_string());
    }
    let mut rest = value;
    let mut total = 0;
    let mut result = String::new();
    for &(weight, symbol) in tuples {
        if weight == 0 || weight > rest {
            continue;
        }
        let repeats = (rest / weight) as usize;
        total += repeats;
        if total > MAX_SYMBOL_REPEATS {
            return None;
        }
        result.push_str(&symbol.repeat(repeats));
        rest %= weight;
        if rest == 0 {
            return Some(result);
        }
    }
    None
}

/// The characters of a long-hand Chinese style.
struct Chinese {
    digits: [char; 10],
    /// For tens, hundreds and thousands.
    markers: [char; 3],
    informal: bool,
}

const SIMP_CHINESE: Chinese = Chinese {
    digits: ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'],
    markers: ['十', '百', '千'],
    informal: true,
};
const SIMP_CHINESE_FORMAL: Chinese = Chinese {
    digits: ['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖'],
    markers: ['拾', '佰', '仟'],
    informal: false,
};
const TRAD_CHINESE_FORMAL: Chinese = Chinese {
    digits: ['零', '壹', '貳', '參', '肆', '伍', '陸', '柒', '捌', '玖'],
    markers: ['拾', '佰', '仟'],
    informal: false,
};

impl Chinese {
    /// <https://drafts.csswg.org/css-counter-styles-3/#limited-chinese>
    fn write(&self, value: u32) -> Option<String> {
        if value > 9999 {
            return None;
        }
        if value == 0 {
            return Some(self.digits[0].to_string());
        }
        let mut result = String::new();
        // A zero is written only once, and only if a digit follows it.
        let mut zero = false;
        for (position, unit) in [(3, 1000), (2, 100), (1, 10), (0, 1)] {
            let digit = (value / unit % 10) as usize;
            if digit == 0 {
                zero = !result.is_empty();
                continue;
            }
            if std::mem::take(&mut zero) {
                result.push(self.digits[0]);
            }
            if !(self.informal && position == 1 && (10..20).contains(&value)) {
                result.push(self.digits[digit]);
            }
            if position > 0 {
                result.push(self.markers[position - 1]);
            }
        }
        Some(result)
    }
}

/// <https://drafts.csswg.org/css-counter-styles-3/#ethiopic-numeric-counter-style>
fn ethiopic(value: u32) -> String {
    if value == 1 {
        return "\u{1369}".into();
    }
    let mut groups: SmallVec<[u32; 5]> = smallvec![];
    let mut rest = value;
    while rest > 0 {
        groups.push(rest % 100);
        rest /= 100;
    }
    let mut result = String::new();
    for (index, &group) in groups.iter().enumerate().rev() {
        let odd = index % 2 == 1;
        let leading = index + 1 == groups.len();
        if group != 0 && !(group == 1 && (leading || odd)) {
            // The tens from U+1372, the units from U+1369.
            for (digit, before_first) in [(group / 10, 0x1371), (group % 10, 0x1368)] {
                if digit > 0 {
                    result.extend(char::from_u32(before_first + digit));
                }
            }
        }
        if odd && group != 0 {
            result.push('\u{137B}');
        } else if !odd && index > 0 {
            result.push('\u{137C}');
        }
    }
    result
}

const ARMENIAN: &[(u32, &str)] = &[
    (9000, "Ք"),
    (8000, "Փ"),
    (7000, "Ւ"),
    (6000, "Ց"),
    (5000, "Ր"),
    (4000, "Տ"),
    (3000, "Վ"),
    (2000, "Ս"),
    (1000, "Ռ"),
    (900, "Ջ"),
    (800, "Պ"),
    (700, "Չ"),
    (600, "Ո"),
    (500, "Շ"),
    (400, "Ն"),
    (300, "Յ"),
    (200, "Մ"),
    (100, "Ճ"),
    (90, "Ղ"),
    (80, "Ձ"),
    (70, "Հ"),
    (60, "Կ"),
    (50, "Ծ"),
    (40, "Խ"),
    (30, "Լ"),
    (20, "Ի"),
    (10, "Ժ"),
    (9, "Թ"),
    (8, "Ը"),
    (7, "Է"),
    (6, "Զ"),
    (5, "Ե"),
    (4, "Դ"),
    (3, "Գ"),
    (2, "Բ"),
    (1, "Ա"),
];
const LOWER_ARMENIAN: &[(u32, &str)] = &[
    (9000, "ք"),
    (8000, "փ"),
    (7000, "ւ"),
    (6000, "ց"),
    (5000, "ր"),
    (4000, "տ"),
    (3000, "վ"),
    (2000, "ս"),
    (1000, "ռ"),
    (900, "ջ"),
    (800, "պ"),
    (700, "չ"),
    (600, "ո"),
    (500, "շ"),
    (400, "ն"),
    (300, "յ"),
    (200, "մ"),
    (100, "ճ"),
    (90, "ղ"),
    (80, "ձ"),
    (70, "հ"),
    (60, "կ"),
    (50, "ծ"),
    (40, "խ"),
    (30, "լ"),
    (20, "ի"),
    (10, "ժ"),
    (9, "թ"),
    (8, "ը"),
    (7, "է"),
    (6, "զ"),
    (5, "ե"),
    (4, "դ"),
    (3, "գ"),
    (2, "բ"),
    (1, "ա"),
];
const GEORGIAN: &[(u32, &str)] = &[
    (10000, "ჵ"),
    (9000, "ჰ"),
    (8000, "ჯ"),
    (7000, "ჴ"),
    (6000, "ხ"),
    (5000, "ჭ"),
    (4000, "წ"),
    (3000, "ძ"),
    (2000, "ც"),
    (1000, "ჩ"),
    (900, "შ"),
    (800, "ყ"),
    (700, "ღ"),
    (600, "ქ"),
    (500, "ფ"),
    (400, "ჳ"),
    (300, "ტ"),
    (200, "ს"),
    (100, "რ"),
    (90, "ჟ"),
    (80, "პ"),
    (70, "ო"),
    (60, "ჲ"),
    (50, "ნ"),
    (40, "მ"),
    (30, "ლ"),
    (20, "კ"),
    (10, "ი"),
    (9, "თ"),
    (8, "ჱ"),
    (7, "ზ"),
    (6, "ვ"),
    (5, "ე"),
    (4, "დ"),
    (3, "გ"),
    (2, "ბ"),
    (1, "ა"),
];
const HEBREW: &[(u32, &str)] = &[
    (10000, "י׳"),
    (9000, "ט׳"),
    (8000, "ח׳"),
    (7000, "ז׳"),
    (6000, "ו׳"),
    (5000, "ה׳"),
    (4000, "ד׳"),
    (3000, "ג׳"),
    (2000, "ב׳"),
    (1000, "א׳"),
    (400, "ת"),
    (300, "ש"),
    (200, "ר"),
    (100, "ק"),
    (90, "צ"),
    (80, "פ"),
    (70, "ע"),
    (60, "ס"),
    (50, "נ"),
    (40, "מ"),
    (30, "ל"),
    (20, "כ"),
    (19, "יט"),
    (18, "יח"),
    (17, "יז"),
    (16, "טז"),
    (15, "טו"),
    (10, "י"),
    (9, "ט"),
    (8, "ח"),
    (7, "ז"),
    (6, "ו"),
    (5, "ה"),
    (4, "ד"),
    (3, "ג"),
    (2, "ב"),
    (1, "א"),
];
const LOWER_ROMAN: &[(u32, &str)] = &[
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];
const UPPER_ROMAN: &[(u32, &str)] = &[
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];
const JAPANESE_INFORMAL: &[(u32, &str)] = &[
    (9000, "九千"),
    (8000, "八千"),
    (7000, "七千"),
    (6000, "六千"),
    (5000, "五千"),
    (4000, "四千"),
    (3000, "三千"),
    (2000, "二千"),
    (1000, "千"),
    (900, "九百"),
    (800, "八百"),
    (700, "七百"),
    (600, "六百"),
    (500, "五百"),
    (400, "四百"),
    (300, "三百"),
    (200, "二百"),
    (100, "百"),
    (90, "九十"),
    (80, "八十"),
    (70, "七十"),
    (60, "六十"),
    (50, "五十"),
    (40, "四十"),
    (30, "三十"),
    (20, "二十"),
    (10, "十"),
    (9, "九"),
    (8, "八"),
    (7, "七"),
    (6, "六"),
    (5, "五"),
    (4, "四"),
    (3, "三"),
    (2, "二"),
    (1, "一"),
    (0, "〇"),
];
const JAPANESE_FORMAL: &[(u32, &str)] = &[
    (9000, "九阡"),
    (8000, "八阡"),
    (7000, "七阡"),
    (6000, "六阡"),
    (5000, "伍阡"),
    (4000, "四阡"),
    (3000, "参阡"),
    (2000, "弐阡"),
    (1000, "壱阡"),
    (900, "九百"),
    (800, "八百"),
    (700, "七百"),
    (600, "六百"),
    (500, "伍百"),
    (400, "四百"),
    (300, "参百"),
    (200, "弐百"),
    (100, "壱百"),
    (90, "九拾"),
    (80, "八拾"),
    (70, "七拾"),
    (60, "六拾"),
    (50, "伍拾"),
    (40, "四拾"),
    (30, "参拾"),
    (20, "弐拾"),
    (10, "壱拾"),
    (9, "九"),
    (8, "八"),
    (7, "七"),
    (6, "六"),
    (5, "伍"),
    (4, "四"),
    (3, "参"),
    (2, "弐"),
    (1, "壱"),
    (0, "零"),
];
const KOREAN_HANGUL: &[(u32, &str)] = &[
    (9000, "구천"),
    (8000, "팔천"),
    (7000, "칠천"),
    (6000, "육천"),
    (5000, "오천"),
    (4000, "사천"),
    (3000, "삼천"),
    (2000, "이천"),
    (1000, "일천"),
    (900, "구백"),
    (800, "팔백"),
    (700, "칠백"),
    (600, "육백"),
    (500, "오백"),
    (400, "사백"),
    (300, "삼백"),
    (200, "이백"),
    (100, "일백"),
    (90, "구십"),
    (80, "팔십"),
    (70, "칠십"),
    (60, "육십"),
    (50, "오십"),
    (40, "사십"),
    (30, "삼십"),
    (20, "이십"),
    (10, "일십"),
    (9, "구"),
    (8, "팔"),
    (7, "칠"),
    (6, "육"),
    (5, "오"),
    (4, "사"),
    (3, "삼"),
    (2, "이"),
    (1, "일"),
    (0, "영"),
];
const KOREAN_HANJA_INFORMAL: &[(u32, &str)] = &[
    (9000, "九千"),
    (8000, "八千"),
    (7000, "七千"),
    (6000, "六千"),
    (5000, "五千"),
    (4000, "四千"),
    (3000, "三千"),
    (2000, "二千"),
    (1000, "千"),
    (900, "九百"),
    (800, "八百"),
    (700, "七百"),
    (600, "六百"),
    (500, "五百"),
    (400, "四百"),
    (300, "三百"),
    (200, "二百"),
    (100, "百"),
    (90, "九十"),
    (80, "八十"),
    (70, "七十"),
    (60, "六十"),
    (50, "五十"),
    (40, "四十"),
    (30, "三十"),
    (20, "二十"),
    (10, "十"),
    (9, "九"),
    (8, "八"),
    (7, "七"),
    (6, "六"),
    (5, "五"),
    (4, "四"),
    (3, "三"),
    (2, "二"),
    (1, "一"),
    (0, "零"),
];
const KOREAN_HANJA_FORMAL: &[(u32, &str)] = &[
    (9000, "九仟"),
    (8000, "八仟"),
    (7000, "七仟"),
    (6000, "六仟"),
    (5000, "五仟"),
    (4000, "四仟"),
    (3000, "參仟"),
    (2000, "貳仟"),
    (1000, "壹仟"),
    (900, "九百"),
    (800, "八百"),
    (700, "七百"),
    (600, "六百"),
    (500, "五百"),
    (400, "四百"),
    (300, "參百"),
    (200, "貳百"),
    (100, "壹百"),
    (90, "九拾"),
    (80, "八拾"),
    (70, "七拾"),
    (60, "六拾"),
    (50, "五拾"),
    (40, "四拾"),
    (30, "參拾"),
    (20, "貳拾"),
    (10, "壹拾"),
    (9, "九"),
    (8, "八"),
    (7, "七"),
    (6, "六"),
    (5, "五"),
    (4, "四"),
    (3, "參"),
    (2, "貳"),
    (1, "壹"),
    (0, "零"),
];

const LOWER_ALPHA: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPER_ALPHA: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER_GREEK: &str = "αβγδεζηθικλμνξοπρστυφχψω";
const HIRAGANA: &str = "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわゐゑをん";
const KATAKANA: &str = "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヰヱヲン";
const HIRAGANA_IROHA: &str = "いろはにほへとちりぬるをわかよたれそつねならむうゐのおくやまけふこえてあさきゆめみしゑひもせす";
const KATAKANA_IROHA: &str = "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセス";
const CJK_DECIMAL: &str = "〇一二三四五六七八九";
const EARTHLY_BRANCH: &str = "子丑寅卯辰巳午未申酉戌亥";
const HEAVENLY_STEM: &str = "甲乙丙丁戊己庚辛壬癸";

/// Each character of `text` as a symbol of its own.
fn characters(text: &str) -> Vec<&str> {
    text.char_indices()
        .map(|(start, character)| &text[start..start + character.len_utf8()])
        .collect()
}

fn decimal() -> Style<'static> {
    Style::new(Algorithm::Digits('0'))
}

/// <https://drafts.csswg.org/css-counter-styles-3/#predefined-counters>
fn predefined(name: &str) -> Option<Style<'static>> {
    let bullet = |symbol| Style::new(Algorithm::Cyclic(vec![symbol])).suffix(" ");
    let digits = |zero| Style::new(Algorithm::Digits(zero));
    let additive =
        |tuples: &[(u32, &'static str)]| Style::new(Algorithm::Additive(tuples.to_vec()));
    let alphabet = |letters| Style::new(Algorithm::Alphabetic(characters(letters)));
    let kana = |letters| alphabet(letters).suffix("、");
    let stem = |symbols| {
        let mut style = Style::new(Algorithm::Fixed(1, characters(symbols))).suffix("、");
        style.fallback = Some(Atom::from("cjk-decimal"));
        style
    };
    let long_hand = |mut style: Style<'static>, negative, suffix| {
        style.negative = (negative, "");
        style.fallback = Some(Atom::from("cjk-decimal"));
        style.range(-9999, 9999).suffix(suffix)
    };
    let japanese = |tuples| long_hand(additive(tuples), "マイナス", "、");
    let korean = |tuples| long_hand(additive(tuples), "마이너스 ", ", ");
    let chinese = |characters, negative| {
        long_hand(Style::new(Algorithm::Chinese(characters)), negative, "、")
    };

    Some(match name {
        "decimal" => decimal(),
        "decimal-leading-zero" => {
            let mut style = decimal();
            style.pad = (2, "0");
            style
        },
        "disc" => bullet("\u{2022}"),
        "circle" => bullet("\u{25E6}"),
        "square" => bullet("\u{25AA}"),
        "disclosure-open" => bullet("\u{25BE}"),
        // TODO: Use U+25C2 "◂" depending on the direction.
        "disclosure-closed" => bullet("\u{25B8}"),
        "arabic-indic" => digits('\u{660}'),
        "bengali" => digits('\u{9E6}'),
        "cambodian" | "khmer" => digits('\u{17E0}'),
        "devanagari" => digits('\u{966}'),
        "gujarati" => digits('\u{AE6}'),
        "gurmukhi" => digits('\u{A66}'),
        "kannada" => digits('\u{CE6}'),
        "lao" => digits('\u{ED0}'),
        "malayalam" => digits('\u{D66}'),
        "mongolian" => digits('\u{1810}'),
        "myanmar" => digits('\u{1040}'),
        "oriya" => digits('\u{B66}'),
        "persian" => digits('\u{6F0}'),
        "tamil" => digits('\u{BE6}'),
        "telugu" => digits('\u{C66}'),
        "thai" => digits('\u{E50}'),
        "tibetan" => digits('\u{F20}'),
        "cjk-decimal" => Style::new(Algorithm::Numeric(characters(CJK_DECIMAL)))
            .range(0, i32::MAX)
            .suffix("、"),
        "armenian" | "upper-armenian" => additive(ARMENIAN).range(1, 9999),
        "lower-armenian" => additive(LOWER_ARMENIAN).range(1, 9999),
        "georgian" => additive(GEORGIAN).range(1, 19999),
        "hebrew" => additive(HEBREW).range(1, 10999),
        "lower-roman" => additive(LOWER_ROMAN).range(1, 3999),
        "upper-roman" => additive(UPPER_ROMAN).range(1, 3999),
        "lower-alpha" | "lower-latin" => alphabet(LOWER_ALPHA),
        "upper-alpha" | "upper-latin" => alphabet(UPPER_ALPHA),
        "lower-greek" => alphabet(LOWER_GREEK),
        "hiragana" => kana(HIRAGANA),
        "hiragana-iroha" => kana(HIRAGANA_IROHA),
        "katakana" => kana(KATAKANA),
        "katakana-iroha" => kana(KATAKANA_IROHA),
        "cjk-earthly-branch" => stem(EARTHLY_BRANCH),
        "cjk-heavenly-stem" => stem(HEAVENLY_STEM),
        "japanese" | "japanese-informal" => japanese(JAPANESE_INFORMAL),
        "japanese-formal" => japanese(JAPANESE_FORMAL),
        "korean-hangul" | "korean-hangul-formal" => korean(KOREAN_HANGUL),
        "korean-hanja" | "korean-hanja-informal" => korean(KOREAN_HANJA_INFORMAL),
        "korean-hanja-formal" => korean(KOREAN_HANJA_FORMAL),
        "simp-chinese" | "simp-chinese-informal" => chinese(&SIMP_CHINESE, "负"),
        "simp-chinese-formal" => chinese(&SIMP_CHINESE_FORMAL, "负"),
        // The informal styles differ only in the sign.
        "trad-chinese" | "trad-chinese-informal" | "cjk-ideographic" => {
            chinese(&SIMP_CHINESE, "負")
        },
        "trad-chinese-formal" => chinese(&TRAD_CHINESE_FORMAL, "負"),
        "ethiopic-numeric" => Style::new(Algorithm::Ethiopic).suffix("/ "),
        _ => return None,
    })
}

/// The `@counter-style` rules that a lookup may find.
pub(crate) trait Rules<'a> {
    fn rule(&self, name: &Atom) -> Option<&'a CounterStyleRule>;
}

impl<'a> Rules<'a> for &'a SharedStyleContext<'_> {
    fn rule(&self, name: &Atom) -> Option<&'a CounterStyleRule> {
        let context: &'a SharedStyleContext<'_> = *self;
        // These names cannot be defined anew.
        if matches!(
            &**name,
            "decimal" | "disc" | "circle" | "square" | "disclosure-open" | "disclosure-closed"
        ) {
            return None;
        }
        [Origin::Author, Origin::User, Origin::UserAgent]
            .into_iter()
            .find_map(|wanted| {
                let (data, _) = context
                    .stylist
                    .iter_extra_data_origins()
                    .find(|(_, origin)| *origin == wanted)?;
                let rule = data.counter_styles.get(name)?;
                let guard = match wanted {
                    Origin::Author => context.guards.author,
                    Origin::User | Origin::UserAgent => context.guards.ua_or_user,
                };
                Some(rule.read_with(guard))
            })
    }
}

/// The style of this name, with what it `extends`. An unknown name is `decimal`.
fn resolve<'a>(rules: &impl Rules<'a>, name: &Atom) -> Style<'a> {
    let mut names: SmallVec<[Atom; 2]> = smallvec![name.clone()];
    let mut chain: SmallVec<[&'a CounterStyleRule; 2]> = smallvec![];
    let mut style = loop {
        let current = names.last().expect("Starts with one name");
        let Some(rule) = rules.rule(current) else {
            break predefined(current).unwrap_or_else(decimal);
        };
        chain.push(rule);
        let symbols = || {
            rule.descriptors()
                .symbols
                .as_ref()
                .map(|symbols| symbols.0.iter().map(symbol_str).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let algorithm = match rule.resolved_system() {
            System::Extends(other) => {
                // The styles of a cycle extend `decimal` instead.
                if let Some(start) = names.iter().position(|name| *name == other.0) {
                    chain.truncate(start + 1);
                    break decimal();
                }
                if names.len() == MAX_CHAIN {
                    break decimal();
                }
                names.push(other.0.clone());
                continue;
            },
            System::Cyclic => Algorithm::Cyclic(symbols()),
            System::Numeric => Algorithm::Numeric(symbols()),
            System::Alphabetic => Algorithm::Alphabetic(symbols()),
            System::Symbolic => Algorithm::Symbolic(symbols()),
            System::Fixed { first_symbol_value } => Algorithm::Fixed(
                first_symbol_value
                    .as_ref()
                    .and_then(|value| value.resolve())
                    .unwrap_or(1),
                symbols(),
            ),
            System::Additive => Algorithm::Additive(
                rule.descriptors()
                    .additive_symbols
                    .iter()
                    .flat_map(|symbols| symbols.0.iter())
                    .map(|tuple| {
                        let weight = tuple.weight.resolve().unwrap_or(0).max(0) as u32;
                        (weight, symbol_str(&tuple.symbol))
                    })
                    .collect(),
            ),
        };
        break Style::new(algorithm);
    };
    for rule in chain.into_iter().rev() {
        style.apply(rule);
    }
    style
}

/// The representation of `value` in `style`, or in its fallback, without prefix and suffix.
fn represent<'a>(rules: &impl Rules<'a>, name: &Atom, style: &Style<'a>, value: i32) -> String {
    if let Some(text) = style.represent(value) {
        return text;
    }
    let mut seen: SmallVec<[Atom; 2]> = smallvec![name.clone()];
    let mut fallback = style.fallback.clone();
    while let Some(name) = fallback {
        if seen.contains(&name) || seen.len() == MAX_CHAIN {
            break;
        }
        let style = resolve(rules, &name);
        if let Some(text) = style.represent(value) {
            return text;
        }
        fallback = style.fallback;
        seen.push(name);
    }
    value.to_string()
}

fn anonymous<'a>(ty: SymbolsType, symbols: &'a [Symbol]) -> Style<'a> {
    let symbols = symbols.iter().map(symbol_str).collect();
    Style::new(match ty {
        SymbolsType::Cyclic => Algorithm::Cyclic(symbols),
        SymbolsType::Numeric => Algorithm::Numeric(symbols),
        SymbolsType::Alphabetic => Algorithm::Alphabetic(symbols),
        SymbolsType::Symbolic => Algorithm::Symbolic(symbols),
        SymbolsType::Fixed => Algorithm::Fixed(1, symbols),
    })
    .suffix(" ")
}

/// What `counter()` and `counters()` write for `value`.
pub(crate) fn generate_counter_representation<'a>(
    rules: &impl Rules<'a>,
    counter_style: &CounterStyle,
    value: i32,
) -> String {
    match counter_style {
        CounterStyle::None => String::new(),
        CounterStyle::String(string) => string.to_string(),
        CounterStyle::Name(name) => represent(rules, &name.0, &resolve(rules, &name.0), value),
        CounterStyle::Symbols { ty, symbols } => anonymous(*ty, &symbols.0)
            .represent(value)
            .unwrap_or_else(|| value.to_string()),
    }
}

/// <https://drafts.csswg.org/css-lists/#marker-string>
pub(crate) fn marker_string<'a>(
    rules: &impl Rules<'a>,
    counter_style: &CounterStyle,
    value: i32,
) -> Option<String> {
    Some(match counter_style {
        CounterStyle::None => return None,
        CounterStyle::String(string) => string.to_string(),
        CounterStyle::Name(name) => {
            let style = resolve(rules, &name.0);
            let text = represent(rules, &name.0, &style, value);
            [style.prefix, &text, style.suffix].concat()
        },
        CounterStyle::Symbols { .. } => {
            generate_counter_representation(rules, counter_style, value) + " "
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoRules;

    impl Rules<'static> for NoRules {
        fn rule(&self, _: &Atom) -> Option<&'static CounterStyleRule> {
            None
        }
    }

    fn write(name: &str, value: i32) -> String {
        let name = Atom::from(name);
        represent(&NoRules, &name, &resolve(&NoRules, &name), value)
    }

    #[test]
    fn predefined_styles_write_as_the_standard_has_them() {
        for (name, value, text) in [
            ("armenian", 1, "Ա"),
            ("upper-armenian", 9999, "ՔՋՂԹ"),
            ("lower-armenian", 10000, "10000"),
            ("georgian", 19999, "ჵჰშჟთ"),
            ("hebrew", 15, "טו"),
            ("hebrew", 10999, "י׳תתקצט"),
            ("upper-roman", 3999, "MMMCMXCIX"),
            ("decimal-leading-zero", 5, "05"),
            // The sign counts to the width of the padding.
            ("decimal-leading-zero", -5, "-5"),
            ("simp-chinese-informal", 11, "十一"),
            ("simp-chinese-informal", 101, "一百零一"),
            ("simp-chinese-informal", 1010, "一千零一十"),
            ("simp-chinese-formal", 11, "壹拾壹"),
            ("trad-chinese-formal", -6001, "負陸仟零壹"),
            ("cjk-ideographic", 10000, "一〇〇〇〇"),
            ("japanese-informal", -11, "マイナス十一"),
            ("japanese-formal", 6001, "六阡壱"),
            ("korean-hangul-formal", 101, "일백일"),
            ("korean-hanja-formal", 6001, "六仟壹"),
            ("cjk-earthly-branch", 12, "亥"),
            ("cjk-earthly-branch", 13, "一三"),
            ("ethiopic-numeric", 1, "፩"),
            ("ethiopic-numeric", 100, "፻"),
            ("ethiopic-numeric", 78010092, "፸፰፻፩፼፺፪"),
            ("no-such-style", 7, "7"),
        ] {
            assert_eq!(write(name, value), text, "{name} {value}");
        }
    }
}
