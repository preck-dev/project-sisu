/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `text-shadow` on the text of an inline SVG.
//!
//! The parser of the picture does not know the property, so a `<text>` with shadows gets a filter
//! that draws them under it. Only the shadows of the `<text>` itself count, not those that a
//! `<tspan>` in it sets for itself.

use std::fmt::Write;
use std::hash::{Hash, Hasher};

use rustc_hash::FxHasher;
use style::properties::ComputedValues;
use style::values::computed::SVGWidth;
use style::values::generics::svg::SVGLength;

use crate::dom::svg::picture_style::color_to_rgba;

/// The smallest width or height that the region of the filter is made for, in CSS pixels. The region
/// is given in parts of the size of the text, which is not known here.
const SMALLEST_TEXT: f32 = 8.0;

/// The largest margin of the region, in parts of the size of the text.
const LARGEST_MARGIN: f32 = 20.0;

/// The most shadows that one text is drawn with. A list can be as long as the page likes.
const MAX_SHADOWS: usize = 16;

/// The filter for the shadows of a `<text>`.
#[derive(Debug, MallocSizeOf, PartialEq)]
pub(crate) struct TextShadowFilter {
    /// The id is made from the content, so equal filters have the same.
    pub(crate) id: String,
    /// The `<filter>` element.
    pub(crate) source: String,
}

impl TextShadowFilter {
    /// `None` if the style has no `text-shadow`.
    pub(crate) fn new(style: &ComputedValues) -> Option<Self> {
        let shadows = &style.get_inherited_text().text_shadow.0;
        if shadows.is_empty() {
            return None;
        }
        // Those at the front are kept.
        let shadows = &shadows[..shadows.len().min(MAX_SHADOWS)];
        let current_color = &style.get_inherited_text().color;
        let svg = style.get_inherited_svg();
        // The stroke of the text reaches outside of its box.
        let stroke = match &svg.stroke_width {
            SVGWidth::LengthPercentage(width) => {
                width.0.to_length().map_or(0.0, |length| length.px())
            },
            SVGLength::ContextValue => 0.0,
        };

        let (mut reach_x, mut reach_y) = (0.0_f32, 0.0_f32);
        let mut parts = String::new();
        for (index, shadow) in shadows.iter().enumerate() {
            let (x, y) = (shadow.horizontal.px(), shadow.vertical.px());
            // The blur radius is twice the standard deviation.
            let deviation = shadow.blur.px() / 2.0;
            reach_x = reach_x.max(x.abs() + 3.0 * deviation + stroke);
            reach_y = reach_y.max(y.abs() + 3.0 * deviation + stroke);

            let mut input = "SourceAlpha".to_owned();
            if deviation > 0.0 {
                let _ = write!(
                    parts,
                    r#"<feGaussianBlur in="{input}" stdDeviation="{deviation}" result="blur{index}"/>"#
                );
                input = format!("blur{index}");
            }
            let [red, green, blue, alpha] =
                color_to_rgba(&shadow.color.resolve_to_absolute(current_color));
            let opacity = f32::from(alpha) / 255.0;
            let _ = write!(
                parts,
                r##"<feOffset in="{input}" dx="{x}" dy="{y}" result="offset{index}"/><feFlood flood-color="#{red:02x}{green:02x}{blue:02x}" flood-opacity="{opacity}"/><feComposite operator="in" in2="offset{index}" result="shadow{index}"/>"##
            );
        }
        // The first shadow of the list is on top.
        parts.push_str("<feMerge>");
        for index in (0..shadows.len()).rev() {
            let _ = write!(parts, r#"<feMergeNode in="shadow{index}"/>"#);
        }
        parts.push_str(r#"<feMergeNode in="SourceGraphic"/></feMerge>"#);

        let margin = |reach: f32| (reach / SMALLEST_TEXT).clamp(0.1, LARGEST_MARGIN);
        let (x, y) = (margin(reach_x), margin(reach_y));
        let region = format!(
            r#"x="{}" y="{}" width="{}" height="{}" color-interpolation-filters="sRGB""#,
            -x,
            -y,
            1.0 + 2.0 * x,
            1.0 + 2.0 * y,
        );

        let mut hasher = FxHasher::default();
        (&region, &parts).hash(&mut hasher);
        let id = format!("text-shadow-{:016x}", hasher.finish());
        let source = format!(r#"<filter id="{id}" {region}>{parts}</filter>"#);
        Some(Self { id, source })
    }
}
