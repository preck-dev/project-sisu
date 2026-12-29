/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Real HTML in the `<foreignObject>` elements of an inline SVG.
//!
//! The library that draws the picture of an inline SVG knows nothing of HTML. So layout lays out
//! the content of a `<foreignObject>` itself and paints it, and the picture is cut into parts: what
//! is painted below the first `<foreignObject>`, what is between two of them, and what is above
//! the last one.
//!
//! That is only right while nothing between the `<svg>` and the `<foreignObject>` acts on a group
//! as a whole, such as opacity or a clip path: a part of a group is not the group. Other than the
//! `<foreignObject>`'s clip to its own box, only transforms are followed. What cannot be shown this
//! way is left to [`ForeignObjectFill`](super::foreign_object::ForeignObjectFill), or left out.

use html5ever::{local_name, ns};
use js::context::JSContext;
use layout_api::{SVGHtml, SVGHtmlBox, SVGLength, SVGViewBox};
use malloc_size_of_derive::MallocSizeOf;
use rustc_hash::FxHashSet;
use style::computed_values::isolation::T as Isolation;
use style::computed_values::mix_blend_mode::T as MixBlendMode;
use style::computed_values::position::T as Position;
use style::values::computed::basic_shape::ClipPath;
use style::values::computed::image::Image;
use style::values::generics::transform::{GenericRotate, GenericScale, GenericTranslate};
use stylo_atoms::Atom;

use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::document::Document;
use crate::dom::element::Element;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::Node;
use crate::dom::svg::svgdefselement::SVGDefsElement;
use crate::dom::svg::svgsvgelement::SVGSVGElement;
use crate::dom::svg::svguseelement::{SVGUseElement, UseReference};

/// Each `<foreignObject>` that layout shows makes one more picture of the whole SVG, so one SVG
/// only gets so many. Those after the last are left out.
const MAX_BOXES: usize = 16;

const IDENTITY: [f32; 6] = [1., 0., 0., 1., 0., 0.];

/// The `<foreignObject>` elements of an `<svg>` that layout can show.
#[derive(MallocSizeOf)]
pub(crate) struct HtmlPlan {
    /// Their places in the tree of the `<svg>`, in preorder.
    indices: Vec<usize>,
    /// What layout has to know, without the pictures.
    html: SVGHtml,
}

impl HtmlPlan {
    /// Read from the current styles and attributes what layout can show. This does not cause a
    /// reflow.
    pub(crate) fn new(svg: &SVGSVGElement) -> Self {
        let root = svg.upcast::<Node>();
        let element = svg.upcast::<Element>();
        let root_transform = match attribute(element, "transform") {
            None => Some(IDENTITY),
            Some(value) => parse_transform(&value).filter(|transform| is_finite(transform)),
        };
        let view_box = view_box(element);
        // A size can be too small or a number too large for the precision that layout uses.
        let is_view_box_usable = view_box.as_ref().is_none_or(|view_box| {
            is_finite(&[view_box.x, view_box.y, view_box.width, view_box.height]) &&
                view_box.width > 0. &&
                view_box.height > 0.
        });
        let mut plan = Self {
            indices: Vec::new(),
            html: SVGHtml {
                boxes: Vec::new(),
                view_box,
                root_transform: root_transform.unwrap_or(IDENTITY),
            },
        };
        // The picture has these, and the HTML would not.
        if has_group_attribute(element) || root_transform.is_none() || !is_view_box_usable {
            return plan;
        }
        // The content of a group that a `<use>` shows again cannot be cut apart.
        let used: FxHashSet<Atom> = root
            .traverse_preorder(ShadowIncluding::No)
            .filter_map(|node| {
                match node
                    .downcast::<SVGUseElement>()
                    .and_then(SVGUseElement::reference)?
                {
                    UseReference::InPage(id) => Some(id),
                    UseReference::InFile(_) => None,
                }
            })
            .collect();

        for (index, node) in root.traverse_preorder(ShadowIncluding::No).enumerate() {
            if plan.indices.len() == MAX_BOXES {
                break;
            }
            let Some(html_box) = html_box(root, &node, &used) else {
                continue;
            };
            plan.indices.push(index);
            plan.html.boxes.push(html_box);
        }
        plan
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub(crate) fn indices(&self) -> &[usize] {
        &self.indices
    }

    pub(crate) fn into_parts(self) -> (Vec<usize>, SVGHtml) {
        (self.indices, self.html)
    }

    /// Whether `html` was made from a plan like this one.
    pub(crate) fn is_same_as(&self, html: Option<&SVGHtml>) -> bool {
        let Some(html) = html else {
            return self.is_empty();
        };
        html.view_box == self.html.view_box &&
            html.root_transform == self.html.root_transform &&
            html.boxes.len() == self.html.boxes.len() &&
            html.boxes.iter().zip(&self.html.boxes).all(|(old, new)| {
                old.node == new.node &&
                    old.transform == new.transform &&
                    old.x == new.x &&
                    old.y == new.y &&
                    old.width == new.width &&
                    old.height == new.height
            })
    }
}

/// What layout has to know of `node`, if it is a `<foreignObject>` that it can show.
fn html_box(root: &Node, node: &Node, used: &FxHashSet<Atom>) -> Option<SVGHtmlBox> {
    let element = node.downcast::<Element>()?;
    if *element.namespace() != ns!(svg) || &**element.local_name() != "foreignObject" {
        return None;
    }

    // The element and what is between it and the `<svg>`, from the inside out.
    let mut path = vec![DomRoot::from_ref(element)];
    loop {
        let parent = path.last()?.upcast::<Node>().GetParentElement()?;
        if parent.upcast::<Node>() == root {
            break;
        }
        // Anything else, such as `<defs>`, `<switch>` or a nested `<svg>`, does more than to group.
        if *parent.namespace() != ns!(svg) || !matches!(&**parent.local_name(), "g" | "a") {
            return None;
        }
        path.push(parent);
    }

    let mut transform = IDENTITY;
    for element in path.iter().rev() {
        if has_group_attribute(element) ||
            !has_only_transforms(element) ||
            element.get_id().is_some_and(|id| used.contains(&id))
        {
            return None;
        }
        if let Some(value) = attribute(element, "transform") {
            transform = multiply(transform, parse_transform(&value)?);
        }
    }
    // With NaN a plan would never be equal to itself, and each reflow would make a new one.
    if !is_finite(&transform) {
        return None;
    }

    let style = element.style_without_reflow()?;
    if style.get_box().position != Position::Static ||
        attribute(element, "systemLanguage").is_some() ||
        attribute(element, "transform-origin").is_some()
    {
        return None;
    }

    // A missing attribute is 0, and a box without a size is not shown.
    let length = |name: &str| match attribute(element, name) {
        None => Some(SVGLength::Number(0.)),
        Some(value) => parse_length(&value),
    };
    let size = |name: &str| {
        length(name).filter(|length| match length {
            SVGLength::Number(value) | SVGLength::Fraction(value) => *value > 0.,
        })
    };
    Some(SVGHtmlBox {
        node: node.to_opaque(),
        transform,
        x: length("x")?,
        y: length("y")?,
        width: size("width")?,
        height: size("height")?,
        picture_above: None,
        previous_picture_above: None,
    })
}

fn is_finite(values: &[f32]) -> bool {
    values.iter().all(|value| value.is_finite())
}

fn parse_transform(value: &str) -> Option<[f32; 6]> {
    let transform: svgtypes::Transform = value.parse().ok()?;
    let svgtypes::Transform { a, b, c, d, e, f } = transform;
    Some([a, b, c, d, e, f].map(|value| value as f32))
}

/// The product of two matrices in the form of `matrix()`: `second` is applied first.
fn multiply(first: [f32; 6], second: [f32; 6]) -> [f32; 6] {
    let [a, b, c, d, e, f] = first;
    let [g, h, i, j, k, l] = second;
    [
        a * g + c * h,
        b * g + d * h,
        a * i + c * j,
        b * i + d * j,
        a * k + c * l + e,
        b * k + d * l + f,
    ]
}

/// The attribute without a namespace. Unlike `Element::get_attribute_string_value`, this takes the
/// names of SVG that have capital letters.
fn attribute(element: &Element, name: &str) -> Option<String> {
    element
        .attrs()
        .borrow()
        .iter()
        .find(|attribute| *attribute.namespace() == ns!() && &**attribute.local_name() == name)
        .map(|attribute| String::from(attribute.value().trim()))
}

fn parse_length(value: &str) -> Option<SVGLength> {
    let number = |value: &str| value.parse::<f32>().ok().filter(|value| value.is_finite());
    match value.strip_suffix('%') {
        Some(percentage) => Some(SVGLength::Fraction(number(percentage)? / 100.)),
        None => number(value.strip_suffix("px").unwrap_or(value)).map(SVGLength::Number),
    }
}

/// Whether the element has an attribute that the picture's parser applies to the group as a whole.
fn has_group_attribute(element: &Element) -> bool {
    ["clip-path", "filter", "mask"]
        .iter()
        .any(|name| attribute(element, name).is_some_and(|value| value != "none"))
}

/// Whether the styles of the element move it with the `transform` attribute at most.
fn has_only_transforms(element: &Element) -> bool {
    let Some(style) = element.style_without_reflow() else {
        return false;
    };
    let box_style = style.get_box();
    let effects = style.get_effects();
    let svg = style.get_svg();
    !box_style.display.is_none() &&
        box_style.transform.0.is_empty() &&
        box_style.rotate == GenericRotate::None &&
        box_style.scale == GenericScale::None &&
        box_style.translate == GenericTranslate::None &&
        box_style.isolation == Isolation::Auto &&
        effects.opacity == 1. &&
        effects.filter.0.is_empty() &&
        effects.mix_blend_mode == MixBlendMode::Normal &&
        svg.clip_path == ClipPath::None &&
        svg.mask_image
            .0
            .iter()
            .all(|image| matches!(image, Image::None))
}

fn view_box(element: &Element) -> Option<SVGViewBox> {
    let view_box: svgtypes::ViewBox = attribute(element, "viewBox")?.parse().ok()?;
    let ratio = attribute(element, "preserveAspectRatio")
        .and_then(|value| value.parse::<svgtypes::AspectRatio>().ok());
    let (align, slice) = match ratio {
        None => (Some((0.5, 0.5)), false),
        Some(ratio) => {
            use svgtypes::Align;
            let align = match ratio.align {
                Align::None => None,
                Align::XMinYMin => Some((0., 0.)),
                Align::XMidYMin => Some((0.5, 0.)),
                Align::XMaxYMin => Some((1., 0.)),
                Align::XMinYMid => Some((0., 0.5)),
                Align::XMidYMid => Some((0.5, 0.5)),
                Align::XMaxYMid => Some((1., 0.5)),
                Align::XMinYMax => Some((0., 1.)),
                Align::XMidYMax => Some((0.5, 1.)),
                Align::XMaxYMax => Some((1., 1.)),
            };
            (align, ratio.slice)
        },
    };
    Some(SVGViewBox {
        x: view_box.x as f32,
        y: view_box.y as f32,
        width: view_box.w as f32,
        height: view_box.h as f32,
        align,
        slice,
    })
}

/// Cut a copy of the tree of an `<svg>` down to one part: what comes after the `<foreignObject>`
/// number `part - 1` and before the next one. `boxes` are the copies of the `<foreignObject>`
/// elements, which are taken out. Returns whether anything is left to draw.
pub(crate) fn keep_part(
    cx: &mut JSContext,
    document: &Document,
    root: &Node,
    boxes: &[&Node],
    part: usize,
) -> bool {
    // What a `<use>` in the part may still need, although it is drawn in another one.
    let elsewhere = SVGDefsElement::new(cx, local_name!("defs"), None, document, None);
    let mut walk = Walk {
        boxes,
        part,
        current: 0,
        has_content: false,
    };
    walk.children(cx, root, elsewhere.upcast());
    let _ = root.AppendChild(cx, elsewhere.upcast());
    walk.has_content
}

struct Walk<'a> {
    boxes: &'a [&'a Node],
    part: usize,
    /// The part that the walk is in.
    current: usize,
    has_content: bool,
}

impl Walk<'_> {
    fn children(&mut self, cx: &mut JSContext, parent: &Node, elsewhere: &Node) {
        let children: Vec<_> = parent.children().collect();
        for child in children {
            let Some(element) = child.downcast::<Element>() else {
                continue;
            };
            if self.boxes.get(self.current) == Some(&&*child) {
                self.current += 1;
                let _ = parent.RemoveChild(cx, &child);
                continue;
            }
            match &**element.local_name() {
                "g" | "a" => self.children(cx, &child, elsewhere),
                // These are not drawn where they are.
                "clipPath" | "defs" | "desc" | "filter" | "linearGradient" | "marker" |
                "mask" | "metadata" | "pattern" | "radialGradient" | "style" | "symbol" |
                "title" => {},
                _ if self.current == self.part => self.has_content = true,
                _ => {
                    let has_id = child
                        .traverse_preorder(ShadowIncluding::No)
                        .filter_map(DomRoot::downcast::<Element>)
                        .any(|element| element.get_id().is_some());
                    if has_id {
                        let _ = elsewhere.AppendChild(cx, &child);
                    } else {
                        let _ = parent.RemoveChild(cx, &child);
                    }
                },
            }
        }
    }
}
