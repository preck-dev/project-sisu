/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The little of `<foreignObject>` that the picture of an inline SVG can show.
//!
//! The picture is drawn by a library that knows nothing of HTML. One shape needs no layout: a
//! single empty `<div>` without margins, borders or padding, filled with a color, a conic gradient
//! or both. Drawing programs write conic gradients that way, because SVG has none. It goes into the
//! picture as a `<rect>` and an `<image>` in a `<g>` with the box's opacity, in a `<g>` that takes
//! the place of the `<foreignObject>`, so its transform, clip, mask and filter apply. Anything else
//! is left out: the picture's parser does not know `<foreignObject>`.

use app_units::Au;
use base64::Engine as _;
use html5ever::{LocalName, QualName, local_name, ns};
use js::context::JSContext;
use malloc_size_of_derive::MallocSizeOf;
use pixels::ConicGradient;
use style::Zero;
use style::attr::AttrValue;
use style::color::ColorSpace;
use style::computed_values::background_attachment::SingleComputedValue as BackgroundAttachment;
use style::computed_values::background_clip::single_value::T as BackgroundClip;
use style::computed_values::mix_blend_mode::T as ComputedMixBlendMode;
use style::computed_values::position::T as ComputedPosition;
use style::properties::{ComputedValues, PropertyDeclarationBlock};
use style::values::computed::background::BackgroundSize;
use style::values::computed::basic_shape::ClipPath;
use style::values::computed::image::{Gradient, Image};
use style::values::computed::{
    AngleOrPercentage, LengthPercentage, Margin, MaxSize, Size, Visibility,
};
use style::values::generics::image::{GradientFlags, GradientItem};
use style::values::generics::position::AspectRatio;
use style::values::generics::transform::{GenericRotate, GenericScale, GenericTranslate};
use style::values::specified::box_::DisplayOutside;

use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::characterdata::CharacterData;
use crate::dom::comment::Comment;
use crate::dom::element::{CustomElementCreationMode, Element, ElementCreator};
use crate::dom::node::{Node, NodeTraits};
use crate::dom::svg::picture_style::{color_to_rgba, color_to_svg, set_style_attribute};

/// What fills a `<foreignObject>`, in its user units.
#[derive(Debug, MallocSizeOf, PartialEq)]
pub(crate) struct ForeignObjectFill {
    /// The place of the `<foreignObject>` in its tree, in preorder.
    index: usize,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    opacity: f32,
    color: Option<String>,
    gradient: Option<ConicGradient>,
}

impl ForeignObjectFill {
    /// Read from the current styles what fills `node`, if it is a `<foreignObject>` whose content
    /// can be shown. This does not cause a reflow.
    pub(crate) fn new(index: usize, node: &Node) -> Option<Self> {
        let element = node.downcast::<Element>()?;
        if *element.namespace() != ns!(svg) || &**element.local_name() != "foreignObject" {
            return None;
        }
        // A missing attribute is 0. `None` for one that needs more than a number in user units.
        let number = |name: LocalName| {
            if !element.has_attribute(&name) {
                return Some(0.);
            }
            let value = element.get_attribute_string_value(&name)?;
            let value = value.trim();
            let value = value.strip_suffix("px").unwrap_or(value);
            value.parse::<f32>().ok().filter(|value| value.is_finite())
        };
        let width = number(local_name!("width")).filter(|width| *width > 0.)?;
        let height = number(local_name!("height")).filter(|height| *height > 0.)?;

        let content = only_element_child(node)?;
        if *content.namespace() != ns!(html) ||
            *content.local_name() != local_name!("div") ||
            !is_empty(content.upcast())
        {
            return None;
        }
        let style = content.style_without_reflow()?;
        // Where lines go from right to left or from top to bottom, a small box is elsewhere.
        let writing_mode = element.style_without_reflow()?.writing_mode;
        if !writing_mode.is_horizontal() || !writing_mode.is_bidi_ltr() || !is_plain_block(&style) {
            return None;
        }

        // The `<div>` is a block in a box of the size of the `<foreignObject>`.
        let used = |value: &LengthPercentage, basis: f32| {
            value.to_used_value(Au::from_f32_px(basis)).to_f32_px()
        };
        let position = style.get_position();
        let box_width = match &position.width {
            Size::Auto => width,
            Size::LengthPercentage(value) => used(&value.0, width),
            _ => return None,
        };
        let box_height = match &position.height {
            Size::LengthPercentage(value) => used(&value.0, height),
            // Nothing is in it, so it has no height.
            _ => return None,
        };
        // A larger box would be cut off at the edges of the `<foreignObject>`.
        if box_width <= 0. || box_height <= 0. || box_width > width || box_height > height {
            return None;
        }

        let background = style.get_background();
        let color = style.resolve_color(&background.background_color);
        let color = (color_to_rgba(&color)[3] != 0).then(|| color_to_svg(&color));
        let gradient = match &*background.background_image.0 {
            [Image::None] => None,
            [Image::Gradient(gradient)] => {
                if background.background_size.0[..] != [BackgroundSize::auto()] {
                    return None;
                }
                Some(conic_gradient(&style, gradient, (box_width, box_height))?)
            },
            _ => return None,
        };
        if color.is_none() && gradient.is_none() {
            return None;
        }

        Some(Self {
            index,
            x: number(local_name!("x"))?,
            y: number(local_name!("y"))?,
            width: box_width,
            height: box_height,
            opacity: style.get_effects().opacity,
            color,
            gradient,
        })
    }

    /// The place of the `<foreignObject>` in its tree, in preorder.
    pub(crate) fn index(&self) -> usize {
        self.index
    }

    /// Put a `<g>` with the filling in the place of the `<foreignObject>` in `nodes`, a copy of the
    /// tree that this was read from. It takes over the attributes, such as `transform`, `filter`
    /// and those that the page's styles were written into.
    pub(crate) fn apply(&self, cx: &mut JSContext, nodes: &[DomRoot<Node>]) {
        let Some(node) = nodes.get(self.index) else {
            return;
        };
        let (Some(element), Some(parent)) = (node.downcast::<Element>(), node.GetParentNode())
        else {
            return;
        };
        let group = new_svg_element(cx, element, local_name!("g"));
        let attributes: Vec<(LocalName, String)> = element
            .attrs()
            .borrow()
            .iter()
            .filter(|attribute| *attribute.namespace() == ns!())
            // Drawing programs ask here for HTML, which the `<g>` does not need and which the
            // picture's parser would say no to.
            .filter(|attribute| {
                !matches!(
                    &**attribute.local_name(),
                    "x" | "y" | "width" | "height" | "requiredExtensions" | "requiredFeatures"
                )
            })
            .map(|attribute| {
                let value = String::from(&**attribute.value());
                (attribute.local_name().clone(), value)
            })
            .collect();
        for (name, value) in attributes {
            if name == local_name!("style") {
                set_style_attribute(cx, &group, value, PropertyDeclarationBlock::new());
            } else {
                set(cx, &group, name, value);
            }
        }

        // The opacity is that of the whole box, not of each of its layers. It and the paint are
        // written into `style`, which wins against a `<style>` inside the SVG.
        let layers = new_svg_element(cx, element, local_name!("g"));
        set_style(cx, &layers, format!("opacity:{}", self.opacity));
        let _ = group.upcast::<Node>().AppendChild(cx, layers.upcast());

        if let Some(color) = &self.color {
            let rect = self.new_shape(cx, element, local_name!("rect"));
            // Nor has the `<div>` an outline, whatever the SVG around it says.
            let paint = format!("fill:{color};fill-opacity:1;stroke:none;opacity:1");
            set_style(cx, &rect, paint);
            let _ = layers.upcast::<Node>().AppendChild(cx, rect.upcast());
        }
        if let Some(png) = self.gradient.as_ref().and_then(ConicGradient::to_png) {
            let image = self.new_shape(cx, element, local_name!("image"));
            let png = base64::engine::general_purpose::STANDARD.encode(png);
            set(
                cx,
                &image,
                local_name!("href"),
                format!("data:image/png;base64,{png}"),
            );
            set(
                cx,
                &image,
                LocalName::from("preserveAspectRatio"),
                "none".to_owned(),
            );
            set_style(cx, &image, "opacity:1".to_owned());
            let _ = layers.upcast::<Node>().AppendChild(cx, image.upcast());
        }

        let _ = parent.InsertBefore(cx, group.upcast(), Some(node));
        let _ = parent.RemoveChild(cx, node);
    }

    /// A `<rect>` or an `<image>` where the `<div>` is.
    fn new_shape(
        &self,
        cx: &mut JSContext,
        context: &Element,
        name: LocalName,
    ) -> DomRoot<Element> {
        let shape = new_svg_element(cx, context, name);
        for (name, value) in [
            (local_name!("x"), self.x),
            (local_name!("y"), self.y),
            (local_name!("width"), self.width),
            (local_name!("height"), self.height),
        ] {
            set(cx, &shape, name, value.to_string());
        }
        shape
    }
}

fn new_svg_element(cx: &mut JSContext, context: &Element, name: LocalName) -> DomRoot<Element> {
    Element::create(
        cx,
        QualName::new(None, ns!(svg), name),
        None,
        &context.owner_document(),
        ElementCreator::ScriptCreated,
        CustomElementCreationMode::Asynchronous,
        None,
    )
}

/// Set the `style` attribute of an element of the picture.
fn set_style(cx: &mut JSContext, element: &Element, text: String) {
    set_style_attribute(cx, element, text, PropertyDeclarationBlock::new());
}

/// Set an attribute without a namespace. Unlike `Element::set_attribute`, this takes the names of
/// SVG that have capital letters.
fn set(cx: &mut JSContext, element: &Element, name: LocalName, value: String) {
    let value = AttrValue::String(value);
    element.set_attribute_with_namespace(cx, name.clone(), value, name, ns!(), None);
}

/// The element in `node`, if there is one and nothing else but white space and comments.
fn only_element_child(node: &Node) -> Option<DomRoot<Element>> {
    let mut only = None;
    for child in node.children() {
        if let Some(element) = child.downcast::<Element>() {
            if only.is_some() {
                return None;
            }
            only = Some(DomRoot::from_ref(element));
        } else if !is_blank(&child) {
            return None;
        }
    }
    only
}

fn is_empty(node: &Node) -> bool {
    node.children().all(|child| is_blank(&child))
}

/// Whether this is white space or a comment.
fn is_blank(node: &Node) -> bool {
    if node.is::<Element>() {
        return false;
    }
    match node.downcast::<CharacterData>() {
        Some(text) => node.is::<Comment>() || text.data().chars().all(|c| c.is_ascii_whitespace()),
        None => true,
    }
}

/// Whether the box is a visible block whose background fills all of it and nothing more.
fn is_plain_block(style: &ComputedValues) -> bool {
    has_plain_box(style) && has_no_effects(style) && has_plain_background(style)
}

/// Whether nothing moves, cuts, mixes or adds to what the box shows. Its opacity is not asked for,
/// because the picture has it.
fn has_no_effects(style: &ComputedValues) -> bool {
    let box_style = style.get_box();
    let effects = style.get_effects();
    let svg = style.get_svg();
    box_style.transform.0.is_empty() &&
        box_style.rotate == GenericRotate::None &&
        box_style.scale == GenericScale::None &&
        box_style.translate == GenericTranslate::None &&
        effects.filter.0.is_empty() &&
        effects.box_shadow.0.is_empty() &&
        effects.mix_blend_mode == ComputedMixBlendMode::Normal &&
        svg.clip_path == ClipPath::None &&
        svg.mask_image
            .0
            .iter()
            .all(|image| matches!(image, Image::None)) &&
        style.get_outline().outline_style.none_or_hidden() &&
        matches!(style.get_border().border_image_source, Image::None)
}

/// Whether the background starts at the box's corner and is cut at its edges.
fn has_plain_background(style: &ComputedValues) -> bool {
    let background = style.get_background();
    let is_zero = |value: &LengthPercentage| value.to_used_value(Au::from_px(100)) == Au::zero();
    background.background_position_x.0.iter().all(is_zero) &&
        background.background_position_y.0.iter().all(is_zero) &&
        background
            .background_clip
            .0
            .iter()
            .all(|clip| *clip != BackgroundClip::Text) &&
        background
            .background_attachment
            .0
            .iter()
            .all(|attachment| *attachment != BackgroundAttachment::Fixed)
}

/// Whether the box is a block that is as large as its width and height say.
fn has_plain_box(style: &ComputedValues) -> bool {
    let position = style.get_position();
    let display = style.get_box().display;
    let is_zero_margin = |margin: &Margin| match margin {
        Margin::LengthPercentage(value) => value.to_used_value(Au::from_px(100)) == Au::zero(),
        _ => false,
    };
    let margin = style.get_margin();
    let padding = style.get_padding();
    let border = style.get_border();
    !display.is_none() &&
        display.outside() == DisplayOutside::Block &&
        style.get_inherited_box().visibility == Visibility::Visible &&
        style.get_box().position == ComputedPosition::Static &&
        !style.get_box().float.is_floating() &&
        position.min_width == Size::Auto &&
        position.min_height == Size::Auto &&
        position.max_width == MaxSize::None &&
        position.max_height == MaxSize::None &&
        position.aspect_ratio == AspectRatio::auto() &&
        [
            &margin.margin_top,
            &margin.margin_right,
            &margin.margin_bottom,
            &margin.margin_left,
        ]
        .into_iter()
        .all(is_zero_margin) &&
        [
            &padding.padding_top,
            &padding.padding_right,
            &padding.padding_bottom,
            &padding.padding_left,
        ]
        .into_iter()
        .all(|padding| padding.0.to_used_value(Au::from_px(100)) == Au::zero()) &&
        [
            border.border_top_style,
            border.border_right_style,
            border.border_bottom_style,
            border.border_left_style,
        ]
        .into_iter()
        .all(|style| style.none_or_hidden()) &&
        [
            &border.border_top_left_radius,
            &border.border_top_right_radius,
            &border.border_bottom_right_radius,
            &border.border_bottom_left_radius,
        ]
        .into_iter()
        .all(|radius| radius.0.is_zero())
}

/// A conic gradient over a box of this size. `None` for another gradient, and for one with color
/// hints or with colors that are not mixed in sRGB.
fn conic_gradient(
    style: &ComputedValues,
    gradient: &Gradient,
    box_size: (f32, f32),
) -> Option<ConicGradient> {
    let Gradient::Conic {
        angle,
        position,
        color_interpolation_method,
        items,
        flags,
    } = gradient
    else {
        return None;
    };
    if color_interpolation_method.space != ColorSpace::Srgb {
        return None;
    }
    let stops = items
        .iter()
        .map(|item| {
            let (color, position) = match item {
                GradientItem::SimpleColorStop(color) => (color, None),
                GradientItem::ComplexColorStop { color, position } => (
                    color,
                    Some(match position {
                        AngleOrPercentage::Percentage(percentage) => percentage.0,
                        AngleOrPercentage::Angle(angle) => angle.degrees() / 360.,
                    }),
                ),
                GradientItem::InterpolationHint(_) => return None,
            };
            Some((position, color_to_rgba(&style.resolve_color(color))))
        })
        .collect::<Option<Vec<_>>>()?;
    let center = |value: &LengthPercentage, basis: f32| {
        value.to_used_value(Au::from_f32_px(basis)).to_f32_px()
    };
    Some(ConicGradient {
        box_size,
        center: (
            center(&position.horizontal, box_size.0),
            center(&position.vertical, box_size.1),
        ),
        angle: angle.radians(),
        stops,
        repeating: flags.contains(GradientFlags::REPEATING),
    })
}
