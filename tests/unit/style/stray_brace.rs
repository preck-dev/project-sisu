/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A `}` in a `style` attribute that closes nothing (issue #2505). It makes what follows it
//! invalid, up to the next semicolon, as in other browsers. cssparser 0.38.0 skipped it; our
//! fork has the correction. The attribute goes through Stylo, so this also fails if Stylo gets
//! a copy of its own.

use style::context::QuirksMode;
use style::properties::parse_style_attribute;
use style::stylesheets::{CssRuleType, UrlExtraData};
use url::Url;

/// What is left of a `style` attribute, as text.
fn style_attribute(css: &str) -> String {
    let block = parse_style_attribute(
        css,
        &UrlExtraData::from(Url::parse("about:blank").unwrap()),
        None,
        QuirksMode::NoQuirks,
        CssRuleType::Style,
    );
    let mut text = String::new();
    block.to_css(&mut text).unwrap();
    text
}

#[test]
fn test_stray_brace_makes_the_declaration_after_it_invalid() {
    assert_eq!(style_attribute("}color: red"), "");
    assert_eq!(style_attribute("} color: red; z-index: 1"), "z-index: 1;");
    assert_eq!(style_attribute("z-index: 1; }color: red"), "z-index: 1;");
}

#[test]
fn test_stray_brace_ends_at_the_semicolon() {
    assert_eq!(style_attribute("}; z-index: 1"), "z-index: 1;");
    assert_eq!(style_attribute("z-index: 1; }"), "z-index: 1;");
}
