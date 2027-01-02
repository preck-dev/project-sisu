/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use atomic_refcell::AtomicRefCell;
use base64::Engine as _;
use cssparser::Parser;
use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix, local_name, ns};
use js::context::{JSContext, NoGC};
use js::rust::HandleObject;
use layout_api::{SVGElementData, SVGHtml};
use net_traits::image_cache::SVG_PART_ATTRIBUTE;
use rustc_hash::FxHashSet;
use script_bindings::cell::DomRefCell;
use servo_url::ServoUrl;
use style::attr::{AttrValue, parse_double};
use style::parser::ParserContext;
use style::str::char_is_whitespace;
use style::stylesheets::Origin;
use style::values::specified::LengthPercentage;
use style_traits::ParsingMode;
use stylo_atoms::Atom;
use uuid::Uuid;
use xml5ever::serialize::TraversalScope;

use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{DomRoot, LayoutDom};
use crate::dom::bindings::str::DOMString;
use crate::dom::console::Console;
use crate::dom::document::Document;
use crate::dom::element::attributes::storage::AttrRef;
use crate::dom::element::{AttributeMutation, Element};
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::node::{
    ChildrenMutation, CloneChildrenFlag, Node, NodeDamage, NodeTraits, UnbindContext,
};
use crate::dom::svg::html_parts::{
    HtmlPlan, has_percentages, mark_parts, parse_view_box, split_parts,
};
use crate::dom::svg::inline_svg_pictures::{UsedElement, UsedId, UsedIds, svgs_around};
use crate::dom::svg::picture_style::{PictureStyle, make_opaque};
use crate::dom::svg::svg_file::FileDefinitions;
use crate::dom::svg::svgdefselement::SVGDefsElement;
use crate::dom::svg::svggelement::SVGGElement;
use crate::dom::svg::svggraphicselement::SVGGraphicsElement;
use crate::dom::svg::svgsymbolelement::SVGSymbolElement;
use crate::dom::svg::svguseelement::{SVGUseElement, UseReference};
use crate::dom::svg::used_copies::{CopyIds, PictureStyles, ShownCopy, UsedCopies};

#[dom_struct]
pub(crate) struct SVGSVGElement {
    svggraphicselement: SVGGraphicsElement,
    #[no_trace]
    uuid: Uuid,
    viewbox_ratio: Cell<Option<f32>>,
    // The XML source of subtree rooted at this SVG element, serialized into
    // a base64 encoded `data:` url. This is cached to avoid recomputation
    // on each layout and must be invalidated when the subtree changes.
    #[no_trace]
    cached_serialized_data_url: AtomicRefCell<Option<Result<ServoUrl, ()>>>,
    /// The picture before the current one. It is shown until the current one can be, so that a
    /// change of style does not leave a gap.
    #[no_trace]
    previous_serialized_data_url: AtomicRefCell<Option<ServoUrl>>,
    /// The page's styles that the cached source was made with, and the copies in it that `<use>`
    /// elements show.
    #[no_trace]
    serialized_styles: DomRefCell<PictureStyles>,
    /// The state of the page's elements that the cached source was made from.
    #[no_trace]
    serialized_content: DomRefCell<PictureContent>,
    /// Whether a look at what the cached source was made from was put off, because this element
    /// waited for an image. Which styles had changed by then is not known any more.
    is_update_put_off: Cell<bool>,
    /// What layout shows of the `<foreignObject>` elements, with the pictures that go above each.
    #[no_trace]
    #[ignore_malloc_size_of = "Shared with layout"]
    html: AtomicRefCell<Option<Arc<SVGHtml>>>,
    /// The size of the content box, as layout last told it. See [`Self::follows_size`].
    viewport_size: Cell<Option<(f32, f32)>>,
    /// Without a `viewBox`, whether the picture has percentages, which refer to that size.
    follows_size: Cell<bool>,
}

/// The state of the elements that a picture is made from, to find out whether they have changed.
#[derive(Default, MallocSizeOf, PartialEq)]
struct PictureContent {
    /// The version of what is inside of the `<svg>` itself.
    own_version: u64,
    /// Each id that a `<use>` in the picture refers to, with the element outside of the `<svg>` that
    /// has it. An id that no such element has is there as well, because one can get it later.
    used: Vec<(Atom, Option<UsedElement>)>,
    /// Each other file that is needed, with whether it was there.
    files: Vec<(ServoUrl, bool)>,
    /// The size that percentages refer to, if the picture depends on it.
    viewport: Option<(f32, f32)>,
}

impl PictureContent {
    fn used_ids(&self) -> impl Iterator<Item = &Atom> {
        self.used.iter().map(|(id, _)| id)
    }
}

/// Have each `<use>` in a tree of the picture refer to the copy that it shows, or to nothing.
fn link_uses(cx: &mut JSContext, nodes: &[DomRoot<Node>], uses: &[ShownCopy]) {
    for shown in uses {
        let Some(element) = nodes[shown.use_index].downcast::<Element>() else {
            continue;
        };
        for namespace in [ns!(), ns!(xlink)] {
            element.remove_attribute(cx, &namespace, &local_name!("href"));
        }
        if let Some(copy) = shown.copy {
            let href = AttrValue::String(format!("#{}", CopyIds::name(copy)));
            element.set_attribute(cx, &local_name!("href"), href);
        }
    }
}

/// Put `node`, a copy that a `<use>` shows, into a group, so that the `<use>` can refer to it by
/// `name`. The rules of a `<style>` in the picture may ask for the id that the original has. If the
/// `<use>` has to find the node itself, the group gets that id.
fn name_copy(
    cx: &mut JSContext,
    document: &Document,
    node: &Node,
    name: String,
    is_for_clip_path: bool,
) -> DomRoot<Node> {
    let group = SVGGElement::new(cx, local_name!("g"), None, document, None);
    let mut named = group.upcast::<Element>();
    // The size of the `<use>` counts for a symbol and an SVG, and a `<use>` in a `<clipPath>` cannot
    // show a group.
    let is_found_itself =
        is_for_clip_path || node.is::<SVGSymbolElement>() || node.is::<SVGSVGElement>();
    if is_found_itself && let Some(element) = node.downcast::<Element>() {
        if let Some(id) = element.get_id() {
            named.set_atomic_attribute(cx, &local_name!("id"), DOMString::from(&*id));
        }
        named = element;
    }
    named.set_atomic_attribute(cx, &local_name!("id"), DOMString::from(name));
    let _ = group.upcast::<Node>().AppendChild(cx, node);
    DomRoot::upcast(group)
}

/// Of the attributes of one element that have the same name in different namespaces, keep the one
/// without a namespace, or else the first. The source is written without prefixes, and the picture's
/// parser refuses a whole document in which an attribute is there twice, such as `href` with
/// `xlink:href`.
fn remove_doubled_attributes(cx: &mut JSContext, root: &Node) {
    for node in root.traverse_preorder(ShadowIncluding::No) {
        let Some(element) = node.downcast::<Element>() else {
            continue;
        };
        let doubled: Vec<_> = {
            let attributes = element.attrs().borrow();
            attributes
                .iter()
                .enumerate()
                .filter(|(index, attribute)| {
                    *attribute.namespace() != ns!() &&
                        attributes.iter().enumerate().any(|(other_index, other)| {
                            other.local_name() == attribute.local_name() &&
                                (*other.namespace() == ns!() || other_index < *index)
                        })
                })
                .map(|(_, attribute)| {
                    (
                        attribute.namespace().clone(),
                        attribute.local_name().clone(),
                    )
                })
                .collect()
        };
        for (namespace, local_name) in doubled {
            element.remove_attribute(cx, &namespace, &local_name);
        }
    }
}

impl SVGSVGElement {
    fn new_inherited(
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGSVGElement {
        SVGSVGElement {
            svggraphicselement: SVGGraphicsElement::new_inherited(local_name, prefix, document),
            uuid: Uuid::new_v4(),
            viewbox_ratio: Default::default(),
            cached_serialized_data_url: Default::default(),
            previous_serialized_data_url: Default::default(),
            serialized_styles: Default::default(),
            serialized_content: Default::default(),
            is_update_put_off: Default::default(),
            html: Default::default(),
            viewport_size: Default::default(),
            follows_size: Default::default(),
        }
    }

    #[cfg_attr(crown, allow(crown::unrooted_must_root))]
    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
        proto: Option<HandleObject>,
    ) -> DomRoot<SVGSVGElement> {
        Node::reflect_weak_referenceable_node_with_proto(
            cx,
            Rc::new(SVGSVGElement::new_inherited(local_name, prefix, document)),
            document,
            proto,
        )
    }

    /// Serialize the subtree if that was not done yet, or if the page has changed it, what it uses
    /// from elsewhere, or the styles of these since. Returns whether there is a new source. This is
    /// called after a reflow, when the styles are up to date. `used_copies` are for all the pictures
    /// that are updated after the same reflow.
    pub(crate) fn update_serialized_subtree(
        &self,
        cx: &mut js::context::JSContext,
        used_copies: &UsedCopies,
    ) -> bool {
        let is_serialized = self.cached_serialized_data_url.borrow().is_some();
        // One picture at a time: with a new one for each frame of a transition, none would ever
        // be ready. A background image can keep this element waiting as well, and it is not always
        // laid out again when that is there. So the document has to come back to it.
        if is_serialized && self.owner_window().is_waiting_for_image(self.upcast()) {
            self.is_update_put_off.set(true);
            self.owner_document()
                .inline_svg_pictures()
                .note_change(self);
            return false;
        }
        self.is_update_put_off.set(false);

        self.follows_size
            .set(self.viewbox_ratio.get().is_none() && has_percentages(self.upcast::<Node>()));
        let content = self.collect_content(cx.no_gc());
        let styles = PictureStyles::collect(cx, self, used_copies);

        let plan = HtmlPlan::new(self);

        let is_same = is_serialized &&
            *self.serialized_content.borrow() == content &&
            *self.serialized_styles.borrow() == styles &&
            plan.is_same_as(self.html.borrow().as_deref());
        if !is_same {
            let (source, html) = self.serialize_parts(cx, used_copies, &styles, plan);
            let is_new_html = self.set_html(html);
            if is_new_html {
                self.owner_window().note_new_svg_html();
            }
            self.unregister_picture();
            *self.serialized_content.borrow_mut() = content;
            *self.serialized_styles.borrow_mut() = styles;
            self.owner_document()
                .inline_svg_pictures()
                .register(self, self.serialized_content.borrow().used_ids());

            // Not every change shows in the source.
            if self.cached_serialized_data_url.borrow().as_ref() != Some(&source) {
                let old = self.cached_serialized_data_url.borrow_mut().replace(source);
                let stale = std::mem::replace(
                    &mut *self.previous_serialized_data_url.borrow_mut(),
                    old.and_then(Result::ok),
                );
                if let Some(stale) = stale {
                    self.evict_picture(&stale);
                }
                return true;
            }
            if is_new_html {
                return true;
            }
        }

        let previous = self.previous_serialized_data_url.borrow_mut().take();
        if let Some(previous) = previous {
            self.evict_picture(&previous);
        }
        self.evict_previous_pictures_above();
        false
    }

    /// Take on the size of the content box. Returns whether the picture has to be made again.
    pub(crate) fn set_viewport_size(&self, size: (f32, f32)) -> bool {
        self.viewport_size.replace(Some(size)) != Some(size)
    }

    /// Take on new content for layout, and let go of the pictures that are not needed any more.
    /// Returns whether it differs from the old one.
    fn set_html(&self, mut html: Option<SVGHtml>) -> bool {
        // As with the first picture, the one before stays until the new one can be shown.
        if let (Some(new), Some(old)) = (&mut html, self.html.borrow().as_deref()) {
            for new_cut in &mut new.cuts {
                let Some(old_cut) = old.cuts.iter().find(|old| {
                    old.node == new_cut.node &&
                        std::mem::discriminant(&old.step) ==
                            std::mem::discriminant(&new_cut.step)
                }) else {
                    continue;
                };
                new_cut.previous_picture_above = match &new_cut.picture_above {
                    // There is nothing to draw any more.
                    None => None,
                    url if *url == old_cut.picture_above => old_cut.previous_picture_above.clone(),
                    Some(_) => old_cut.picture_above.clone(),
                };
            }
        }
        if self.html.borrow().as_deref() == html.as_ref() {
            return false;
        }
        let old = std::mem::replace(&mut *self.html.borrow_mut(), html.map(Arc::new));
        for cut in old.iter().flat_map(|old| old.cuts.iter()) {
            let pictures = [&cut.picture_above, &cut.previous_picture_above];
            for url in pictures.into_iter().flatten() {
                self.evict_picture(url);
            }
        }
        true
    }

    /// Let go of the pictures that were shown above the `<foreignObject>` elements while the
    /// current ones were not ready.
    fn evict_previous_pictures_above(&self) {
        let Some(html) = self.html.borrow().clone() else {
            return;
        };
        if html
            .cuts
            .iter()
            .all(|cut| cut.previous_picture_above.is_none())
        {
            return;
        }
        let mut html = (*html).clone();
        let previous: Vec<_> = html
            .cuts
            .iter_mut()
            .filter_map(|cut| cut.previous_picture_above.take())
            .collect();
        *self.html.borrow_mut() = Some(Arc::new(html));
        for url in previous {
            self.evict_picture(&url);
        }
    }

    /// The pictures of the SVG and what layout shows between them. Without a `<foreignObject>`
    /// that layout can show, that is one picture.
    fn serialize_parts(
        &self,
        cx: &mut js::context::JSContext,
        used_copies: &UsedCopies,
        styles: &PictureStyles,
        plan: HtmlPlan,
    ) -> (Result<ServoUrl, ()>, Option<SVGHtml>) {
        if plan.is_empty() {
            let mut sources = self.serialize_pictures(cx, used_copies, styles, &[], &[]);
            return (sources.swap_remove(0).0, None);
        }
        let (indices, groups, mut html) = plan.into_parts();
        let mut sources = self
            .serialize_pictures(cx, used_copies, styles, &indices, &groups)
            .into_iter();
        let first = sources.next().map_or(Err(()), |(source, _)| source);
        for (cut, (source, has_content)) in html.cuts.iter_mut().zip(sources) {
            cut.picture_above = has_content.then_some(source.ok()).flatten();
        }
        (first, Some(html))
    }

    fn unregister_picture(&self) {
        self.owner_document()
            .inline_svg_pictures()
            .unregister(self, self.serialized_content.borrow().used_ids());
    }

    /// Whether the current picture was made while it needed this other file.
    pub(crate) fn has_picture_with_file(&self, url: &ServoUrl) -> bool {
        self.serialized_content
            .borrow()
            .files
            .iter()
            .any(|(file, _)| file == url)
    }

    /// Whether the page has changed something that the current picture was made from. Of the styles
    /// only those of used elements in an inline SVG that the last reflow has styled anew are taken
    /// into account, because their animations show here, and not if this element `is_restyled`
    /// itself: then it was already compared with them. A second update would let go of the old
    /// picture before the new one is ready. An element whose update was put off counts as outdated.
    ///
    /// A new rule can match a copy and no element of the page. That needs nothing here: with other
    /// style sheets the engine styles the whole page anew, and so each inline SVG.
    pub(crate) fn has_outdated_picture(
        &self,
        no_gc: &NoGC,
        used_ids: &UsedIds,
        is_restyled: bool,
    ) -> bool {
        if self.cached_serialized_data_url.borrow().is_none() {
            return false;
        }
        if self.is_update_put_off.get() {
            return true;
        }
        let content = self.serialized_content.borrow();
        if content.own_version != self.content_version(no_gc) {
            return true;
        }
        let this_svg = self.upcast::<Node>().to_opaque();
        content.used.iter().any(|(id, used)| {
            let used_id = used_ids.get(id);
            let now = used_id.and_then(|used_id| used_id.element_outside_of(this_svg));
            used.as_ref() != now ||
                (!is_restyled && now.is_some() && used_id.is_some_and(UsedId::is_restyled))
        })
    }

    /// Serialize the whole picture, or with `indices`, the places of `<foreignObject>` elements in
    /// the tree, one picture for each part between them. `groups` are the places of the elements
    /// around these that layout paints as a group: a part also ends where one begins or ends. The
    /// tree is written out once. Each also tells whether it draws anything.
    fn serialize_pictures(
        &self,
        cx: &mut js::context::JSContext,
        used_copies: &UsedCopies,
        styles: &PictureStyles,
        indices: &[usize],
        groups: &[usize],
    ) -> Vec<(Result<ServoUrl, ()>, bool)> {
        // The copies are made in a document that is not shown and runs no scripts, like the content
        // of a `<template>`. Otherwise an `<img onload>` in a `<foreignObject>` would call the page
        // again for each new picture, and without end if that changes the drawing.
        let inert_document = self
            .owner_document()
            .appropriate_template_contents_owner_document(cx);
        let copy_into_picture = |cx: &mut JSContext,
                                 node: &Node,
                                 style: &PictureStyle,
                                 uses: &[ShownCopy],
                                 laid_out: &[usize]| {
            let copy = Node::clone(
                cx,
                node,
                Some(&inert_document),
                CloneChildrenFlag::CloneChildren,
                None,
            );
            let nodes: Vec<_> = copy.traverse_preorder(ShadowIncluding::No).collect();
            style.apply(cx, &nodes, laid_out);
            link_uses(cx, &nodes, uses);
            nodes
        };

        let nodes = copy_into_picture(cx, self.upcast(), &styles.own, &styles.uses, indices);
        styles.own.apply_text_shadows(cx, &nodes);
        let cloned_node = &nodes[0];
        let nonce = Uuid::new_v4().simple().to_string();
        if !indices.is_empty() {
            let boxes: Vec<_> = indices.iter().map(|index| &*nodes[*index]).collect();
            let groups: Vec<_> = groups.iter().map(|index| &*nodes[*index]).collect();
            // Layout gives these their opacity, once for all that is in them.
            for group in groups.iter().filter_map(|node| node.downcast::<Element>()) {
                make_opaque(cx, group);
            }
            mark_parts(cx, &inert_document, cloned_node, &boxes, &groups, &nonce);
            // The image cache rasterizes each part only where it has something.
            if let Some(element) = cloned_node.downcast::<Element>() {
                element.set_attribute(
                    cx,
                    &LocalName::from(SVG_PART_ATTRIBUTE),
                    AttrValue::String(String::new()),
                );
            }
        }
        let mut definitions_from_files = FileDefinitions::default();
        // Each once, in an order that does not change from one picture to the next.
        let mut filters: BTreeSet<&str> = styles.own.filters().collect();
        if !styles.copies.is_empty() {
            // These are shown where they are used and not where they are written.
            let definitions =
                SVGDefsElement::new(cx, local_name!("defs"), None, &inert_document, None);
            let mut ids = CopyIds::default();
            for (index, copy) in styles.copies.iter().enumerate() {
                let Some(used_copy) = used_copies.get(&copy.source) else {
                    continue;
                };
                let nodes = copy_into_picture(cx, used_copy.root(), &copy.style, &copy.uses, &[]);
                filters.extend(copy.style.filters());
                let is_first = ids.is_first(&copy.source);
                for (index, node) in nodes.iter().enumerate() {
                    let Some(element) = node.downcast::<Element>() else {
                        continue;
                    };
                    if let Some(file) = used_copy.file() {
                        definitions_from_files.rename_references(cx, file, element);
                    }
                    if index > 0 && !is_first {
                        element.remove_attribute(cx, &ns!(), &local_name!("id"));
                    }
                }
                copy.style.apply_text_shadows(cx, &nodes);
                let name = CopyIds::name(index);
                let group = name_copy(cx, &inert_document, &nodes[0], name, copy.is_for_clip_path);
                let _ = definitions.upcast::<Node>().AppendChild(cx, &group);
            }
            // Where an id is there twice, the parser takes the last element for `url(#id)`. That
            // has to be the one of the `<svg>` itself.
            let first_child = cloned_node.GetFirstChild();
            let _ = cloned_node.InsertBefore(cx, definitions.upcast(), first_child.as_deref());
        }
        remove_doubled_attributes(cx, cloned_node);
        // Nothing reads this. It gives the picture a new address, so that it is drawn anew.
        if styles.web_fonts > 0 &&
            let Some(element) = cloned_node.downcast::<Element>()
        {
            element.set_attribute(
                cx,
                &LocalName::from("data-web-fonts"),
                AttrValue::String(styles.web_fonts.to_string()),
            );
        }
        // Without a `viewBox` the picture's own size is what percentages refer to.
        if self.follows_size.get() &&
            let Some((width, height)) = self.viewport_size.get() &&
            width > 0. &&
            height > 0. &&
            let Some(element) = cloned_node.downcast::<Element>()
        {
            for (name, value) in [
                (local_name!("width"), width),
                (local_name!("height"), height),
            ] {
                element.set_attribute(cx, &name, AttrValue::String(value.to_string()));
            }
        }

        // A group has a cut where it begins and one where it ends.
        let count = indices.len() + 2 * groups.len() + 1;
        let Ok(xml_source) = cloned_node.xml_serialize(TraversalScope::IncludeNode) else {
            return vec![(Err(()), false); count];
        };
        let xml_source: String = xml_source.into();
        let document = self.owner_document();
        let mut definitions =
            definitions_from_files.into_source(|url| document.loaded_svg_file(url));
        definitions.extend(filters);
        let parts = if indices.is_empty() {
            vec![(xml_source, true)]
        } else {
            split_parts(&xml_source, &nonce, count)
        };
        parts
            .into_iter()
            .map(|(mut xml_source, has_content)| {
                const END: &str = "</svg>";
                if !definitions.is_empty() && xml_source.ends_with(END) {
                    xml_source.truncate(xml_source.len() - END.len());
                    xml_source.push_str(&format!("<defs>{definitions}</defs>{END}"));
                }
                let base64_encoded_source =
                    base64::engine::general_purpose::STANDARD.encode(xml_source);
                let data_url = format!("data:image/svg+xml;base64,{base64_encoded_source}");
                let url = ServoUrl::parse(&data_url)
                    .map_err(|error| error!("Unable to parse serialized SVG data url: {error}"));
                (url, has_content)
            })
            .collect()
    }

    /// What the picture is made from now. What a `<use>` in it refers to counts, and what a `<use>`
    /// in one of these elements refers to. Each is there once, so symbols that use each other come
    /// to an end.
    fn collect_content(&self, no_gc: &NoGC) -> PictureContent {
        let mut ids = FxHashSet::default();
        let mut used = Vec::new();
        let mut files = Vec::new();
        let mut used_elements: Vec<DomRoot<Element>> = Vec::new();
        let mut root = Some(DomRoot::from_ref(self.upcast::<Node>()));
        let mut next = 0;
        while let Some(node) = root {
            for node in node.traverse_preorder_unrooted(no_gc, ShadowIncluding::No) {
                let id = match node
                    .downcast::<SVGUseElement>()
                    .and_then(SVGUseElement::reference)
                {
                    Some(UseReference::InPage(id)) => id,
                    Some(UseReference::InFile(reference)) => {
                        if !files.contains(&reference.file) {
                            files.push(reference.file);
                        }
                        continue;
                    },
                    None => continue,
                };
                if !ids.insert(id.clone()) {
                    continue;
                }
                let element = self.element_from_elsewhere(no_gc, &id);
                used.push((id, element.as_deref().map(UsedElement::new)));
                used_elements.extend(element);
            }
            root = used_elements
                .get(next)
                .map(|element| DomRoot::from_ref(element.upcast()));
            next += 1;
        }
        PictureContent {
            own_version: self.content_version(no_gc),
            used,
            files: self.owner_document().svg_files_behind(files),
            viewport: self.viewport_size.get().filter(|_| self.follows_size.get()),
        }
    }

    /// The version of everything inside of this element. A change of the element itself is left
    /// out: [`Self::attribute_mutated`] looks after that, and layout marks the element as dirty for
    /// each new picture.
    fn content_version(&self, no_gc: &NoGC) -> u64 {
        self.upcast::<Node>()
            .children_unrooted(no_gc)
            .map(|child| child.inclusive_descendants_version())
            .max()
            .unwrap_or_default()
    }

    /// The element with this id that a `<use>` in a picture of this `<svg>` shows. It has to be in
    /// an `<svg>`. In a shadow tree, what is in this `<svg>` itself comes first.
    pub(crate) fn used_element(&self, no_gc: &NoGC, id: &Atom) -> Option<DomRoot<Element>> {
        let node = self.upcast::<Node>();
        if node.is_in_a_shadow_tree() {
            let own = node
                .traverse_preorder(ShadowIncluding::No)
                .filter_map(DomRoot::downcast::<Element>)
                .find(|element| element.get_id().as_ref() == Some(id));
            if own.is_some() {
                return own;
            }
        }
        node.owner_doc()
            .get_element_by_id(no_gc, id)
            .filter(|element| !svgs_around(no_gc, element).is_empty())
    }

    /// The element with this id, if it is in another `<svg>` and not in this one.
    fn element_from_elsewhere(&self, no_gc: &NoGC, id: &Atom) -> Option<DomRoot<Element>> {
        let document = self.upcast::<Node>().owner_doc();
        let referenced_element = document.get_element_by_id(no_gc, id)?;
        // Don't use this element if it isn't in an `<svg>`, or if it is in this one already.
        let svgs = svgs_around(no_gc, &referenced_element);
        let is_elsewhere = !svgs.is_empty() && !svgs.contains(&self.upcast::<Node>().to_opaque());
        is_elsewhere.then_some(referenced_element)
    }

    /// Let go of a picture of this element, unless one of its parts still shows it. It stays in
    /// the caches while another `<svg>` with the same source shows it.
    fn evict_picture(&self, url: &ServoUrl) {
        let is_first_part = matches!(
            &*self.cached_serialized_data_url.borrow(),
            Some(Ok(current)) if current == url
        ) || self.previous_serialized_data_url.borrow().as_ref() == Some(url);
        let is_part_above = self.html.borrow().as_ref().is_some_and(|html| {
            html.cuts.iter().any(|cut| {
                cut.picture_above.as_ref() == Some(url) ||
                    cut.previous_picture_above.as_ref() == Some(url)
            })
        });
        if is_first_part || is_part_above {
            return;
        }
        let owner_window = self.owner_window();
        if owner_window.image_cache().evict_inline_svg_picture(
            url,
            owner_window.origin().immutable(),
            &self.uuid,
        ) {
            owner_window.layout_mut().remove_cached_image(url);
        }
    }

    fn invalidate_cached_serialized_subtree_and_rasterization_result(&self, no_gc: &NoGC) {
        let current = self.cached_serialized_data_url.borrow_mut().take();
        let previous = self.previous_serialized_data_url.borrow_mut().take();
        for url in current.and_then(Result::ok).into_iter().chain(previous) {
            self.evict_picture(&url);
        }
        self.upcast::<Node>().dirty(no_gc, NodeDamage::Other);
    }

    /// <https://www.w3.org/TR/SVG11/coords.html#ViewBoxAttribute>
    pub fn ratio_from_view_box(&self, view_box: Option<&DOMString>) -> Option<f32> {
        let view_box = view_box?;

        let view_box_str = view_box.str();
        let mut iter = view_box_str
            .split(|c| char_is_whitespace(c) || c == ',')
            .filter(|part| !part.is_empty());
        let _min_x = iter.next().and_then(|string| parse_double(string).ok())?;
        let _min_y = iter.next().and_then(|string| parse_double(string).ok())?;

        let width = iter.next().and_then(|string| parse_double(string).ok())?;
        if width == 0f64 {
            return None;
        }
        let height = iter.next().and_then(|string| parse_double(string).ok())?;
        if height == 0f64 {
            return None;
        }
        if width < 0f64 || height < 0f64 {
            Console::error_to_console(
                &self.global(),
                "ViewBox does not have valid dimension".into(),
            );
            return None;
        }

        if iter.next().is_none() {
            Some(width as f32 / height as f32)
        } else {
            None
        }
    }
}

impl<'dom> LayoutDom<'dom, SVGSVGElement> {
    pub(crate) fn data(self) -> SVGElementData<'dom> {
        let svg_id = self.unsafe_get().uuid;
        let html = self.unsafe_get().html.borrow().clone();
        let follows_size = self.unsafe_get().follows_size.get();
        let element = self.upcast::<Element>();
        let width = element.get_attr_for_layout(&ns!(), &local_name!("width"));
        let height = element.get_attr_for_layout(&ns!(), &local_name!("height"));
        let view_box_ratio = self.unsafe_get().viewbox_ratio.get();
        let attribute = |name| {
            element
                .get_attr_for_layout(&ns!(), &name)
                .map(|value| &**value)
        };
        let view_box = attribute(local_name!("viewBox")).and_then(|view_box| {
            parse_view_box(view_box, attribute(local_name!("preserveAspectRatio")))
        });
        SVGElementData {
            source: self
                .unsafe_get()
                .cached_serialized_data_url
                .borrow()
                .clone(),
            previous_source: self
                .unsafe_get()
                .previous_serialized_data_url
                .borrow()
                .clone(),
            width,
            height,
            view_box_ratio,
            view_box,
            svg_id,
            html,
            follows_size,
        }
    }
}

impl VirtualMethods for SVGSVGElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<SVGGraphicsElement>() as &dyn VirtualMethods)
    }

    fn attribute_mutated(
        &self,
        cx: &mut js::context::JSContext,
        attr: AttrRef<'_>,
        mutation: AttributeMutation,
    ) {
        self.super_type()
            .unwrap()
            .attribute_mutated(cx, attr, mutation);

        self.invalidate_cached_serialized_subtree_and_rasterization_result(cx.no_gc());
    }

    fn attribute_affects_presentational_hints(&self, attr: AttrRef<'_>) -> bool {
        match attr.local_name() {
            &local_name!("width") | &local_name!("height") => true,
            _ => self
                .super_type()
                .unwrap()
                .attribute_affects_presentational_hints(attr),
        }
    }

    fn parse_plain_attribute(&self, name: &LocalName, value: DOMString) -> AttrValue {
        match *name {
            local_name!("width") | local_name!("height") => {
                let value = &value.str();
                let parser = &mut Parser::new(value);
                let doc = self.owner_document();
                let url = doc.url().into_url().into();
                let context = ParserContext::new(
                    Origin::Author,
                    &url,
                    None,
                    ParsingMode::ALLOW_UNITLESS_LENGTH,
                    doc.quirks_mode(),
                    /* namespaces = */ Default::default(),
                    None,
                    None,
                    /* attr_taint = */ Default::default(),
                );
                let val = LengthPercentage::parse_quirky(
                    &context,
                    parser,
                    style::values::specified::AllowQuirks::Always,
                );
                AttrValue::LengthPercentage(value.to_string(), val.ok())
            },

            local_name!("viewBox") => {
                let viewbox_ratio = self.ratio_from_view_box(Some(&value));
                self.viewbox_ratio.set(viewbox_ratio);
                self.super_type()
                    .unwrap()
                    .parse_plain_attribute(name, value)
            },
            _ => self
                .super_type()
                .unwrap()
                .parse_plain_attribute(name, value),
        }
    }

    fn children_changed(&self, cx: &mut JSContext, mutation: &ChildrenMutation) {
        if let Some(super_type) = self.super_type() {
            super_type.children_changed(cx, mutation);
        }

        self.invalidate_cached_serialized_subtree_and_rasterization_result(cx.no_gc());
    }

    fn unbind_from_tree(&self, cx: &mut js::context::JSContext, context: &UnbindContext<'_>) {
        if let Some(s) = self.super_type() {
            s.unbind_from_tree(cx, context);
        }

        self.unregister_picture();
        self.set_html(None);
        self.invalidate_cached_serialized_subtree_and_rasterization_result(cx.no_gc());
    }
}
