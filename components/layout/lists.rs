/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use style::counter_style::{CounterStyle, Symbol, SymbolsType};
use style::properties::longhands::list_style_type::computed_value::T as ListStyleType;
use style::values::computed::Image;
use style::values::generics::counters::Content;
use stylo_atoms::atom;

use crate::context::LayoutContext;
use crate::counters::no_counter_values;
use crate::dom::NodeExt;
use crate::dom_traversal::{
    NodeAndStyleInfo, PseudoElementContentItem, generate_pseudo_element_content,
};
use crate::replaced::ReplacedContents;

/// <https://drafts.csswg.org/css-lists/#content-property>
pub(crate) fn make_marker<'dom>(
    context: &LayoutContext,
    info: &NodeAndStyleInfo<'dom>,
) -> Option<(NodeAndStyleInfo<'dom>, Vec<PseudoElementContentItem>)> {
    let marker_info =
        info.with_pseudo_element(context, style::selector_parser::PseudoElement::Marker)?;
    let style = &marker_info.style;
    let list_style = style.get_list();

    // https://drafts.csswg.org/css-lists/#marker-image
    let marker_image = || match &list_style.list_style_image {
        Image::Url(url) => Some(vec![
            PseudoElementContentItem::Replaced(ReplacedContents::from_image_url(
                marker_info.node,
                context,
                url,
            )?),
            PseudoElementContentItem::Text(" ".into()),
        ]),
        // XXX: Non-None image types unimplemented.
        Image::ImageSet(..) |
        Image::Gradient(..) |
        Image::Image(..) |
        Image::CrossFade(..) |
        Image::PaintWorklet(..) |
        Image::None => None,
        Image::LightDark(..) => unreachable!("light-dark() should be disabled"),
    };

    let content = match &marker_info.style.get_counters().content {
        Content::Items(_) => generate_pseudo_element_content(&marker_info, context),
        Content::None => return None,
        Content::Normal => marker_image().or_else(|| {
            let value = marker_info
                .node
                .shown_counters()
                .and_then(|values| values.first()?.last().copied())
                .unwrap_or_else(|| no_counter_values()[0]);
            Some(vec![PseudoElementContentItem::Text(marker_string(
                &list_style.list_style_type,
                value,
            )?)])
        })?,
    };

    Some((marker_info, content))
}

fn symbol_to_string(symbol: &Symbol) -> &str {
    match symbol {
        Symbol::String(string) => string,
        Symbol::Ident(ident) => &ident.0,
    }
}

/// The longest run of one symbol that a `symbolic` counter style writes before it gives up.
const MAX_SYMBOL_REPEATS: usize = 100;

/// A numeric system: the digits of `value`, the first of `digits` being zero.
fn numeric(value: i32, digits: &[&str]) -> String {
    let base = digits.len() as u32;
    let mut rest = value.unsigned_abs();
    let mut result = Vec::new();
    loop {
        result.push(digits[(rest % base) as usize]);
        rest /= base;
        if rest == 0 {
            break;
        }
    }
    if value < 0 {
        result.push("-");
    }
    result.into_iter().rev().collect()
}

/// A numeric system whose ten digits follow each other in Unicode.
fn digits_from(value: i32, zero: char) -> String {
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
fn alphabetic(value: i32, letters: &[&str]) -> Option<String> {
    let mut rest = u32::try_from(value).ok().filter(|value| *value > 0)?;
    let mut result = Vec::new();
    while rest > 0 {
        rest -= 1;
        result.push(letters[rest as usize % letters.len()]);
        rest /= letters.len() as u32;
    }
    Some(result.into_iter().rev().collect())
}

fn alphabet(value: i32, letters: &str) -> Option<String> {
    let letters: Vec<&str> = letters
        .char_indices()
        .map(|(start, letter)| &letters[start..start + letter.len_utf8()])
        .collect();
    alphabetic(value, &letters)
}

fn roman(value: i32) -> Option<String> {
    if !(1..=3999).contains(&value) {
        return None;
    }
    let mut rest = value;
    let mut result = String::new();
    for (weight, numeral) in [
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
    ] {
        while rest >= weight {
            result.push_str(numeral);
            rest -= weight;
        }
    }
    Some(result)
}

/// <https://drafts.csswg.org/css-counter-styles-3/#generate-a-counter>
pub(crate) fn generate_counter_representation(counter_style: &CounterStyle, value: i32) -> String {
    // Values outside the range of a style are written in `decimal`.
    let decimal = || value.to_string();
    match counter_style {
        CounterStyle::None => String::new(),
        CounterStyle::String(string) => string.to_string(),
        CounterStyle::Name(name) => match name.0 {
            atom!("disc") => "\u{2022}".into(),            /* "•" */
            atom!("circle") => "\u{25E6}".into(),          /* "◦" */
            atom!("square") => "\u{25AA}".into(),          /* "▪" */
            atom!("disclosure-open") => "\u{25BE}".into(), /* "▾" */
            // TODO: Use U+25C2 "◂" depending on the direction.
            atom!("disclosure-closed") => "\u{25B8}".into(), /* "▸" */
            atom!("decimal-leading-zero") => format!("{value:02}"),
            atom!("lower-alpha") | atom!("lower-latin") => {
                alphabet(value, "abcdefghijklmnopqrstuvwxyz").unwrap_or_else(decimal)
            },
            atom!("upper-alpha") | atom!("upper-latin") => {
                alphabet(value, "ABCDEFGHIJKLMNOPQRSTUVWXYZ").unwrap_or_else(decimal)
            },
            atom!("lower-greek") => {
                alphabet(value, "αβγδεζηθικλμνξοπρστυφχψω").unwrap_or_else(decimal)
            },
            atom!("hiragana") => alphabet(
                value,
                "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわゐゑをん",
            )
            .unwrap_or_else(decimal),
            atom!("katakana") => alphabet(
                value,
                "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヰヱヲン",
            )
            .unwrap_or_else(decimal),
            atom!("hiragana-iroha") => alphabet(
                value,
                "いろはにほへとちりぬるをわかよたれそつねならむうゐのおくやまけふこえてあさきゆめみしゑひもせす",
            )
            .unwrap_or_else(decimal),
            atom!("katakana-iroha") => alphabet(
                value,
                "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセス",
            )
            .unwrap_or_else(decimal),
            atom!("lower-roman") => roman(value).unwrap_or_else(decimal),
            atom!("upper-roman") => roman(value)
                .map(|numeral| numeral.to_ascii_uppercase())
                .unwrap_or_else(decimal),
            atom!("cjk-decimal") if value >= 0 => numeric(
                value,
                &["〇", "一", "二", "三", "四", "五", "六", "七", "八", "九"],
            ),
            atom!("arabic-indic") => digits_from(value, '\u{660}'),
            atom!("bengali") => digits_from(value, '\u{9E6}'),
            atom!("cambodian") | atom!("khmer") => digits_from(value, '\u{17E0}'),
            atom!("devanagari") => digits_from(value, '\u{966}'),
            atom!("gujarati") => digits_from(value, '\u{AE6}'),
            atom!("gurmukhi") => digits_from(value, '\u{A66}'),
            atom!("kannada") => digits_from(value, '\u{CE6}'),
            atom!("lao") => digits_from(value, '\u{ED0}'),
            atom!("malayalam") => digits_from(value, '\u{D66}'),
            atom!("mongolian") => digits_from(value, '\u{1810}'),
            atom!("myanmar") => digits_from(value, '\u{1040}'),
            atom!("oriya") => digits_from(value, '\u{B66}'),
            atom!("persian") => digits_from(value, '\u{6F0}'),
            atom!("tamil") => digits_from(value, '\u{BE6}'),
            atom!("telugu") => digits_from(value, '\u{C66}'),
            atom!("thai") => digits_from(value, '\u{E50}'),
            atom!("tibetan") => digits_from(value, '\u{F20}'),
            // TODO: The other predefined styles, and those of `@counter-style`.
            _ => decimal(),
        },
        CounterStyle::Symbols { ty, symbols } => {
            let symbols: Vec<&str> = symbols.0.iter().map(symbol_to_string).collect();
            let count = symbols.len() as i32;
            let representation = match ty {
                SymbolsType::Numeric => Some(numeric(value, &symbols)),
                SymbolsType::Cyclic => {
                    let index = value.saturating_sub(1).rem_euclid(count);
                    Some(symbols[index as usize].to_owned())
                },
                SymbolsType::Alphabetic => alphabetic(value, &symbols),
                SymbolsType::Symbolic => (value > 0)
                    .then(|| {
                        let index = (value - 1) % count;
                        let repeats = ((value - 1) / count) as usize + 1;
                        (repeats <= MAX_SYMBOL_REPEATS)
                            .then(|| symbols[index as usize].repeat(repeats))
                    })
                    .flatten(),
                SymbolsType::Fixed => (1..=count)
                    .contains(&value)
                    .then(|| symbols[value as usize - 1].to_owned()),
            };
            representation.unwrap_or_else(decimal)
        },
    }
}

/// <https://drafts.csswg.org/css-lists/#marker-string>
pub(crate) fn marker_string(list_style_type: &ListStyleType, value: i32) -> Option<String> {
    let suffix = match &list_style_type.0 {
        CounterStyle::None => return None,
        CounterStyle::String(string) => return Some(string.to_string()),
        CounterStyle::Name(name) => match name.0 {
            atom!("disc") |
            atom!("circle") |
            atom!("square") |
            atom!("disclosure-open") |
            atom!("disclosure-closed") => " ",
            atom!("hiragana") |
            atom!("hiragana-iroha") |
            atom!("katakana") |
            atom!("katakana-iroha") |
            atom!("cjk-decimal") |
            atom!("cjk-earthly-branch") |
            atom!("cjk-heavenly-stem") |
            atom!("japanese-informal") |
            atom!("japanese-formal") |
            atom!("simp-chinese-informal") |
            atom!("simp-chinese-formal") |
            atom!("trad-chinese-informal") |
            atom!("trad-chinese-formal") |
            atom!("cjk-ideographic") => "\u{3001}", /* "、" */
            atom!("korean-hangul-formal") |
            atom!("korean-hanja-informal") |
            atom!("korean-hanja-formal") => ", ",
            atom!("ethiopic-numeric") => "/ ",
            _ => ". ",
        },
        CounterStyle::Symbols { .. } => " ",
    };
    Some(format!(
        "{}{}",
        generate_counter_representation(&list_style_type.0, value),
        suffix
    ))
}
