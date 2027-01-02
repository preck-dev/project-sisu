/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The copies that the `<use>` elements of an inline SVG show.
//!
//! A `<use>` shows a copy of the element that it refers to, and the copy has styles of its own
//! (<https://svgwg.org/svg2-draft/struct.html#UseStyleInheritance>): it inherits from the `<use>`,
//! and selectors are matched against the copy alone, so they do not see what is around the original.
//! The page's rules hold for a copy of an element of the page, but not for one of another file.
//!
//! [`UsedCopies`] has one tree for each element that is used, which is in no document, and computes
//! its styles for a `<use>`. It lives for one update of the pictures. Many icons use the same few
//! symbols and pass the same styles on, so both the tree and the styles are shared by all of them.
//! [`PictureStyles`] is what a picture is written from: which copies it has, their styles, and which
//! `<use>` shows which of them.
//!
//! A CSS animation of the original, or one of a script, shows in the copies too. So does a
//! transition that leads to the value which the copy has as well. The state of the original, such
//! as `:hover`, does not.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use html5ever::{QualName, local_name, ns};
use js::context::JSContext;
use rustc_hash::{FxHashMap, FxHashSet};
use servo_url::ServoUrl;
use style::animation::{
    AnimationSetKey, AnimationState, DocumentAnimationSet, ElementAnimationSet, Transition,
};
use style::dom::OpaqueNode;
use style::properties::ComputedValues;
use style::properties::animated_properties::AnimationValue;
use style::servo_arc::Arc as ServoArc;
use style::values::distance::ComputeSquaredDistance;

use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::codegen::Bindings::ShadowRootBinding::{
    ShadowRootMode, SlotAssignmentMode,
};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::characterdata::CharacterData;
use crate::dom::document::Document;
use crate::dom::element::{CustomElementCreationMode, Element, ElementCreator};
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::{CloneChildrenFlag, Node, NodeFlags, NodeTraits};
use crate::dom::shadowroot::{IsUserAgentWidget, ShadowRoot};
use crate::dom::svg::picture_style::PictureStyle;
use crate::dom::svg::svg_file::{
    MAX_ELEMENTS_IN_PICTURE, MAX_LEVELS_IN_COPY, MAX_SOURCE_IN_PICTURE, SvgFile,
};
use crate::dom::svg::svgsvgelement::SVGSVGElement;
use crate::dom::svg::svgsymbolelement::SVGSymbolElement;
use crate::dom::svg::svguseelement::{SVGUseElement, UseReference};

/// The element that a copy is made of.
#[derive(Clone, Debug, Eq, Hash, MallocSizeOf, PartialEq)]
pub(crate) enum CopySource {
    /// One of the page. The node is only compared and never followed.
    Page(OpaqueNode),
    /// The element at this place of another file.
    File(ServoUrl, usize),
}

/// Which copy a `<use>` shows.
#[derive(Debug, MallocSizeOf, PartialEq)]
pub(crate) struct ShownCopy {
    /// The place of the `<use>` in its tree, in preorder.
    pub(crate) use_index: usize,
    /// The place of the copy in [`PictureStyles::copies`]. `None` if it shows nothing.
    pub(crate) copy: Option<usize>,
}

/// A copy in a picture.
#[derive(Debug, MallocSizeOf, PartialEq)]
pub(crate) struct PictureCopy {
    pub(crate) source: CopySource,
    #[conditional_malloc_size_of]
    pub(crate) style: Rc<PictureStyle>,
    /// What the `<use>` elements in the copy show.
    pub(crate) uses: Vec<ShownCopy>,
    /// Whether a `<use>` in a `<clipPath>` shows it. That has to refer to the shape itself.
    pub(crate) is_for_clip_path: bool,
}

/// The page's styles for a picture.
#[derive(Debug, Default, MallocSizeOf, PartialEq)]
pub(crate) struct PictureStyles {
    /// Those of the `<svg>` itself.
    pub(crate) own: PictureStyle,
    /// What the `<use>` elements in the `<svg>` itself show.
    pub(crate) uses: Vec<ShownCopy>,
    pub(crate) copies: Vec<PictureCopy>,
    /// How often the web fonts of the page have changed, if the picture has text. A new font needs a
    /// new picture, also where the styles are the same.
    pub(crate) web_fonts: usize,
}

impl PictureStyles {
    /// Read the current styles for a picture of `svg`. This does not cause a reflow.
    pub(crate) fn collect(cx: &mut JSContext, svg: &SVGSVGElement, copies: &UsedCopies) -> Self {
        let nodes: Vec<_> = svg
            .upcast::<Node>()
            .traverse_preorder(ShadowIncluding::No)
            .collect();
        let mut picture = Picture {
            svg,
            used_copies: copies,
            copies: Vec::new(),
            finished: FxHashMap::default(),
            way: Vec::new(),
            elements_left: MAX_ELEMENTS_IN_PICTURE,
            source_left: MAX_SOURCE_IN_PICTURE,
        };
        let uses = uses_in_page(&nodes)
            .into_iter()
            .map(|used| {
                let style = style_or_that_around(&nodes[used.index]);
                let copy = style.and_then(|style| picture.show(cx, &used, &style).copy);
                ShownCopy {
                    use_index: used.index,
                    copy,
                }
            })
            .collect();
        let own = PictureStyle::of_picture_root(&nodes);
        let has_text = own.has_text || picture.copies.iter().any(|copy| copy.style.has_text);
        let web_fonts = if has_text {
            svg.owner_window().font_context().web_font_generation()
        } else {
            0
        };
        Self {
            own,
            uses,
            copies: picture.copies,
            web_fonts,
        }
    }
}

/// The style of an element of the page. One that is in something with `display: none` has none, and
/// gets that of the nearest element around it: a `<clipPath>` or the like works there too, and what
/// is in it inherits.
fn style_or_that_around(node: &Node) -> Option<ServoArc<ComputedValues>> {
    node.inclusive_ancestors(ShadowIncluding::No)
        .find_map(|node| node.downcast::<Element>()?.style_without_reflow())
}

/// A `<use>` in the page or in the tree of a [`UsedCopy`].
struct Use {
    /// Its place in the tree, in preorder.
    index: usize,
    /// What it refers to. `None` also if the `<use>` is not shown where it is.
    reference: Option<UseReference>,
    original: UseOriginal,
    is_in_clip_path: bool,
}

/// Where a `<use>` is written.
enum UseOriginal {
    Page(DomRoot<Node>),
    /// At this place of another file.
    File(Rc<SvgFile>, usize),
}

/// The `<use>` elements among `nodes`, a tree of the page in preorder. What is inside of another
/// `<symbol>` is not shown where it is written.
fn uses_in_page(nodes: &[DomRoot<Node>]) -> Vec<Use> {
    nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| {
            let reference = node.downcast::<SVGUseElement>()?.reference();
            Some(Use {
                index,
                reference: reference.filter(|_| !is_in_inner_symbol(node, &nodes[0])),
                original: UseOriginal::Page(node.clone()),
                is_in_clip_path: is_in_clip_path(node),
            })
        })
        .collect()
}

/// Whether this is a child of a `<clipPath>`.
fn is_in_clip_path(node: &Node) -> bool {
    node.GetParentElement()
        .is_some_and(|parent| &**parent.local_name() == "clipPath")
}

/// Whether there is a `<symbol>` around `node` that is inside of `root`, so that `node` is not shown
/// where it is written. What is in a `<clipPath>` or the like in that `<symbol>` does not count,
/// because `url(#id)` reaches it there.
fn is_in_inner_symbol(node: &Node, root: &Node) -> bool {
    node.ancestors()
        .take_while(|ancestor| &**ancestor != root)
        .find(|ancestor| ancestor.is::<SVGSymbolElement>() || is_reached_by_url(ancestor))
        .is_some_and(|ancestor| ancestor.is::<SVGSymbolElement>())
}

/// Whether this is an element with content that others show with `url(#id)`.
pub(crate) fn is_reached_by_url(node: &Node) -> bool {
    node.downcast::<Element>().is_some_and(|element| {
        matches!(
            &**element.local_name(),
            "clipPath" |
                "filter" |
                "linearGradient" |
                "marker" |
                "mask" |
                "pattern" |
                "radialGradient"
        )
    })
}

/// The element that a `<use>` refers to.
enum Target {
    Page(DomRoot<Element>),
    File(Rc<SvgFile>, usize),
}

impl Target {
    fn find(cx: &JSContext, svg: &SVGSVGElement, reference: &UseReference) -> Option<Self> {
        match reference {
            UseReference::InPage(id) => svg.used_element(cx.no_gc(), id).map(Self::Page),
            UseReference::InFile(reference) => {
                let file = svg.owner_document().loaded_svg_file(&reference.file)?;
                let index = file.find_reference(reference)?;
                Some(Self::File(file, index))
            },
        }
    }

    fn source(&self) -> CopySource {
        match self {
            Self::Page(element) => CopySource::Page(element.upcast::<Node>().to_opaque()),
            Self::File(file, index) => CopySource::File(file.url().clone(), *index),
        }
    }

    /// Whether the `<use>` is written in this element.
    fn has_inside(&self, cx: &JSContext, original: &UseOriginal) -> bool {
        match (self, original) {
            (Self::Page(element), UseOriginal::Page(node)) => element
                .upcast::<Node>()
                .is_inclusive_ancestor_of(cx.no_gc(), node),
            (Self::File(file, index), UseOriginal::File(use_file, use_index)) => {
                file.url() == use_file.url() && file.is_in(*use_index, *index)
            },
            _ => false,
        }
    }
}

/// The styles of a [`UsedCopy`] for the `<use>` elements that pass the same on.
struct CopyStyles {
    use_style: ServoArc<ComputedValues>,
    picture_style: Rc<PictureStyle>,
    /// The styles of the `<use>` elements in the copy, as many as in [`UsedCopy::uses`].
    styles_of_uses: Vec<Option<ServoArc<ComputedValues>>>,
}

/// A tree in no document that is a copy of an element which is used.
pub(crate) struct UsedCopy {
    /// The nodes in preorder.
    nodes: Vec<DomRoot<Node>>,
    /// The file that the element comes from, if it is not of the page.
    file: Option<Rc<SvgFile>>,
    uses: Vec<Use>,
    /// About the number of bytes that the copy has in the source of a picture.
    source_size: usize,
    /// The animations of the originals, under the nodes of the copy.
    animations: DocumentAnimationSet,
    /// The running transitions of the originals, each with the place of its node.
    transitions: Vec<(usize, Vec<Transition>)>,
    styles: RefCell<Vec<Rc<CopyStyles>>>,
}

impl UsedCopy {
    pub(crate) fn root(&self) -> &Node {
        &self.nodes[0]
    }

    pub(crate) fn file(&self) -> Option<&SvgFile> {
        self.file.as_deref()
    }

    fn of_page(cx: &mut JSContext, document: &Document, element: &Element) -> Self {
        let inert_document = document.appropriate_template_contents_owner_document(cx);
        let copy = Node::clone(
            cx,
            element.upcast(),
            Some(&inert_document),
            CloneChildrenFlag::CloneChildren,
            None,
        );
        let originals: Vec<_> = element
            .upcast::<Node>()
            .traverse_preorder(ShadowIncluding::No)
            .collect();
        let nodes: Vec<_> = copy.traverse_preorder(ShadowIncluding::No).collect();

        // The rules of a shadow tree are found through its root.
        if let Some(shadow_root) = element.upcast::<Node>().containing_shadow_root() {
            for node in &nodes {
                node.set_containing_shadow_root(Some(&shadow_root));
            }
        }
        let animations = DocumentAnimationSet::default();
        let page_animations = document.animation_manager().sets();
        let mut transitions = Vec::new();
        for (index, (original, node)) in originals.iter().zip(&nodes).enumerate() {
            let of_node = copy_animations(cx, original, node, &page_animations, &animations);
            if !of_node.is_empty() {
                transitions.push((index, of_node));
            }
        }
        Self {
            animations,
            transitions,
            ..Self::new(nodes, None, uses_in_page(&originals))
        }
    }

    fn of_file(
        cx: &mut JSContext,
        document: &Document,
        no_rules: &ShadowRoot,
        file: Rc<SvgFile>,
        index: usize,
    ) -> Option<Self> {
        let inert_document = document.appropriate_template_contents_owner_document(cx);
        let copies = file.make_nodes(cx, &inert_document, index)?;
        let root = copies[0].node.clone();
        let mut nodes = Vec::with_capacity(copies.len());
        let mut uses = Vec::new();
        for (index, copy) in copies.into_iter().enumerate() {
            copy.node.set_containing_shadow_root(Some(no_rules));
            if copy.node.is::<SVGUseElement>() &&
                let Some(element) = copy.element
            {
                uses.push(Use {
                    index,
                    reference: copy
                        .reference
                        .filter(|_| !is_in_inner_symbol(&copy.node, &root))
                        .map(UseReference::InFile),
                    original: UseOriginal::File(file.clone(), element),
                    is_in_clip_path: is_in_clip_path(&copy.node),
                });
            }
            nodes.push(copy.node);
        }
        Some(Self::new(nodes, Some(file), uses))
    }

    fn new(nodes: Vec<DomRoot<Node>>, file: Option<Rc<SvgFile>>, uses: Vec<Use>) -> Self {
        let source_size = nodes.iter().map(|node| source_size(node)).sum();
        Self {
            nodes,
            file,
            uses,
            source_size,
            animations: Default::default(),
            transitions: Vec::new(),
            styles: Default::default(),
        }
    }

    /// The styles for a `<use>` with this style, and their place in [`Self::styles`], if they were
    /// computed before.
    fn known_styles_for(
        &self,
        use_style: &ServoArc<ComputedValues>,
    ) -> Option<(usize, Rc<CopyStyles>)> {
        let known = self.styles.borrow();
        let index = known
            .iter()
            .position(|styles| passes_the_same_on(&styles.use_style, use_style))?;
        Some((index, known[index].clone()))
    }

    /// Compute the styles for a `<use>` with this style, which are not known yet. This gives them
    /// with their place in [`Self::styles`].
    fn compute_styles_for(
        &self,
        document: &Document,
        use_style: &ServoArc<ComputedValues>,
    ) -> (usize, Rc<CopyStyles>) {
        let query_styles = |animations: DocumentAnimationSet| {
            document.window().layout().query_styles_of_detached_tree(
                self.root().to_trusted_node_address(),
                use_style.clone(),
                animations,
                document.current_animation_timeline_value(),
            )
        };
        let mut styles = query_styles(self.animations.clone());
        if let Some(animations) = self.animations_with_transitions(&styles) {
            styles = query_styles(animations);
        }
        let copy_styles = Rc::new(CopyStyles {
            use_style: use_style.clone(),
            picture_style: Rc::new(PictureStyle::of_used_copy(&self.nodes, &styles, use_style)),
            styles_of_uses: self
                .uses
                .iter()
                .map(|used| styles[used.index].clone())
                .collect(),
        });
        let mut known = self.styles.borrow_mut();
        known.push(copy_styles.clone());
        (known.len() - 1, copy_styles)
    }

    /// The animations together with those transitions of the originals that are right for a copy
    /// with these `styles`, which are without transitions. `None` if there is no such transition.
    ///
    /// A copy has no transitions of its own, because it is made anew for each picture. If it comes
    /// to the same value as the original, as with a change of the theme, it takes that way too.
    fn animations_with_transitions(
        &self,
        styles: &[Option<ServoArc<ComputedValues>>],
    ) -> Option<DocumentAnimationSet> {
        let mut sets = FxHashMap::default();
        for (index, transitions) in &self.transitions {
            let Some(style) = &styles[*index] else {
                continue;
            };
            let transitions: Vec<_> = transitions
                .iter()
                .filter(|transition| ends_at_value_of(transition, style))
                .cloned()
                .collect();
            if !transitions.is_empty() {
                let key = AnimationSetKey::new_for_non_pseudo(self.nodes[*index].to_opaque());
                sets.insert(key, transitions);
            }
        }
        if sets.is_empty() {
            return None;
        }

        let animations = DocumentAnimationSet::default();
        for (key, set) in self.animations.sets.read().iter() {
            animations.sets.write().insert(
                key.clone(),
                ElementAnimationSet {
                    animations: set.animations.clone(),
                    ..Default::default()
                },
            );
        }
        for (key, transitions) in sets {
            animations.sets.write().entry(key).or_default().transitions = transitions;
        }
        Some(animations)
    }
}

/// Whether the property of this transition has the value in `style` that the transition leads to.
fn ends_at_value_of(transition: &Transition, style: &ComputedValues) -> bool {
    let end = transition.calculate_value(f64::INFINITY);
    let property = transition.property_animation.property_id();
    AnimationValue::from_computed_values(property, style).is_some_and(|value| {
        // The end is calculated, so it may be a little off.
        value == end ||
            value
                .compute_squared_distance(&end)
                .is_ok_and(|distance| distance.sqrt() < 0.001)
    })
}

/// Have `copy` show the animations of `original`. Its transitions are for
/// [`UsedCopy::animations_with_transitions`].
fn copy_animations(
    cx: &JSContext,
    original: &Node,
    copy: &Node,
    page_animations: &DocumentAnimationSet,
    animations: &DocumentAnimationSet,
) -> Vec<Transition> {
    if !original.get_flag(NodeFlags::HAS_EVER_ANIMATED) {
        return Vec::new();
    }
    copy.set_flag(NodeFlags::HAS_EVER_ANIMATED, true);
    let mut transitions = Vec::new();
    if let Some(set) = page_animations
        .sets
        .read()
        .get(&AnimationSetKey::new_for_non_pseudo(original.to_opaque()))
    {
        animations.sets.write().insert(
            AnimationSetKey::new_for_non_pseudo(copy.to_opaque()),
            ElementAnimationSet {
                animations: set.animations.clone(),
                ..Default::default()
            },
        );
        let is_running = |transition: &&Transition| {
            !matches!(
                transition.state,
                AnimationState::Canceled | AnimationState::Finished
            )
        };
        transitions.extend(set.transitions.iter().filter(is_running).cloned());
    }
    if let (Some(original), Some(copy)) =
        (original.downcast::<Element>(), copy.downcast::<Element>())
    {
        copy.set_script_animation_values(cx.no_gc(), original.current_script_animation_values());
    }
    transitions
}

/// About the number of bytes that a node has in the source of a picture, without its children.
fn source_size(node: &Node) -> usize {
    if let Some(text) = node.downcast::<CharacterData>() {
        return text.data().len();
    }
    let Some(element) = node.downcast::<Element>() else {
        return 0;
    };
    let attributes: usize = element
        .attrs()
        .borrow()
        .iter()
        .map(|attribute| attribute.local_name().len() + attribute.value().len())
        .sum();
    element.local_name().len() + attributes
}

/// Whether a copy has the same styles with both of these as the style of its `<use>`: whether all
/// that is inherited is the same, and of the rest what a picture shows, because an element can ask
/// for that with `inherit`.
fn passes_the_same_on(one: &ServoArc<ComputedValues>, other: &ServoArc<ComputedValues>) -> bool {
    ServoArc::ptr_eq(one, other) ||
        (one.get_inherited_text() == other.get_inherited_text() &&
            one.get_inherited_svg() == other.get_inherited_svg() &&
            one.custom_properties() == other.custom_properties() &&
            one.get_font() == other.get_font() &&
            one.get_inherited_box() == other.get_inherited_box() &&
            one.get_inherited_ui() == other.get_inherited_ui() &&
            one.get_inherited_table() == other.get_inherited_table() &&
            one.get_list() == other.get_list() &&
            one.effective_zoom == other.effective_zoom &&
            one.writing_mode == other.writing_mode &&
            one.get_effects() == other.get_effects() &&
            one.get_box() == other.get_box())
}

/// The trees of the elements that are used, for one update of the pictures of a document.
#[derive(Default)]
pub(crate) struct UsedCopies {
    /// `None` for an element that is too large.
    copies: RefCell<FxHashMap<CopySource, Option<Rc<UsedCopy>>>>,
    /// The root of a shadow tree without style sheets. What is in it does not get the rules of the
    /// page.
    no_rules: OnceCell<DomRoot<ShadowRoot>>,
}

impl UsedCopies {
    /// The tree for an element that was used in this update.
    pub(crate) fn get(&self, source: &CopySource) -> Option<Rc<UsedCopy>> {
        self.copies.borrow().get(source).cloned().flatten()
    }

    fn get_or_make(
        &self,
        cx: &mut JSContext,
        document: &Document,
        source: &CopySource,
        target: Target,
    ) -> Option<Rc<UsedCopy>> {
        if let Some(copy) = self.copies.borrow().get(source) {
            return copy.clone();
        }
        let copy = match target {
            Target::Page(element) => Some(UsedCopy::of_page(cx, document, &element)),
            Target::File(file, index) => {
                let no_rules = self.no_rules.get_or_init(|| make_no_rules(cx, document));
                UsedCopy::of_file(cx, document, no_rules, file, index)
            },
        };
        let copy = copy.map(Rc::new);
        self.copies
            .borrow_mut()
            .insert(source.clone(), copy.clone());
        copy
    }
}

fn make_no_rules(cx: &mut JSContext, document: &Document) -> DomRoot<ShadowRoot> {
    let inert_document = document.appropriate_template_contents_owner_document(cx);
    let host = Element::create(
        cx,
        QualName::new(None, ns!(html), local_name!("div")),
        None,
        &inert_document,
        ElementCreator::ScriptCreated,
        CustomElementCreationMode::Asynchronous,
        None,
    );
    host.attach_shadow(
        cx,
        IsUserAgentWidget::No,
        ShadowRootMode::Closed,
        false,
        false,
        false,
        SlotAssignmentMode::Manual,
    )
    .expect("A new <div> can have a shadow root")
}

/// The largest number of copies in one picture. Each is compared with the others of the same
/// element, and symbols that use each other in many ways could each time pass other styles on.
const MAX_COPIES: usize = 4_000;

/// The copies of one picture while they are collected.
struct Picture<'a> {
    svg: &'a SVGSVGElement,
    used_copies: &'a UsedCopies,
    copies: Vec<PictureCopy>,
    /// The copies that are the same wherever they are shown, by their element and the place of
    /// their styles in [`UsedCopy::styles`].
    finished: FxHashMap<(CopySource, usize), usize>,
    /// The elements whose copies are around the current one, the one of the outside first.
    way: Vec<CopySource>,
    elements_left: usize,
    source_left: usize,
}

/// What a `<use>` shows in a picture.
struct Shown {
    copy: Option<usize>,
    /// The lowest place in [`Picture::way`] whose element had to be left out in there, because it
    /// would have closed a circle. What is shown is different where the way is another one up to
    /// there.
    depends_on: Option<usize>,
}

impl Shown {
    const NOTHING: Self = Self {
        copy: None,
        depends_on: None,
    };
}

impl Picture<'_> {
    /// Add the copy that a `<use>` with this style shows, with all those in it, unless the picture
    /// has it already.
    fn show(
        &mut self,
        cx: &mut JSContext,
        used: &Use,
        use_style: &ServoArc<ComputedValues>,
    ) -> Shown {
        let shown = self.find_or_add_copy(cx, used, use_style);
        if let Some(index) = shown.copy {
            self.copies[index].is_for_clip_path |= used.is_in_clip_path;
        }
        shown
    }

    /// Of `<use>` elements that go round in a circle, the one that closes it shows nothing. This
    /// goes [`MAX_LEVELS_IN_COPY`] deep at most.
    fn find_or_add_copy(
        &mut self,
        cx: &mut JSContext,
        used: &Use,
        use_style: &ServoArc<ComputedValues>,
    ) -> Shown {
        let Some(target) = used
            .reference
            .as_ref()
            .and_then(|reference| Target::find(cx, self.svg, reference))
        else {
            return Shown::NOTHING;
        };
        let source = target.source();
        let closed = self.way.iter().position(|element| *element == source);
        if closed.is_some() {
            return Shown {
                copy: None,
                depends_on: closed,
            };
        }
        if target.has_inside(cx, &used.original) {
            return Shown::NOTHING;
        }
        // The same copy may be complete elsewhere in the picture.
        const CUT_OFF: Shown = Shown {
            copy: None,
            depends_on: Some(0),
        };
        if self.way.len() >= MAX_LEVELS_IN_COPY || self.copies.len() >= MAX_COPIES {
            warn!("The <use> elements of an inline SVG show too much");
            return CUT_OFF;
        }

        let document = self.svg.owner_document();
        let Some(copy) = self.used_copies.get_or_make(cx, &document, &source, target) else {
            return Shown::NOTHING;
        };
        let known_styles = copy.known_styles_for(use_style);
        if let Some((styles_index, _)) = &known_styles &&
            let Some(index) = self.finished.get(&(source.clone(), *styles_index))
        {
            return Shown {
                copy: Some(*index),
                depends_on: None,
            };
        }
        // This comes before new styles are computed, so that the limits hold for that work too.
        if copy.nodes.len() > self.elements_left || copy.source_size > self.source_left {
            warn!("The <use> elements of an inline SVG show too much");
            return CUT_OFF;
        }
        let (styles_index, styles) =
            known_styles.unwrap_or_else(|| copy.compute_styles_for(&document, use_style));
        let key = (source, styles_index);
        self.elements_left -= copy.nodes.len();
        self.source_left -= copy.source_size;

        let level = self.way.len();
        self.way.push(key.0.clone());
        let mut depends_on: Option<usize> = None;
        let mut uses = Vec::with_capacity(copy.uses.len());
        for (used, style) in copy.uses.iter().zip(&styles.styles_of_uses) {
            let shown = match style {
                Some(style) => self.show(cx, used, style),
                None => Shown::NOTHING,
            };
            depends_on = depends_on.into_iter().chain(shown.depends_on).min();
            uses.push(ShownCopy {
                use_index: used.index,
                copy: shown.copy,
            });
        }
        self.way.pop();

        // A circle that closes at this element is the same wherever it is entered here.
        let depends_on = depends_on.filter(|lowest| *lowest < level);
        let index = self.copies.len();
        self.copies.push(PictureCopy {
            source: key.0.clone(),
            style: styles.picture_style.clone(),
            uses,
            is_for_clip_path: false,
        });
        if depends_on.is_none() {
            self.finished.insert(key, index);
        }
        Shown {
            copy: Some(index),
            depends_on,
        }
    }
}

/// Gives the copies of one picture their ids. Only the first copy of an element keeps the ids inside
/// of it, so that the picture does not have many elements that something refers to by the same id.
#[derive(Default)]
pub(crate) struct CopyIds(FxHashSet<CopySource>);

impl CopyIds {
    /// The id of the copy at this place in [`PictureStyles::copies`].
    pub(crate) fn name(index: usize) -> String {
        format!("use-copy-{index}")
    }

    /// Whether this is the first copy of the element.
    pub(crate) fn is_first(&mut self, source: &CopySource) -> bool {
        self.0.insert(source.clone())
    }
}
