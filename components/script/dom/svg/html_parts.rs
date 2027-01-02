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
//! A part of a group is not the group. So where a group between the `<svg>` and a
//! `<foreignObject>` has an opacity, the picture is also cut where the group begins and ends, and
//! layout paints what is between as one. A clip path does the same to each part as to the whole;
//! layout clips the HTML with it where its shape is one rectangle, circle or ellipse. Other than
//! these, only transforms are followed. What cannot be shown this way (a filter, a mask, a blend
//! mode, other clip paths) is left to
//! [`ForeignObjectFill`](super::foreign_object::ForeignObjectFill), or left out.

use html5ever::{LocalName, local_name, ns};
use js::context::{JSContext, NoGC};
use layout_api::{
    SVGHtml, SVGHtmlBox, SVGHtmlClip, SVGHtmlCut, SVGHtmlStep, SVGLength, SVGViewBox,
    svg_element_hides_its_content,
};
use malloc_size_of_derive::MallocSizeOf;
use percent_encoding::percent_decode_str;
use rustc_hash::{FxHashMap, FxHashSet};
use style::computed_values::isolation::T as Isolation;
use style::computed_values::mix_blend_mode::T as MixBlendMode;
use style::computed_values::position::T as Position;
use style::dom::OpaqueNode;
use style::values::computed::basic_shape::ClipPath;
use style::values::computed::image::Image;
use style::values::computed::{Size, TransformOrigin, Visibility};
use style::values::generics::transform::{GenericRotate, GenericScale, GenericTranslate};
use stylo_atoms::Atom;

use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::characterdata::comment::Comment;
use crate::dom::document::Document;
use crate::dom::element::Element;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::svg::svgdefselement::SVGDefsElement;
use crate::dom::svg::svgsvgelement::SVGSVGElement;
use crate::dom::svg::svguseelement::{SVGUseElement, UseReference};

/// Each cut makes one more picture of the whole SVG, so one SVG only gets so many: with the first
/// picture 17. A `<foreignObject>` is one cut and a group two. What does not fit is left out.
const MAX_CUTS: usize = 16;

const IDENTITY: [f32; 6] = [1., 0., 0., 1., 0., 0.];

/// The `<foreignObject>` elements of an `<svg>` that layout can show.
#[derive(MallocSizeOf)]
pub(crate) struct HtmlPlan {
    /// Their places in the tree of the `<svg>`, in preorder.
    indices: Vec<usize>,
    /// Those of the groups around them that layout paints as a whole, in the order in which they
    /// begin.
    groups: Vec<usize>,
    /// What layout has to know, without the pictures.
    html: SVGHtml,
}

impl HtmlPlan {
    /// Read from the current styles and attributes what layout can show. This does not cause a
    /// reflow.
    pub(crate) fn new(svg: &SVGSVGElement) -> Self {
        let root = svg.upcast::<Node>();
        let element = svg.upcast::<Element>();
        // Most are icons without a `<foreignObject>`, which need nothing of what follows.
        let has_foreign_object = root
            .traverse_preorder(ShadowIncluding::No)
            .filter_map(DomRoot::downcast::<Element>)
            .any(|element| &**element.local_name() == "foreignObject");
        if !has_foreign_object {
            return Self {
                indices: Vec::new(),
                groups: Vec::new(),
                html: SVGHtml {
                    boxes: Vec::new(),
                    cuts: Vec::new(),
                    view_box: None,
                    root_transform: IDENTITY,
                },
            };
        }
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
            groups: Vec::new(),
            html: SVGHtml {
                boxes: Vec::new(),
                cuts: Vec::new(),
                view_box,
                root_transform: root_transform.unwrap_or(IDENTITY),
            },
        };
        // The picture has these, and the HTML would not.
        if has_group_attribute(element) ||
            attribute(element, "clip-path").is_some_and(|value| value != "none") ||
            root_transform.is_none() ||
            !is_view_box_usable
        {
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

        let mut places = FxHashMap::default();
        let mut open: Vec<OpaqueNode> = Vec::new();
        let cut = |node, step| SVGHtmlCut {
            node,
            step,
            picture_above: None,
            previous_picture_above: None,
        };
        for (index, node) in root.traverse_preorder(ShadowIncluding::No).enumerate() {
            // Each open group still needs the cut at its end.
            if plan.html.cuts.len() + open.len() >= MAX_CUTS {
                break;
            }
            places.insert(node.to_opaque(), index);
            let Some((html_box, groups)) = html_box(root, &node, &used) else {
                continue;
            };
            let kept = open
                .iter()
                .zip(&groups)
                .take_while(|(open, (group, _))| *open == group)
                .count();
            let ends = open.len() - kept;
            let starts = groups.len() - kept;
            if plan.html.cuts.len() + ends + starts + 1 + groups.len() > MAX_CUTS {
                continue;
            }
            while open.len() > kept {
                let group = open.pop().expect("Longer than `kept`");
                plan.html.cuts.push(cut(group, SVGHtmlStep::GroupEnd));
            }
            for (group, opacity) in &groups[kept..] {
                let Some(place) = places.get(group) else {
                    continue;
                };
                plan.groups.push(*place);
                open.push(*group);
                plan.html
                    .cuts
                    .push(cut(*group, SVGHtmlStep::GroupStart(*opacity)));
            }
            plan.html.cuts.push(cut(
                node.to_opaque(),
                SVGHtmlStep::Box(plan.html.boxes.len()),
            ));
            plan.indices.push(index);
            plan.html.boxes.push(html_box);
        }
        while let Some(group) = open.pop() {
            plan.html.cuts.push(cut(group, SVGHtmlStep::GroupEnd));
        }
        plan
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub(crate) fn into_parts(self) -> (Vec<usize>, Vec<usize>, SVGHtml) {
        (self.indices, self.groups, self.html)
    }

    /// Whether `html` was made from a plan like this one.
    pub(crate) fn is_same_as(&self, html: Option<&SVGHtml>) -> bool {
        let Some(html) = html else {
            return self.is_empty();
        };
        html.view_box == self.html.view_box &&
            html.root_transform == self.html.root_transform &&
            html.boxes == self.html.boxes &&
            html.cuts.len() == self.html.cuts.len() &&
            html.cuts
                .iter()
                .zip(&self.html.cuts)
                .all(|(old, new)| old.node == new.node && old.step == new.step)
    }
}

/// The groups around a box that are painted as a whole, with their opacity, from the outside in.
type Groups = Vec<(OpaqueNode, f32)>;

/// What layout has to know of `node`, if it is a `<foreignObject>` that it can show.
fn html_box(root: &Node, node: &Node, used: &FxHashSet<Atom>) -> Option<(SVGHtmlBox, Groups)> {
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
        // A `<switch>` draws one of its children. Anything else, such as `<defs>` or a nested
        // `<svg>`, does more than to group.
        let is_group = match &**parent.local_name() {
            "g" | "a" => true,
            "switch" => switch_child(&parent).as_ref() == path.last(),
            _ => false,
        };
        if *parent.namespace() != ns!(svg) || !is_group {
            return None;
        }
        path.push(parent);
    }

    let mut transform = IDENTITY;
    let mut groups = Vec::new();
    let mut clips = Vec::new();
    for (depth, element) in path.iter().enumerate().rev() {
        let is_box = depth == 0;
        if has_group_attribute(element) ||
            !has_only_transforms(element) ||
            element.get_id().is_some_and(|id| used.contains(&id))
        {
            return None;
        }
        if let Some(value) = attribute(element, "transform") {
            transform = multiply(transform, parse_transform(&value)?);
        }
        if let Some(id) = clip_reference(element, is_box).ok()? {
            let mut clip = clip_shape(root, &id)?;
            // Of the bounding box of a group, nothing is known here.
            if clip.of_box && !is_box {
                return None;
            }
            if !clip.of_box {
                clip.transform = multiply(transform, clip.transform);
                if !is_finite(&clip.transform) {
                    return None;
                }
            } else {
                // The box is in the same user units as its element.
                clip.transform = transform;
            }
            clips.push(clip);
        }
        // The box itself has its opacity from its style.
        let opacity = element.style_without_reflow()?.get_effects().opacity;
        if !is_box && opacity < 1. {
            groups.push((element.upcast::<Node>().to_opaque(), opacity));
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
    // `width` and `height` are CSS properties, to which the attributes are only hints.
    let position = style.get_position();
    let html_box = SVGHtmlBox {
        node: node.to_opaque(),
        transform,
        x: length("x")?,
        y: length("y")?,
        width: css_length(&position.width)?,
        height: css_length(&position.height)?,
        clips,
    };
    Some((html_box, groups))
}

/// A `width` or `height` that gives a box a size: a length or a percentage above zero. `None` for
/// `auto`, which is 0 here, and for a `calc()` of both.
fn css_length(size: &Size) -> Option<SVGLength> {
    let Size::LengthPercentage(value) = size else {
        return None;
    };
    if let Some(length) = value.0.to_length() {
        return (length.px() > 0.).then(|| SVGLength::Number(length.px()));
    }
    let fraction = value.0.to_percentage()?.0;
    (fraction > 0.).then_some(SVGLength::Fraction(fraction))
}

/// The id of the `<clipPath>` that clips `element`, if one does. An error where it is clipped in a
/// way that layout cannot follow.
fn clip_reference(element: &Element, is_box: bool) -> Result<Option<Atom>, ()> {
    let style = element.style_without_reflow().ok_or(())?;
    // The picture has the attributes of the element, but not the rules of the page.
    let is_inline = attribute(element, "style").is_some_and(|value| value.contains("clip-path"));
    match &style.get_svg().clip_path {
        ClipPath::None if is_inline => Ok(None),
        ClipPath::None => match attribute(element, "clip-path") {
            None => Ok(None),
            Some(value) if value == "none" => Ok(None),
            Some(value) => local_reference(&value).map(Some).ok_or(()),
        },
        // The box has no picture that would have to agree with it.
        ClipPath::Url(url) if is_box || is_inline => {
            let url = url.url().ok_or(())?;
            let id = percent_decode_str(url.fragment().ok_or(())?).decode_utf8_lossy();
            let base = element.owner_document().base_url().into_url();
            if url[..url::Position::AfterQuery] != base[..url::Position::AfterQuery] {
                return Err(());
            }
            Ok(Some(Atom::from(&*id)))
        },
        _ => Err(()),
    }
}

/// The id in a `url(#id)`.
fn local_reference(value: &str) -> Option<Atom> {
    let inner = value.strip_prefix("url(")?.strip_suffix(')')?.trim();
    let inner = inner.trim_matches(|character| character == '"' || character == '\'');
    let id = inner.strip_prefix('#')?;
    (!id.is_empty()).then(|| Atom::from(id))
}

/// The shape of the `<clipPath>` with this id in the `<svg>`, if it is one that layout can clip
/// with. Its transform is the one of the `<clipPath>` and the shape alone.
fn clip_shape(root: &Node, id: &Atom) -> Option<SVGHtmlClip> {
    let clip_path = root
        .traverse_preorder(ShadowIncluding::No)
        .filter_map(DomRoot::downcast::<Element>)
        .find(|element| element.get_id().as_ref() == Some(id))?;
    if *clip_path.namespace() != ns!(svg) ||
        &**clip_path.local_name() != "clipPath" ||
        attribute(&clip_path, "clip-path").is_some()
    {
        return None;
    }
    // The picture's parser moves and clips by what the styles say, and layout does not.
    if !is_placed_by_attributes_only(&clip_path) {
        return None;
    }
    let mut children = clip_path
        .upcast::<Node>()
        .children()
        .filter_map(DomRoot::downcast::<Element>)
        .filter(|element| !matches!(&**element.local_name(), "desc" | "title"));
    let shape = children.next()?;
    if children.next().is_some() ||
        *shape.namespace() != ns!(svg) ||
        attribute(&shape, "clip-path").is_some() ||
        !is_placed_by_attributes_only(&shape)
    {
        return None;
    }
    let style = shape.style_without_reflow()?;
    if style.get_box().display.is_none() ||
        style.get_inherited_box().visibility != Visibility::Visible
    {
        return None;
    }

    let of_box = match attribute(&clip_path, "clipPathUnits").as_deref() {
        None | Some("userSpaceOnUse") => false,
        Some("objectBoundingBox") => true,
        Some(_) => return None,
    };
    let mut transform = IDENTITY;
    for element in [&clip_path, &shape] {
        if let Some(value) = attribute(element, "transform") {
            // In fractions of a box a transform would mean something else.
            if of_box {
                return None;
            }
            transform = multiply(transform, parse_transform(&value)?);
        }
    }

    let length = |name: &str| match attribute(&shape, name) {
        None => Some(SVGLength::Number(0.)),
        Some(value) => parse_length(&value),
    };
    // Of a circle and an ellipse the edges are computed here, which needs plain numbers.
    let number = |name: &str| match length(name)? {
        SVGLength::Number(number) => Some(number),
        SVGLength::Fraction(_) => None,
    };
    let [x, y, width, height, radius_x, radius_y] = match &**shape.local_name() {
        "rect" => {
            let rx = attribute(&shape, "rx").filter(|value| value != "auto");
            let ry = attribute(&shape, "ry").filter(|value| value != "auto");
            let radius_x = rx.as_ref().or(ry.as_ref());
            let radius_y = ry.as_ref().or(rx.as_ref());
            let radius = |value: Option<&String>| match value {
                None => Some(SVGLength::Number(0.)),
                Some(value) => parse_length(value),
            };
            [
                length("x")?,
                length("y")?,
                length("width")?,
                length("height")?,
                radius(radius_x)?,
                radius(radius_y)?,
            ]
        },
        name @ ("circle" | "ellipse") => {
            let (rx, ry) = if name == "circle" {
                (number("r")?, number("r")?)
            } else {
                (number("rx")?, number("ry")?)
            };
            [
                number("cx")? - rx,
                number("cy")? - ry,
                2. * rx,
                2. * ry,
                rx,
                ry,
            ]
            .map(SVGLength::Number)
        },
        _ => return None,
    };
    Some(SVGHtmlClip {
        transform,
        x,
        y,
        width,
        height,
        radius_x,
        radius_y,
        of_box,
    })
}

/// Whether a `<clipPath>` or its shape is where its `transform` attribute puts it, and is not
/// clipped by its styles.
fn is_placed_by_attributes_only(element: &Element) -> bool {
    let Some(style) = element.style_without_reflow() else {
        return false;
    };
    let box_style = style.get_box();
    box_style.transform.0.is_empty() &&
        box_style.rotate == GenericRotate::None &&
        box_style.scale == GenericScale::None &&
        box_style.translate == GenericTranslate::None &&
        box_style.transform_origin == TransformOrigin::initial_value() &&
        attribute(element, "transform-origin").is_none() &&
        matches!(style.get_svg().clip_path, ClipPath::None)
}

/// The child that a `<switch>` draws. `None` as well where that depends on the languages of the
/// user. `requiredFeatures` is not asked for: SVG 2 has dropped it, and drawing programs write it
/// on the `<foreignObject>` that they want to have shown.
fn switch_child(switch: &Element) -> Option<DomRoot<Element>> {
    for child in switch.upcast::<Node>().children() {
        let Some(element) = child.downcast::<Element>() else {
            continue;
        };
        let name = &**element.local_name();
        if *element.namespace() != ns!(svg) ||
            (name != "foreignObject" && svg_element_hides_its_content(name))
        {
            continue;
        }
        if attribute(element, "systemLanguage").is_some() {
            return None;
        }
        // HTML is the one extension that there is.
        if attribute(element, "requiredExtensions").is_some_and(|value| {
            value.is_empty() ||
                value
                    .split_ascii_whitespace()
                    .any(|extension| extension != "http://www.w3.org/1999/xhtml")
        }) {
            continue;
        }
        return Some(DomRoot::from_ref(element));
    }
    None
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

/// Whether the element has an attribute that the picture's parser applies to the group as a whole,
/// and that layout cannot apply to the HTML.
fn has_group_attribute(element: &Element) -> bool {
    ["filter", "mask"]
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
        effects.filter.0.is_empty() &&
        effects.mix_blend_mode == MixBlendMode::Normal &&
        svg.mask_image
            .0
            .iter()
            .all(|image| matches!(image, Image::None))
}

fn view_box(element: &Element) -> Option<SVGViewBox> {
    parse_view_box(
        &attribute(element, "viewBox")?,
        attribute(element, "preserveAspectRatio").as_deref(),
    )
}

/// The values of the `viewBox` and `preserveAspectRatio` attributes, as layout takes them.
pub(crate) fn parse_view_box(view_box: &str, ratio: Option<&str>) -> Option<SVGViewBox> {
    let view_box: svgtypes::ViewBox = view_box.trim().parse().ok()?;
    let ratio = ratio.and_then(|value| value.trim().parse::<svgtypes::AspectRatio>().ok());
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

/// Make a copy of the tree of an `<svg>` ready to be written out once for all of its parts. `boxes`
/// are the copies of the `<foreignObject>` elements, which are taken out, and `groups` those of the
/// elements that layout paints as a whole. Part `n` is what comes after the cut number `n - 1` and
/// before the next one, where a cut is a box or the beginning or end of a group. What is drawn gets a comment
/// before and after it that says which part it is in. `nonce` begins these comments, and the page
/// does not know it.
pub(crate) fn mark_parts(
    cx: &mut JSContext,
    document: &Document,
    root: &Node,
    boxes: &[&Node],
    groups: &[&Node],
    nonce: &str,
) {
    let mut walk = Walk {
        document,
        boxes,
        groups,
        nonce,
        next_box: 0,
        current: 0,
    };
    walk.children(cx, root);
}

struct Walk<'a> {
    document: &'a Document,
    boxes: &'a [&'a Node],
    groups: &'a [&'a Node],
    nonce: &'a str,
    /// The box that the walk comes to next.
    next_box: usize,
    /// The part that the walk is in.
    current: usize,
}

impl Walk<'_> {
    fn children(&mut self, cx: &mut JSContext, parent: &Node) {
        let children: Vec<_> = parent.children().collect();
        for child in children {
            let Some(element) = child.downcast::<Element>() else {
                continue;
            };
            if self.boxes.get(self.next_box) == Some(&&*child) {
                self.next_box += 1;
                self.current += 1;
                let _ = parent.RemoveChild(cx, &child);
                continue;
            }
            match &**element.local_name() {
                "g" | "a" => self.group(cx, &child),
                "switch" if self.holds_next_box(cx.no_gc(), &child) => {
                    self.take_choice(cx, &child);
                    self.group(cx, &child);
                },
                // These are not drawn where they are.
                "clipPath" | "defs" | "desc" | "filter" | "linearGradient" | "marker" |
                "mask" | "metadata" | "pattern" | "radialGradient" | "style" | "symbol" |
                "title" => {},
                _ => {
                    let has_id = child
                        .traverse_preorder(ShadowIncluding::No)
                        .filter_map(DomRoot::downcast::<Element>)
                        .any(|element| element.get_id().is_some());
                    let start = format!("{} {} {}", self.nonce, self.current, u8::from(has_id));
                    self.comment(cx, parent, start, Some(&child));
                    let end = self.nonce.to_owned();
                    self.comment(cx, parent, end, child.GetNextSibling().as_deref());
                },
            }
        }
    }

    /// Walk through an element that only groups what is in it.
    fn group(&mut self, cx: &mut JSContext, group: &Node) {
        let is_cut = usize::from(self.groups.contains(&group));
        self.current += is_cut;
        self.children(cx, group);
        self.current += is_cut;
    }

    fn holds_next_box(&self, no_gc: &NoGC, node: &Node) -> bool {
        self.boxes
            .get(self.next_box)
            .is_some_and(|next| node.is_inclusive_ancestor_of(no_gc, next))
    }

    /// Leave a `<switch>` with nothing to choose but the child that holds the next box. The
    /// picture's parser would take another one, such as the text that stands in for the HTML. The
    /// others are moved into a `<defs>`, where a `<use>` still finds them.
    fn take_choice(&mut self, cx: &mut JSContext, switch: &Node) {
        let defs = SVGDefsElement::new(cx, local_name!("defs"), None, self.document, None);
        let children: Vec<_> = switch.children().collect();
        for child in children {
            let Some(element) = child.downcast::<Element>() else {
                continue;
            };
            if self.holds_next_box(cx.no_gc(), &child) {
                for name in ["requiredExtensions", "requiredFeatures"] {
                    element.remove_attribute(cx, &ns!(), &LocalName::from(name));
                }
            } else {
                let _ = defs.upcast::<Node>().AppendChild(cx, &child);
            }
        }
        let _ = switch.AppendChild(cx, defs.upcast());
    }

    fn comment(&self, cx: &mut JSContext, parent: &Node, data: String, before: Option<&Node>) {
        let comment = Comment::new(cx, DOMString::from(data), self.document, None);
        let _ = parent.InsertBefore(cx, comment.upcast(), before);
    }
}

/// Whether a part of the tree has a size that is a percentage of the size of its `<svg>`.
pub(crate) fn has_percentages(root: &Node) -> bool {
    root.traverse_preorder(ShadowIncluding::No)
        .skip(1)
        .filter_map(DomRoot::downcast::<Element>)
        .any(|element| {
            [
                "x",
                "y",
                "width",
                "height",
                "x1",
                "y1",
                "x2",
                "y2",
                "cx",
                "cy",
                "r",
                "rx",
                "ry",
                "stroke-width",
            ]
            .iter()
            .any(|name| attribute(&element, name).is_some_and(|value| value.ends_with('%')))
        })
}

/// Cut the source of a tree that [`mark_parts`] has seen into the sources of its `count` parts.
/// Each also tells whether it draws anything.
pub(crate) fn split_parts(source: &str, nonce: &str, count: usize) -> Vec<(String, bool)> {
    const END: &str = "</svg>";
    let marker = format!("<!--{nonce}");
    let mut pieces = source.split(&marker);
    let first = pieces.next().unwrap_or_default();
    // Each source, what a `<use>` in it may still need although it is drawn in another part, and
    // whether it draws anything.
    let mut parts = vec![(first.to_owned(), String::new(), false); count];
    for piece in pieces {
        let Some((header, text)) = piece.split_once("-->") else {
            continue;
        };
        // What follows a segment is in every part.
        let Some((part, has_id)) = header.trim_start().split_once(' ') else {
            parts
                .iter_mut()
                .for_each(|(source, ..)| source.push_str(text));
            continue;
        };
        let part: usize = part.parse().unwrap_or_default();
        for (index, (source, elsewhere, has_content)) in parts.iter_mut().enumerate() {
            if index == part {
                source.push_str(text);
                *has_content = true;
            } else if has_id == "1" {
                elsewhere.push_str(text);
            }
        }
    }
    parts
        .into_iter()
        .map(|(mut source, elsewhere, has_content)| {
            if !elsewhere.is_empty() && source.ends_with(END) {
                source.truncate(source.len() - END.len());
                source.extend(["<defs>", &elsewhere, "</defs>", END]);
            }
            (source, has_content)
        })
        .collect()
}
