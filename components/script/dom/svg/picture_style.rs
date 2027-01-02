/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The page's CSS for an inline SVG.
//!
//! An inline SVG is drawn from a picture of its own (see [`SVGSVGElement`]), which knows nothing of
//! the page's style sheets. This module reads the computed values of a few properties from the
//! elements of the page and writes them into the copies of these elements in the picture.
//!
//! A value is written as an attribute, which loses against a `<style>` inside the SVG, because our
//! engine does not read such a `<style>` and so its rules are not part of the computed value. Only
//! a property that is in the `style` attribute already is written there.
//!
//! An inherited property is written only where it differs from the parent's value, where the element
//! sets it itself, or where the picture has the element in another place ([`Place`]).
//!
//! What a `<use>` shows is a copy with styles of its own, see [`used_copies`].
//!
//! The values are those of `ComputedValues` itself, never of its `visited_style()`: a page can read
//! a picture, so it must not show which links were visited.
//!
//! [`SVGSVGElement`]: crate::dom::svg::svgsvgelement::SVGSVGElement
//! [`used_copies`]: crate::dom::svg::used_copies

use std::sync::OnceLock;

use cssparser::{BasicParseError, Delimiter, ParseError, Parser};
use html5ever::{LocalName, local_name, ns};
use js::context::JSContext;
use percent_encoding::percent_decode_str;
use rustc_hash::FxHashMap;
use style::attr::AttrValue;
use style::color::AbsoluteColor;
use style::properties::{ComputedValues, PropertyDeclarationBlock};
use style::servo_arc::Arc as ServoArc;
use style::values::computed::font::{FontFamily, GenericFontFamily, SingleFontFamily};
use style::values::computed::{Color, FontStyle, FontWeight, SVGPaint, SVGWidth, Visibility};
use style::values::generics::svg::{SVGLength, SVGPaintFallback, SVGPaintKind};
use style_traits::ToCss;

use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::element::Element;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::svg::foreign_object::ForeignObjectFill;
use crate::dom::svg::text_shadow::TextShadowFilter;
use crate::dom::svg::used_copies::is_reached_by_url;

/// The properties that are written into the picture.
const PROPERTIES: [&str; 12] = [
    "color",
    "display",
    "fill",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "letter-spacing",
    "opacity",
    "stroke",
    "stroke-width",
    "visibility",
];

/// Those of [`PROPERTIES`] that an element inherits.
const INHERITED: [&str; 10] = [
    "color",
    "fill",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "letter-spacing",
    "stroke",
    "stroke-width",
    "visibility",
];

/// Those of [`PROPERTIES`] that the `font` shorthand sets.
const OF_FONT_SHORTHAND: [&str; 4] = ["font-family", "font-size", "font-style", "font-weight"];

/// Where an element is in the picture.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// It is the outermost `<svg>`.
    Root,
    /// It is in what a `<use>` shows, and others show it with `url(#id)`. The picture's parser takes
    /// it from the `<defs>` with the copies then, where it does not inherit from the `<use>`.
    DefinitionInCopy,
    Other,
}

/// What has to be written into one element of the picture.
#[derive(Debug, MallocSizeOf, PartialEq)]
struct ElementStyle {
    /// The place of the element in its tree, in preorder.
    index: usize,
    /// The attributes to set.
    #[ignore_malloc_size_of = "Names are shared"]
    attributes: Vec<(LocalName, String)>,
    /// The new value of the `style` attribute, if that has to change.
    style_attribute: Option<String>,
    /// The filter for the shadows of a `<text>`, which [`PictureStyle::apply_text_shadows`] names
    /// in its `filter` attribute.
    text_shadow: Option<TextShadowFilter>,
}

/// What has to be written into the copy of one tree of the page.
#[derive(Debug, Default, MallocSizeOf, PartialEq)]
pub(crate) struct PictureStyle {
    elements: Vec<ElementStyle>,
    /// What is shown of each `<foreignObject>` that can be.
    foreign_objects: Vec<ForeignObjectFill>,
    /// Whether the tree has a `<text>`, which is what fonts are for.
    pub(crate) has_text: bool,
}

/// Whether one of the nodes is a `<text>`.
fn has_text(nodes: &[DomRoot<Node>]) -> bool {
    nodes.iter().any(|node| {
        node.downcast::<Element>()
            .is_some_and(|element| &**element.local_name() == "text")
    })
}

impl PictureStyle {
    /// The filters that [`Self::apply_text_shadows`] names. The picture has to have them.
    pub(crate) fn filters(&self) -> impl Iterator<Item = &str> {
        self.elements
            .iter()
            .filter_map(|element| Some(element.text_shadow.as_ref()?.source.as_str()))
    }

    /// Have each `<text>` with shadows name its filter, before its own one. In a copy from another
    /// file this has to come after the references of the file are renamed: the filter of the
    /// shadows is not one of the file.
    pub(crate) fn apply_text_shadows(&self, cx: &mut JSContext, nodes: &[DomRoot<Node>]) {
        for style in &self.elements {
            let Some(shadow) = &style.text_shadow else {
                continue;
            };
            let Some(element) = nodes
                .get(style.index)
                .and_then(|node| node.downcast::<Element>())
            else {
                continue;
            };
            let mut filter = format!("url(#{})", shadow.id);
            // The element's own filter comes after the shadows, which are part of the text.
            if let Some(own) = element.get_attribute_string_value(&local_name!("filter")) &&
                !matches!(own.trim(), "" | "none" | "inherit")
            {
                filter = format!("{filter} {own}");
            }
            element.set_attribute(cx, &local_name!("filter"), AttrValue::String(filter));
        }
    }

    /// Read what has to be written from the current styles of the `<svg>` of the picture and its
    /// descendants, which are `nodes` in tree order. This does not cause a reflow. An element
    /// without a style (it is in a subtree with `display: none`) is left as it is.
    pub(crate) fn of_picture_root(nodes: &[DomRoot<Node>]) -> Self {
        let elements = nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| {
                let element = node.downcast::<Element>()?;
                if *element.namespace() != ns!(svg) {
                    return None;
                }
                let style = element.style_without_reflow()?;
                if index == 0 {
                    return ElementStyle::new(index, element, &style, None, Place::Root);
                }
                let parent_style = node
                    .GetParentElement()
                    .and_then(|parent| parent.style_without_reflow());
                let parent_style = parent_style.as_deref();
                ElementStyle::new(index, element, &style, parent_style, Place::Other)
            })
            .collect();
        let foreign_objects = nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| ForeignObjectFill::new(index, node))
            .collect();
        Self {
            elements,
            foreign_objects,
            has_text: has_text(nodes),
        }
    }

    /// What has to be written into the copy of an element that a `<use>` shows. `nodes` are those of
    /// the copy in tree order, `styles` has the style of each and `use_style` is that of the `<use>`.
    pub(crate) fn of_used_copy(
        nodes: &[DomRoot<Node>],
        styles: &[Option<ServoArc<ComputedValues>>],
        use_style: &ComputedValues,
    ) -> Self {
        let mut styles_of_nodes = FxHashMap::default();
        let mut elements = Vec::new();
        for (index, (node, style)) in nodes.iter().zip(styles).enumerate() {
            let (Some(element), Some(style)) = (node.downcast::<Element>(), style) else {
                continue;
            };
            let parent_style = node
                .GetParentNode()
                .and_then(|parent| styles_of_nodes.get(&parent.to_opaque()).copied())
                .unwrap_or(use_style);
            let place = if is_reached_by_url(node) {
                Place::DefinitionInCopy
            } else {
                Place::Other
            };
            elements.extend(ElementStyle::new(
                index,
                element,
                style,
                Some(parent_style),
                place,
            ));
            styles_of_nodes.insert(node.to_opaque(), &**style);
        }
        Self {
            elements,
            foreign_objects: Vec::new(),
            has_text: has_text(nodes),
        }
    }

    /// Write the values into the nodes of a clone of the tree that they are for, in tree order.
    /// The `<foreignObject>` elements at the places `laid_out` are left as they are, because
    /// layout shows their content.
    pub(crate) fn apply(&self, cx: &mut JSContext, nodes: &[DomRoot<Node>], laid_out: &[usize]) {
        for style in &self.elements {
            if let Some(element) = nodes
                .get(style.index)
                .and_then(|node| node.downcast::<Element>())
            {
                style.apply(cx, element);
            }
        }
        // After the styles, because the attributes go over to what takes the element's place.
        for foreign_object in &self.foreign_objects {
            if !laid_out.contains(&foreign_object.index()) {
                foreign_object.apply(cx, nodes);
            }
        }
    }
}

impl ElementStyle {
    fn new(
        index: usize,
        element: &Element,
        style: &ComputedValues,
        parent_style: Option<&ComputedValues>,
        place: Place,
    ) -> Option<Self> {
        let inline_style = element.get_attribute_string_value(&local_name!("style"));
        let (other_declarations, inline_properties) = inline_style
            .as_deref()
            .map(split_inline_style)
            .unwrap_or_default();

        let mut attributes = Vec::new();
        let mut inline_style = String::new();
        // `font` is dropped from the `style` attribute, and the picture's parser reads these two
        // from it as well.
        if inline_properties.contains(&"font") {
            let font = style.get_font();
            inline_style.push_str(&format!(
                "font-variant:{};font-stretch:{};",
                font.font_variant_caps.to_css_string(),
                font_stretch_to_svg(font.font_width.0.to_float()),
            ));
        }
        for (name, value, needed) in values(style, parent_style, place) {
            if inline_properties.contains(&name) {
                inline_style.push_str(&format!("{name}:{};", value()));
                continue;
            }
            let needed = needed || (place == Place::DefinitionInCopy && INHERITED.contains(&name));
            let name = LocalName::from(name);
            // `inherit` is right as it is, and what it stands for can depend on a `<use>`.
            let attribute = element
                .get_attribute_string_value(&name)
                .filter(|attribute| !attribute.trim().eq_ignore_ascii_case("inherit"));
            if !needed && attribute.is_none() {
                continue;
            }
            let value = value();
            if attribute.as_ref() != Some(&value) {
                attributes.push((name, value));
            }
        }

        // The picture's parser gives up at the first declaration that it cannot read, so the values
        // from here come first.
        let style_attribute =
            (!inline_properties.is_empty()).then(|| inline_style + &other_declarations);
        // A `filter` in the `style` attribute would win over the attribute.
        let text_shadow = (&**element.local_name() == "text" &&
            !declares_filter(&other_declarations))
        .then(|| TextShadowFilter::new(style))
        .flatten();
        if attributes.is_empty() && style_attribute.is_none() && text_shadow.is_none() {
            return None;
        }
        Some(Self {
            index,
            attributes,
            style_attribute,
            text_shadow,
        })
    }

    fn apply(&self, cx: &mut JSContext, element: &Element) {
        for (name, value) in &self.attributes {
            element.set_attribute(cx, name, AttrValue::String(value.clone()));
        }
        if let Some(value) = &self.style_attribute {
            // Only the text of the attribute is used.
            set_style_attribute(cx, element, value.clone(), PropertyDeclarationBlock::new());
        }
    }
}

/// Whether these declarations, each ended by a semicolon, set `filter`.
fn declares_filter(declarations: &str) -> bool {
    declarations.split(';').any(|declaration| {
        declaration
            .split_once(':')
            .is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case("filter"))
    })
}

/// Take the opacity off an element of a picture, after its styles have been written into it.
pub(crate) fn make_opaque(cx: &mut JSContext, element: &Element) {
    element.set_attribute(
        cx,
        &local_name!("opacity"),
        AttrValue::String("1".to_owned()),
    );
    let Some(style) = element.get_attribute_string_value(&local_name!("style")) else {
        return;
    };
    let (other_declarations, inline_properties) = split_inline_style(&style);
    if inline_properties.contains(&"opacity") {
        // The declarations that `ElementStyle::apply` wrote come first.
        let written = style
            .strip_suffix(other_declarations.as_str())
            .unwrap_or_default();
        let kept: String = written
            .split_inclusive(';')
            .filter(|declaration| !declaration.starts_with("opacity:"))
            .collect();
        set_style_attribute(
            cx,
            element,
            kept + &other_declarations,
            PropertyDeclarationBlock::new(),
        );
    }
}

/// Set the `style` attribute of an element that is made for a picture. Because the parsed block is
/// there too, the engine does not take this for a new `style` attribute that the Content Security
/// Policy has to allow and, if it does not, to report.
pub(crate) fn set_style_attribute(
    cx: &mut JSContext,
    element: &Element,
    text: String,
    block: PropertyDeclarationBlock,
) {
    let lock = element.owner_document().style_shared_author_lock().clone();
    let value = AttrValue::Declaration {
        block: ServoArc::new(lock.wrap(block)),
        lock,
        serialization: OnceLock::from(text),
    };
    element.set_attribute(cx, &local_name!("style"), value);
}

/// The name of a property, what writes its value, and whether the picture would be wrong without it
/// when the element does not set the property itself.
type PropertyValue<'a> = (&'static str, Box<dyn Fn() -> String + 'a>, bool);

/// The values of [`PROPERTIES`] for one element.
fn values<'a>(
    style: &'a ComputedValues,
    parent: Option<&ComputedValues>,
    place: Place,
) -> [PropertyValue<'a>; 12] {
    let svg = style.get_inherited_svg();
    let font = style.get_font();
    let parent_font = parent.map(|parent| parent.get_font());
    // Without a parent the family and the size are always written: the picture's own defaults
    // differ from those of a page.
    let font_family_needed =
        parent_font.is_none_or(|parent| font.font_family != parent.font_family);
    let font_size = font.font_size.computed_size();
    let font_size_needed =
        parent_font.is_none_or(|parent| font_size != parent.font_size.computed_size());
    let font_style_needed =
        font.font_style != parent_font.map_or(FontStyle::normal(), |parent| parent.font_style);
    let font_weight_needed =
        font.font_weight != parent_font.map_or(FontWeight::normal(), |parent| parent.font_weight);
    let letter_spacing = letter_spacing_in_px(style);
    let letter_spacing_needed = letter_spacing != parent.map_or(0.0, letter_spacing_in_px);
    let parent_svg = parent.map(|parent| parent.get_inherited_svg());
    let color = &style.get_inherited_text().color;
    let visibility = style.get_inherited_box().visibility;
    let opacity = style.get_effects().opacity;
    let is_displayed = !style.get_box().display.is_none();

    let color_needed = *color !=
        parent.map_or(AbsoluteColor::BLACK, |parent| {
            parent.get_inherited_text().color
        });
    let fill_needed = match parent_svg {
        Some(parent) => svg.fill != parent.fill,
        None => svg.fill != SVGPaint::BLACK,
    };
    let stroke_needed = match parent_svg {
        Some(parent) => svg.stroke != parent.stroke,
        None => svg.stroke != SVGPaint::default(),
    };
    let stroke_width_needed = match parent_svg {
        Some(parent) => svg.stroke_width != parent.stroke_width,
        None => svg.stroke_width != SVGWidth::one(),
    };

    // Layout applies these three to the box of the outermost `<svg>`, so the picture must not have
    // them a second time.
    let is_root = place == Place::Root;
    let (is_displayed, opacity, visibility) = if is_root {
        (true, 1.0, Visibility::Visible)
    } else {
        (is_displayed, opacity, visibility)
    };
    let visibility_needed = !is_root &&
        parent.is_some_and(|parent| visibility != parent.get_inherited_box().visibility);

    [
        ("color", Box::new(|| color_to_svg(color)), color_needed),
        (
            "display",
            Box::new(move || if is_displayed { "inline" } else { "none" }.to_owned()),
            !is_displayed,
        ),
        (
            "fill",
            Box::new(|| paint_to_svg(&svg.fill, color)),
            fill_needed,
        ),
        (
            "font-family",
            Box::new(|| font_family_to_svg(&font.font_family)),
            font_family_needed,
        ),
        (
            "font-size",
            Box::new(move || font_size.px().to_string()),
            font_size_needed,
        ),
        (
            "font-style",
            Box::new(|| {
                // The parser of the picture knows no angle.
                match font.font_style {
                    style if style == FontStyle::normal() => "normal",
                    style if style == FontStyle::ITALIC => "italic",
                    _ => "oblique",
                }
                .to_owned()
            }),
            font_style_needed,
        ),
        (
            "font-weight",
            Box::new(|| font.font_weight.value().to_string()),
            font_weight_needed,
        ),
        (
            "letter-spacing",
            Box::new(move || letter_spacing.to_string()),
            letter_spacing_needed,
        ),
        (
            "opacity",
            Box::new(move || opacity.to_string()),
            opacity != 1.0,
        ),
        (
            "stroke",
            Box::new(|| paint_to_svg(&svg.stroke, color)),
            stroke_needed,
        ),
        (
            "stroke-width",
            Box::new(|| stroke_width_to_svg(&svg.stroke_width)),
            stroke_width_needed,
        ),
        (
            "visibility",
            Box::new(move || visibility.to_css_string()),
            visibility_needed,
        ),
    ]
}

/// The keyword for the `font-stretch` that is closest to this percentage. The parser of the picture
/// knows no percentages.
fn font_stretch_to_svg(percentage: f32) -> &'static str {
    match percentage {
        ..56.25 => "ultra-condensed",
        ..68.75 => "extra-condensed",
        ..81.25 => "condensed",
        ..93.75 => "semi-condensed",
        ..106.25 => "normal",
        ..118.75 => "semi-expanded",
        ..137.5 => "expanded",
        ..175.0 => "extra-expanded",
        _ => "ultra-expanded",
    }
}

/// The used `letter-spacing` in CSS pixels. A percentage is of the font size.
fn letter_spacing_in_px(style: &ComputedValues) -> f32 {
    let font_size = style.get_font().font_size.computed_size().into();
    style
        .get_inherited_text()
        .letter_spacing
        .0
        .to_used_value(font_size)
        .to_f32_px()
}

/// The list of families as the parser of the picture reads it. It knows no escapes, and only five
/// of the generic families. A list without one of these gets `serif`, so that text is not lost if
/// the page has none of the named fonts.
fn font_family_to_svg(family: &FontFamily) -> String {
    let mut has_generic = false;
    let mut families: Vec<String> = family
        .families
        .list
        .iter()
        .filter_map(|family| match family {
            SingleFontFamily::FamilyName(family) => {
                let name: &str = &family.name;
                let quote = if name.contains('"') { '\'' } else { '"' };
                Some(format!("{quote}{name}{quote}"))
            },
            SingleFontFamily::Generic(generic) => {
                let generic = match generic {
                    GenericFontFamily::Serif => "serif",
                    GenericFontFamily::SansSerif | GenericFontFamily::SystemUi => "sans-serif",
                    GenericFontFamily::Monospace => "monospace",
                    GenericFontFamily::Cursive => "cursive",
                    GenericFontFamily::Fantasy => "fantasy",
                    _ => return None,
                };
                has_generic = true;
                Some(generic.to_owned())
            },
        })
        .collect();
    if !has_generic {
        families.push("serif".to_owned());
    }
    families.join(",")
}

/// The red, green, blue and alpha of a color in sRGB.
pub(crate) fn color_to_rgba(color: &AbsoluteColor) -> [u8; 4] {
    color
        .into_srgb_legacy()
        .raw_components()
        .map(|component| (component.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The color as `#rrggbb` or `#rrggbbaa`. The parser of the picture does not know the newer ways to
/// write a color, such as `oklch()` or `color()`.
pub(crate) fn color_to_svg(color: &AbsoluteColor) -> String {
    let [red, green, blue, alpha] = color_to_rgba(color);
    match alpha {
        u8::MAX => format!("#{red:02x}{green:02x}{blue:02x}"),
        _ => format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}"),
    }
}

fn paint_color_to_svg(paint_color: &Color, current_color: &AbsoluteColor) -> String {
    match paint_color {
        // This stays a keyword, because a descendant that inherits it can have another `color`.
        Color::CurrentColor => "currentColor".to_owned(),
        _ => color_to_svg(&paint_color.resolve_to_absolute(current_color)),
    }
}

fn paint_to_svg(paint: &SVGPaint, current_color: &AbsoluteColor) -> String {
    let fallback = match &paint.fallback {
        SVGPaintFallback::Unset => None,
        SVGPaintFallback::None => Some("none".to_owned()),
        SVGPaintFallback::Color(color) => Some(paint_color_to_svg(color, current_color)),
    };
    let paint = match &paint.kind {
        SVGPaintKind::None => "none".to_owned(),
        SVGPaintKind::Color(color) => paint_color_to_svg(color, current_color),
        SVGPaintKind::ContextFill => "context-fill".to_owned(),
        SVGPaintKind::ContextStroke => "context-stroke".to_owned(),
        SVGPaintKind::PaintServer(url) => {
            // The computed URL is absolute, but the picture can only use what is in it.
            let id = url.url().and_then(|url| url.fragment()).map(|fragment| {
                percent_decode_str(fragment)
                    .decode_utf8_lossy()
                    .into_owned()
            });
            match id {
                Some(id) if !id.is_empty() => format!("url('#{id}')"),
                _ => return fallback.unwrap_or_else(|| "none".to_owned()),
            }
        },
    };
    match fallback {
        Some(fallback) => format!("{paint} {fallback}"),
        None => paint,
    }
}

fn stroke_width_to_svg(width: &SVGWidth) -> String {
    match width {
        SVGLength::LengthPercentage(width) => match width.0.to_length() {
            Some(length) => length.px().to_string(),
            None => width.to_css_string(),
        },
        SVGLength::ContextValue => width.to_css_string(),
    }
}

/// Split the text of a `style` attribute into the declarations that stay as they are, and the names
/// of the [`PROPERTIES`] that it also declares. Custom properties are left out: the picture has no
/// use for them, and its parser would not read what comes after one. A `font` shorthand is dropped
/// too, and `font` is among the names then, with the longhands of [`OF_FONT_SHORTHAND`].
fn split_inline_style(style: &str) -> (String, Vec<&'static str>) {
    let mut others = String::new();
    let mut names = Vec::new();

    let mut parser = Parser::new(style);
    while !parser.is_exhausted() {
        let start = parser.position();
        let name = parser.parse_until_before(Delimiter::Semicolon, |parser| {
            let name = parser.expect_ident_cloned()?;
            parser.expect_colon()?;
            while parser.next().is_ok() {}
            Ok::<_, ParseError<BasicParseError>>(name)
        });
        let declaration = parser.slice_from(start);
        let name = name.ok();
        let is_custom = name.as_ref().is_some_and(|name| name.starts_with("--"));
        // The picture's parser would set the longhands anew from `font`, over what is written here.
        let is_font = name
            .as_ref()
            .is_some_and(|name| name.eq_ignore_ascii_case("font"));
        let property = name.and_then(|name| {
            PROPERTIES
                .into_iter()
                .find(|property| name.eq_ignore_ascii_case(property))
        });
        let mut add = |property| {
            if !names.contains(&property) {
                names.push(property);
            }
        };
        match property {
            None if is_custom => {},
            None if is_font => OF_FONT_SHORTHAND.into_iter().chain(["font"]).for_each(add),
            Some(property) => add(property),
            None => {
                others.push_str(declaration.trim());
                others.push(';');
            },
        }
        // The semicolon, if there is one.
        let _ = parser.next();
    }
    (others, names)
}
