// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The installed font that takes the place of a named font that is not installed, but only one
//! with the same letter widths, so that the page's lines end where its author saw them end
//! (issue #2204).
//!
//! Fontconfig answers every name with some font, so its answer is used only if it and the name
//! are in one group of [`SAME_WIDTHS`].

use std::ffi::{CStr, CString};
use std::ptr;

use fontconfig_sys::constants::{FC_FAMILY, FC_SCALABLE};
use fontconfig_sys::{
    FcChar8, FcConfigSubstitute, FcDefaultSubstitute, FcFontMatch, FcMatchPattern,
    FcPatternAddBool, FcPatternAddString, FcPatternCreate, FcPatternDestroy, FcPatternGetString,
    FcResultMatch,
};

/// Fonts that have the same letter widths. The groups are those of Chromium on Linux
/// (`SkFontConfigInterface_direct.cpp` in Skia) for Latin text.
const SAME_WIDTHS: &[&[&str]] = &[
    &["Arial", "Arimo", "Liberation Sans"],
    &["Times New Roman", "Tinos", "Liberation Serif"],
    &["Courier New", "Cousine", "Liberation Mono"],
    &["Cambria", "Caladea"],
    &["Calibri", "Carlito"],
];

/// The other name under which a font is looked for, as in Chromium (`alternate_font_family.h`
/// in Blink).
const OTHER_NAMES: &[(&str, &str)] = &[
    ("Helvetica", "Arial"),
    ("Arial", "Helvetica"),
    ("Times", "Times New Roman"),
    ("Times New Roman", "Times"),
    ("Courier", "Courier New"),
    ("Courier New", "Courier"),
];

/// The installed family that takes the place of `family_name`, which is not installed. `None`
/// if there is none, and then the next name of the page's list is taken.
pub(crate) fn replacement_family(
    family_name: &str,
    is_installed: impl Fn(&str) -> bool,
) -> Option<String> {
    let with_same_widths =
        |name: &str| family_with_same_widths(name).filter(|family| is_installed(family));
    with_same_widths(family_name).or_else(|| {
        let (_, other) = OTHER_NAMES
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(family_name))?;
        if is_installed(other) {
            Some((*other).to_owned())
        } else {
            with_same_widths(other)
        }
    })
}

/// The family that Fontconfig names for `family_name`, if it has the same letter widths.
fn family_with_same_widths(family_name: &str) -> Option<String> {
    // Fontconfig is not asked about a name that is in no group: nothing could be accepted.
    let group = SAME_WIDTHS.iter().find(|group| {
        group
            .iter()
            .any(|name| name.eq_ignore_ascii_case(family_name))
    })?;
    let family_name = CString::new(family_name).ok()?;

    // SAFETY: the pattern and the match are checked for null and destroyed here, and a string
    // of the match is copied before the match is destroyed.
    unsafe {
        let pattern = FcPatternCreate();
        if pattern.is_null() {
            return None;
        }
        FcPatternAddString(
            pattern,
            FC_FAMILY.as_ptr(),
            family_name.as_ptr() as *const FcChar8,
        );
        FcPatternAddBool(pattern, FC_SCALABLE.as_ptr(), 1);
        FcConfigSubstitute(ptr::null_mut(), pattern, FcMatchPattern);
        FcDefaultSubstitute(pattern);

        let mut result = 0;
        let matched = FcFontMatch(ptr::null_mut(), pattern, &mut result);
        FcPatternDestroy(pattern);
        if matched.is_null() {
            return None;
        }

        // A font can have several family names.
        let mut accepted = None;
        let mut index = 0;
        let mut family: *mut FcChar8 = ptr::null_mut();
        while accepted.is_none() &&
            FcPatternGetString(matched, FC_FAMILY.as_ptr(), index, &mut family) == FcResultMatch
        {
            accepted = CStr::from_ptr(family.cast())
                .to_str()
                .ok()
                .filter(|family| group.iter().any(|name| name.eq_ignore_ascii_case(family)))
                .map(str::to_owned);
            index += 1;
        }
        FcPatternDestroy(matched);
        accepted
    }
}
