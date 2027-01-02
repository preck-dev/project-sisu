// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! **Check 18, the display list itself** (issue #1014). Before painting has a list from a content
//! process, the gate goes through it: it is whole, as layout makes it, and it refers only to what it
//! defines itself. The images that it names are its process's (issue #1421).
//!
//! The rules are written down in `docs/design/process-broker/1014-whole-display-lists.md`. The
//! numbers in a list are given by WebRender's `DisplayListBuilder`, which counts up. The checks
//! hold a list to that, so "defined before" is one comparison and nothing has to be looked up.
//!
//! Neither `Reader::item` nor `filter` has a wildcard arm: a new kind of item or filter in
//! WebRender does not compile here until someone has said what holds for it.

use paint_api::display_list::{
    DisplayListDepth, MOST_GRADIENT_STOPS, MOST_NESTED, Nesting, PaintDisplayListInfo, ScrollTree,
    SpatialTreeNodeInfo, UNSET_BINDING_KEY, is_property_binding_key_of,
};
use paint_api::scene_work::SceneWork;
use webrender_api::units::{LayoutRect, LayoutSize};
use webrender_api::{
    BorderDetails, BuiltDisplayList, ClipChainId, ClipId, ColorF, CommonItemProperties,
    DisplayItem, DisplayItemRef, ExternalScrollId, FilterOp, ImageKey, MAX_TEXT_RUN_LENGTH,
    MixBlendMode, NinePatchBorderSource, PipelineId, PrimitiveFlags, PropertyBinding,
    PropertyBindingKey, RasterSpace, ReferenceFrameKind, ReferenceTransformBinding, SpatialId,
    SpatialTreeItem, TransformStyle,
};

/// The spatial nodes that every page has without defining them: its root reference frame and its
/// root scroll frame.
const ROOT_SPATIAL_NODES: usize = 2;

/// The number of a list's first clip. 0 is the clip that WebRender makes for the page itself.
const FIRST_CLIP: usize = 1;

const NOT_LAYOUTS: &str = "asks for something that layout never makes";
const OUTSIDE: &str = "has something outside the reference frame of what it is in";
const CLIP_OUTSIDE: &str = "has a clip in another reference frame than what it clips";
const MASK_IN_3D: &str = "has a mask or an embedded page directly in a 3D context";
const NOT_ITS_IMAGE: &str = "names an image that its process was not given";
/// This fault and the next are the ones here that a page's script can bring about, or nearly.
pub(crate) const TOO_DEEP: &str = "nests more deeply than painting can follow";
/// Layout stops before this, so that the rest of its page is painted.
pub(crate) const TOO_LARGE: &str = "makes a scene that is too large";

type Checked<T = ()> = Result<T, &'static str>;

/// How deep `list` goes and which pages its items embed, or what is wrong with the list, which is
/// for `page`. `has_image` says whether the process that sent it was given an image key. `each` is
/// given every item that keeps to the rules.
///
/// Panics, as WebRender's own reader does, if the bytes are no display list.
pub(crate) fn read(
    list: &BuiltDisplayList,
    page: PipelineId,
    has_image: &dyn Fn(ImageKey) -> bool,
    mut each: impl FnMut(&DisplayItemRef<'_, '_>),
) -> Checked<DisplayListDepth> {
    let mut reader = Reader::new(page, has_image);
    let mut checked = Ok(());
    list.iter_spatial_tree(|node| {
        if checked.is_ok() {
            checked = reader.spatial_node(node);
        }
    });
    checked?;
    let mut items = list.iter();
    while let Some(item) = items.next_raw() {
        reader.item(&item)?;
        if reader.work.is_too_much() {
            return Err(TOO_LARGE);
        }
        each(&item);
    }
    reader.end()
}

/// Whether painting can follow what the information of a list says of its scroll frames: the
/// window's thread goes up and down this tree when a page is scrolled or a point is looked up.
pub(crate) fn information(info: &PaintDisplayListInfo) -> Checked {
    let page = info.pipeline_id;
    scroll_tree(&info.scroll_tree, page)?;
    let nodes = info.scroll_tree.nodes.len();
    if info.iframes.values().any(|(node, _)| node.index >= nodes) {
        return Err("has an embedded page in a scroll frame that it does not define");
    }
    match info.caret_property_binding {
        Some((key, _)) if !is_own_key(key, page) => Err("animates something of another page"),
        _ => Ok(()),
    }
}

fn scroll_tree(tree: &ScrollTree, page: PipelineId) -> Checked {
    const NO_TREE: &str = "has scroll frames that are no tree";
    let mut depths: Vec<usize> = Vec::with_capacity(tree.nodes.len());
    let mut children = 0;
    for (index, node) in tree.nodes.iter().enumerate() {
        depths.push(match node.parent {
            None if index == 0 => 1,
            Some(parent) if parent.index < index => deeper(depths[parent.index], 1)?,
            _ => return Err(NO_TREE),
        });
        // Each node but the first is once in the list of the parent that it names itself.
        let mut last = index;
        for child in &node.children {
            let names_this = tree
                .nodes
                .get(child.index)
                .and_then(|child| child.parent)
                .is_some_and(|parent| parent.index == index);
            if child.index <= last || !names_this {
                return Err(NO_TREE);
            }
            last = child.index;
            children += 1;
        }
        match &node.info {
            SpatialTreeNodeInfo::Scroll(scroll) => own_scroll_id(scroll.external_id, page)?,
            SpatialTreeNodeInfo::ReferenceFrame(frame) => reference_frame_kind(frame.kind, page)?,
            SpatialTreeNodeInfo::Sticky(_) => {},
        }
    }
    if children + 1 != tree.nodes.len() {
        return Err(NO_TREE);
    }
    Ok(())
}

/// `depth` and `more` below it, if that is not too deep.
fn deeper(depth: usize, more: usize) -> Checked<usize> {
    let depth = depth.saturating_add(more);
    if depth > MOST_NESTED {
        return Err(TOO_DEEP);
    }
    Ok(depth)
}

/// WebRender finds a scroll frame by this number among those of all pages of the window.
fn own_scroll_id(id: ExternalScrollId, page: PipelineId) -> Checked {
    if id.pipeline_id() != page {
        return Err("names a scroll frame of another page");
    }
    Ok(())
}

fn reference_frame_kind(kind: ReferenceFrameKind, page: PipelineId) -> Checked {
    match kind {
        // A promise about the transform, which layout never gives.
        ReferenceFrameKind::Transform {
            is_2d_scale_translation: true,
            ..
        } => Err(NOT_LAYOUTS),
        ReferenceFrameKind::Transform { .. } => Ok(()),
        ReferenceFrameKind::Perspective {
            scrolling_relative_to,
        } => scrolling_relative_to.map_or(Ok(()), |id| own_scroll_id(id, page)),
    }
}

/// The key that layout gives to what is animated in `page`: the page's two numbers.
fn is_own_key<T>(key: PropertyBindingKey<T>, page: PipelineId) -> bool {
    let key: u64 = key.into();
    key == (u64::from(page.0) << 32) + u64::from(page.1)
}

/// The number of a clip chain in its list, or none for "no clip".
fn number_of_chain(id: ClipChainId) -> Option<usize> {
    (id != ClipChainId::INVALID).then_some(id.0 as usize)
}

/// The number of entries of an array that belongs to an item. All of them are read, so that they are
/// there.
fn entries(array: impl Iterator) -> usize {
    array.count()
}

fn enough_stops(stops: usize) -> Checked {
    if !(2..=MOST_GRADIENT_STOPS).contains(&stops) {
        return Err("has a gradient with too few or too many colours");
    }
    Ok(())
}

/// That a pattern moves on from one tile to the next, if it covers anything. Painting scales a
/// small tile up to a pixel, which a subnormal number is too small for.
fn tiles(bounds: &LayoutRect, tile: LayoutSize, spacing: LayoutSize) -> Checked {
    let step = tile + spacing;
    let too_small = tile.width.is_subnormal() || tile.height.is_subnormal();
    if bounds.is_empty() || (step.width > 0.0 && step.height > 0.0 && !too_small) {
        return Ok(());
    }
    Err("repeats a tile without a size")
}

fn primitive_flags(flags: PrimitiveFlags) -> Checked {
    // The others are for the parts of a browser's own window.
    if !PrimitiveFlags::IS_BACKFACE_VISIBLE.contains(flags) {
        return Err(NOT_LAYOUTS);
    }
    Ok(())
}

/// The filters of CSS. Those of SVG are a graph with numbers of its own, and some of the others
/// need data beside them.
fn filter(filter: FilterOp, page: PipelineId) -> Checked {
    match filter {
        // What layout binds for an animation, to change it without a new list.
        FilterOp::Opacity(PropertyBinding::Binding(key, _), _) => own_animation(key, page),
        FilterOp::Identity |
        FilterOp::Blur(..) |
        FilterOp::Brightness(_) |
        FilterOp::Contrast(_) |
        FilterOp::Grayscale(_) |
        FilterOp::HueRotate(_) |
        FilterOp::Invert(_) |
        FilterOp::Opacity(PropertyBinding::Value(_), _) |
        FilterOp::Saturate(_) |
        FilterOp::Sepia(_) |
        FilterOp::DropShadow(_) => Ok(()),
        FilterOp::ColorMatrix(_) |
        FilterOp::SrgbToLinear |
        FilterOp::LinearToSrgb |
        FilterOp::ComponentTransfer |
        FilterOp::Flood(_) |
        FilterOp::SVGFESourceGraphic { .. } |
        FilterOp::SVGFESourceAlpha { .. } |
        FilterOp::SVGFEIdentity { .. } |
        FilterOp::SVGFEOpacity { .. } |
        FilterOp::SVGFEToAlpha { .. } |
        FilterOp::SVGFEBlendDarken { .. } |
        FilterOp::SVGFEBlendLighten { .. } |
        FilterOp::SVGFEBlendMultiply { .. } |
        FilterOp::SVGFEBlendNormal { .. } |
        FilterOp::SVGFEBlendScreen { .. } |
        FilterOp::SVGFEBlendOverlay { .. } |
        FilterOp::SVGFEBlendColorDodge { .. } |
        FilterOp::SVGFEBlendColorBurn { .. } |
        FilterOp::SVGFEBlendHardLight { .. } |
        FilterOp::SVGFEBlendSoftLight { .. } |
        FilterOp::SVGFEBlendDifference { .. } |
        FilterOp::SVGFEBlendExclusion { .. } |
        FilterOp::SVGFEBlendHue { .. } |
        FilterOp::SVGFEBlendSaturation { .. } |
        FilterOp::SVGFEBlendColor { .. } |
        FilterOp::SVGFEBlendLuminosity { .. } |
        FilterOp::SVGFEColorMatrix { .. } |
        FilterOp::SVGFEComponentTransfer { .. } |
        FilterOp::SVGFECompositeArithmetic { .. } |
        FilterOp::SVGFECompositeATop { .. } |
        FilterOp::SVGFECompositeIn { .. } |
        FilterOp::SVGFECompositeLighter { .. } |
        FilterOp::SVGFECompositeOut { .. } |
        FilterOp::SVGFECompositeOver { .. } |
        FilterOp::SVGFECompositeXOR { .. } |
        FilterOp::SVGFEConvolveMatrixEdgeModeDuplicate { .. } |
        FilterOp::SVGFEConvolveMatrixEdgeModeNone { .. } |
        FilterOp::SVGFEConvolveMatrixEdgeModeWrap { .. } |
        FilterOp::SVGFEDiffuseLightingDistant { .. } |
        FilterOp::SVGFEDiffuseLightingPoint { .. } |
        FilterOp::SVGFEDiffuseLightingSpot { .. } |
        FilterOp::SVGFEDisplacementMap { .. } |
        FilterOp::SVGFEDropShadow { .. } |
        FilterOp::SVGFEFlood { .. } |
        FilterOp::SVGFEGaussianBlur { .. } |
        FilterOp::SVGFEImage { .. } |
        FilterOp::SVGFEMorphologyDilate { .. } |
        FilterOp::SVGFEMorphologyErode { .. } |
        FilterOp::SVGFEOffset { .. } |
        FilterOp::SVGFESpecularLightingDistant { .. } |
        FilterOp::SVGFESpecularLightingPoint { .. } |
        FilterOp::SVGFESpecularLightingSpot { .. } |
        FilterOp::SVGFETile { .. } |
        FilterOp::SVGFETurbulenceWithFractalNoiseWithNoStitching { .. } |
        FilterOp::SVGFETurbulenceWithFractalNoiseWithStitching { .. } |
        FilterOp::SVGFETurbulenceWithTurbulenceNoiseWithNoStitching { .. } |
        FilterOp::SVGFETurbulenceWithTurbulenceNoiseWithStitching { .. } => Err(NOT_LAYOUTS),
    }
}

/// A binding that layout makes for an animation of `page`: painting finds what a binding names
/// among those of all pages of the window.
fn own_animation<T: Copy>(key: PropertyBindingKey<T>, page: PipelineId) -> Checked {
    if !is_property_binding_key_of(key, page) {
        return Err("animates something of another page");
    }
    Ok(())
}

/// A node of the spatial tree. A node's number is its place in [`Reader::spatial_nodes`].
#[derive(Clone, Copy)]
struct SpatialNode {
    depth: usize,
    /// The number of the reference frame that it is in, or its own if it is one.
    frame: usize,
    /// The number of the reference frame around that one. The page's own has itself here.
    outer_frame: usize,
}

/// The stacking contexts that are open.
#[derive(Clone, Copy, Default)]
struct Contexts {
    /// How deep they are, each counted with what painting makes of it: one layer for each filter,
    /// and one for a blend mode or a 3D context.
    depth: usize,
    /// Whether the innermost is a 3D context.
    in_3d: bool,
    /// The reference frame of the innermost, or the page's own.
    frame: usize,
}

/// What was pushed and is not popped yet.
enum Open {
    ReferenceFrame,
    /// With the stacking contexts outside it.
    StackingContext(Contexts),
}

#[derive(Clone, Copy)]
struct ClipChain {
    /// How many clips it has, with those of its parents.
    clips: usize,
    /// Whether one of them is the image of a mask.
    has_mask: bool,
    /// The reference frame that all of them are in, if there is a clip.
    frame: Option<usize>,
}

#[derive(Clone, Copy)]
struct Clip {
    is_mask: bool,
    frame: usize,
}

/// What a list has defined up to the item that is read.
struct Reader<'a> {
    page: PipelineId,
    has_image: &'a dyn Fn(ImageKey) -> bool,
    spatial_nodes: Vec<SpatialNode>,
    /// The place in here is the clip's number.
    clips: Vec<Clip>,
    /// The place in here is the chain's number.
    clip_chains: Vec<ClipChain>,
    open: Vec<Open>,
    contexts: Contexts,
    /// The most stacking contexts, counted in the same way, that were open at once.
    deepest: usize,
    /// The reference frame of the last shadow that is not popped yet.
    shadow_frame: Option<usize>,
    /// The colour stops and the filters that belong to the next item.
    stops: usize,
    filters: usize,
    embedded: Vec<(PipelineId, Nesting)>,
    work: SceneWork,
}

impl<'a> Reader<'a> {
    fn new(page: PipelineId, has_image: &'a dyn Fn(ImageKey) -> bool) -> Self {
        Self {
            page,
            has_image,
            spatial_nodes: (1..=ROOT_SPATIAL_NODES)
                .map(|depth| SpatialNode {
                    depth,
                    frame: 0,
                    outer_frame: 0,
                })
                .collect(),
            clips: vec![
                Clip {
                    is_mask: false,
                    frame: 0,
                };
                FIRST_CLIP
            ],
            clip_chains: Vec::new(),
            open: Vec::new(),
            contexts: Contexts::default(),
            deepest: 0,
            shadow_frame: None,
            stops: 0,
            filters: 0,
            embedded: Vec::new(),
            work: SceneWork::default(),
        }
    }

    /// The depth with `more` in the stacking contexts that are open.
    fn deeper_context(&mut self, more: usize) -> Checked<usize> {
        let depth = deeper(self.contexts.depth, more)?;
        self.deepest = self.deepest.max(depth);
        Ok(depth)
    }

    fn spatial_node(&mut self, node: &SpatialTreeItem) -> Checked {
        let (id, parent) = match node {
            SpatialTreeItem::ScrollFrame(frame) => {
                own_scroll_id(frame.external_id, self.page)?;
                (frame.scroll_frame_id, frame.parent_space)
            },
            SpatialTreeItem::ReferenceFrame(frame) => {
                reference_frame_kind(frame.reference_frame.kind, self.page)?;
                match frame.reference_frame.transform {
                    ReferenceTransformBinding::Static {
                        binding: PropertyBinding::Value(_),
                    } => {},
                    ReferenceTransformBinding::Static {
                        binding: PropertyBinding::Binding(key, _),
                    } => own_animation(key, self.page)?,
                    ReferenceTransformBinding::Computed { .. } => return Err(NOT_LAYOUTS),
                }
                (frame.reference_frame.id, frame.parent_spatial_id)
            },
            SpatialTreeItem::StickyFrame(frame) => {
                if frame.transform.is_some() {
                    return Err(NOT_LAYOUTS);
                }
                (frame.id, frame.parent_spatial_id)
            },
            SpatialTreeItem::Invalid => return Err(NOT_LAYOUTS),
        };
        self.space(parent)?;
        if id != SpatialId::new(self.spatial_nodes.len(), self.page) {
            return Err("defines a spatial node out of turn");
        }
        let around = self.spatial_nodes[parent.0];
        let mut added = SpatialNode {
            depth: deeper(around.depth, 1)?,
            ..around
        };
        if matches!(node, SpatialTreeItem::ReferenceFrame(_)) {
            added.frame = id.0;
            added.outer_frame = around.frame;
        }
        self.spatial_nodes.push(added);
        Ok(())
    }

    fn space(&self, id: SpatialId) -> Checked {
        if id.pipeline_id() != self.page || id.0 >= self.spatial_nodes.len() {
            return Err("names a spatial node that it does not define");
        }
        Ok(())
    }

    /// WebRender finds an image by its key among those of all pages of the window.
    fn own_image(&self, key: ImageKey) -> Checked {
        if !(self.has_image)(key) {
            return Err(NOT_ITS_IMAGE);
        }
        Ok(())
    }

    /// The chain with this number. The number of no chain is refused.
    fn clip_chain(&self, id: ClipChainId) -> Checked<ClipChain> {
        usize::try_from(id.0)
            .ok()
            .filter(|_| id.1 == self.page)
            .and_then(|index| self.clip_chains.get(index).copied())
            .ok_or("names a clip chain that it has not defined")
    }

    /// The same for everything but a stacking context: nothing else has a mask.
    fn clip_chain_without_mask(&self, id: ClipChainId) -> Checked<ClipChain> {
        let chain = self.clip_chain(id)?;
        if chain.has_mask {
            return Err("has a mask that is not of a stacking context");
        }
        Ok(chain)
    }

    /// The same where an item may have no clip chain.
    fn clip_chain_or_none(&self, id: ClipChainId) -> Checked {
        if id != ClipChainId::INVALID {
            self.clip_chain_without_mask(id)?;
        }
        Ok(())
    }

    /// That something in this space is inside the reference frame of the stacking context or the
    /// shadow that it is in: painting maps the one into the other. A frame has a higher number
    /// than those around it, so this takes no more steps than frames are nested.
    fn inside(&self, space: SpatialId) -> Checked {
        let around = self.shadow_frame.unwrap_or(self.contexts.frame);
        let mut frame = self.spatial_nodes[space.0].frame;
        while frame > around {
            frame = self.spatial_nodes[frame].outer_frame;
        }
        if frame != around {
            return Err(OUTSIDE);
        }
        Ok(())
    }

    /// That the clips of a chain are in the reference frame of what they clip.
    fn clips_in_frame_of(&self, chain: ClipChain, space: SpatialId) -> Checked {
        match chain.frame {
            Some(frame) if frame != self.spatial_nodes[space.0].frame => Err(CLIP_OUTSIDE),
            _ => Ok(()),
        }
    }

    /// The space and the clip chain of something that is drawn and is no stacking context.
    fn place(&self, space: SpatialId, chain: ClipChainId) -> Checked {
        self.space(space)?;
        self.inside(space)?;
        if chain != ClipChainId::INVALID {
            self.clips_in_frame_of(self.clip_chain_without_mask(chain)?, space)?;
        }
        Ok(())
    }

    fn define_clip(&mut self, id: ClipId, space: SpatialId, is_mask: bool) -> Checked {
        self.space(space)?;
        if id != ClipId(self.clips.len(), self.page) {
            return Err("defines a clip out of turn");
        }
        self.clips.push(Clip {
            is_mask,
            frame: self.spatial_nodes[space.0].frame,
        });
        Ok(())
    }

    fn define_clip_chain(
        &mut self,
        id: ClipChainId,
        parent: Option<ClipChainId>,
        clips: impl Iterator<Item = ClipId>,
    ) -> Checked {
        let mut chain = ClipChain {
            clips: 0,
            has_mask: false,
            frame: None,
        };
        if let Some(parent) = parent {
            chain = self.clip_chain_without_mask(parent)?;
        }
        // A chain without a clip is a step too.
        chain.clips = deeper(chain.clips, 1)?;
        let mut count = 0;
        for (index, clip) in clips.enumerate() {
            count += 1;
            if clip.1 != self.page || !(FIRST_CLIP..self.clips.len()).contains(&clip.0) {
                return Err("names a clip that it has not defined");
            }
            let clip = self.clips[clip.0];
            chain.has_mask |= clip.is_mask;
            if *chain.frame.get_or_insert(clip.frame) != clip.frame {
                return Err(CLIP_OUTSIDE);
            }
            chain.clips = deeper(chain.clips, usize::from(index > 0))?;
        }
        if id != ClipChainId(self.clip_chains.len() as u64, self.page) {
            return Err("defines a clip chain out of turn");
        }
        self.work
            .define_clip_chain(parent.and_then(number_of_chain), count.max(1));
        self.clip_chains.push(chain);
        Ok(())
    }

    fn common(&mut self, common: &CommonItemProperties) -> Checked {
        self.place(common.spatial_id, common.clip_chain_id)?;
        self.work.draw_item(number_of_chain(common.clip_chain_id));
        primitive_flags(common.flags)
    }

    /// Nothing that begins or ends a layer is between a shadow and its end.
    fn not_in_shadow(&self) -> Checked {
        if self.shadow_frame.is_some() {
            return Err("has a shadow that does not end where it began");
        }
        Ok(())
    }

    /// Layout puts a flat stacking context between a 3D context and a mask or an embedded page.
    fn not_in_3d(&self) -> Checked {
        if self.contexts.in_3d {
            return Err(MASK_IN_3D);
        }
        Ok(())
    }

    fn item(&mut self, item: &DisplayItemRef<'_, '_>) -> Checked {
        match item.item() {
            // Arrays for the item that follows.
            DisplayItem::SetGradientStops => {
                self.stops = entries(item.gradient_stops().iter());
                return Ok(());
            },
            DisplayItem::SetFilterOps => {
                self.filters = 0;
                for op in item.filters().iter() {
                    filter(op, self.page)?;
                    self.filters += 1;
                }
                return Ok(());
            },
            DisplayItem::SetFilterData | DisplayItem::SetPoints => return Err(NOT_LAYOUTS),

            DisplayItem::Rectangle(rectangle) => {
                self.common(&rectangle.common)?;
                if let PropertyBinding::Binding(key, color) = rectangle.color &&
                    !is_own_key(key, self.page) &&
                    // Layout's key that nothing sets, which shows nothing.
                    !(key == PropertyBindingKey::new(UNSET_BINDING_KEY) &&
                        color == ColorF::TRANSPARENT)
                {
                    return Err("animates something of another page");
                }
            },
            DisplayItem::HitTest(area) => {
                self.space(area.spatial_id)?;
                self.clip_chain_or_none(area.clip_chain_id)?;
                self.work.add_hit_test(number_of_chain(area.clip_chain_id));
                primitive_flags(area.flags)?;
            },
            DisplayItem::Text(text) => {
                self.common(&text.common)?;
                let glyphs = entries(item.glyphs().iter());
                if glyphs > MAX_TEXT_RUN_LENGTH {
                    return Err("has too many glyphs in one piece");
                }
                self.work.draw_glyphs(glyphs);
            },
            DisplayItem::Line(line) => self.common(&line.common)?,
            DisplayItem::Border(border) => {
                self.common(&border.common)?;
                if let BorderDetails::NinePatch(patch) = &border.details {
                    if patch.width <= 0 || patch.height <= 0 {
                        return Err("has a border of an image without a size");
                    }
                    match patch.source {
                        NinePatchBorderSource::Image(key, _) => self.own_image(key)?,
                        NinePatchBorderSource::Gradient(_) |
                        NinePatchBorderSource::RadialGradient(_) |
                        NinePatchBorderSource::ConicGradient(_) => enough_stops(self.stops)?,
                    }
                }
            },
            DisplayItem::BoxShadow(shadow) => self.common(&shadow.common)?,
            DisplayItem::Gradient(gradient) => {
                self.common(&gradient.common)?;
                enough_stops(self.stops)?;
                tiles(&gradient.bounds, gradient.tile_size, gradient.tile_spacing)?;
            },
            DisplayItem::RadialGradient(gradient) => {
                self.common(&gradient.common)?;
                enough_stops(self.stops)?;
                tiles(&gradient.bounds, gradient.tile_size, gradient.tile_spacing)?;
            },
            DisplayItem::ConicGradient(gradient) => {
                self.common(&gradient.common)?;
                enough_stops(self.stops)?;
                tiles(&gradient.bounds, gradient.tile_size, gradient.tile_spacing)?;
            },
            DisplayItem::Image(image) => {
                self.common(&image.common)?;
                self.own_image(image.image_key)?;
            },
            DisplayItem::RepeatingImage(image) => {
                self.common(&image.common)?;
                tiles(&image.bounds, image.stretch_size, image.tile_spacing)?;
                self.own_image(image.image_key)?;
            },
            DisplayItem::BackdropFilter(backdrop) => {
                self.common(&backdrop.common)?;
                self.not_in_shadow()?;
                self.deeper_context(1 + self.filters)?;
            },

            DisplayItem::RectClip(clip) => self.define_clip(clip.id, clip.spatial_id, false)?,
            DisplayItem::RoundedRectClip(clip) => {
                self.define_clip(clip.id, clip.spatial_id, false)?
            },
            DisplayItem::ImageMaskClip(clip) => {
                self.own_image(clip.image_mask.image)?;
                self.define_clip(clip.id, clip.spatial_id, true)?
            },
            DisplayItem::ClipChain(chain) => {
                self.define_clip_chain(chain.id, chain.parent, item.clip_chain_items().iter())?
            },

            DisplayItem::Iframe(frame) => {
                let place = frame.space_and_clip;
                self.place(place.spatial_id, place.clip_chain_id)?;
                self.not_in_shadow()?;
                if !frame.ignore_missing_pipeline {
                    return Err(NOT_LAYOUTS);
                }
                // The page may have a mask, which its own list cannot know to be in a 3D context.
                self.not_in_3d()?;
                let around = Nesting {
                    stacking_contexts: self.contexts.depth,
                    spatial_nodes: self.spatial_nodes[place.spatial_id.0].depth,
                    clips: self.work.embed_page(number_of_chain(place.clip_chain_id)),
                };
                self.embedded.push((frame.pipeline_id, around));
            },
            DisplayItem::PushReferenceFrame(_) => {
                self.not_in_shadow()?;
                // Layout pops each at once: how frames are nested is said by the spatial tree.
                if matches!(self.open.last(), Some(Open::ReferenceFrame)) {
                    return Err(NOT_LAYOUTS);
                }
                self.open.push(Open::ReferenceFrame);
            },
            DisplayItem::PushStackingContext(pushed) => {
                let context = &pushed.stacking_context;
                let is_3d = context.transform_style == TransformStyle::Preserve3D;
                self.space(pushed.spatial_id)?;
                self.inside(pushed.spatial_id)?;
                // "No clip" is `None` here.
                if let Some(chain) = context.clip_chain_id {
                    let chain = self.clip_chain(chain)?;
                    self.clips_in_frame_of(chain, pushed.spatial_id)?;
                    if chain.has_mask {
                        self.not_in_3d()?;
                        if is_3d {
                            return Err(MASK_IN_3D);
                        }
                    }
                }
                primitive_flags(pushed.prim_flags)?;
                self.not_in_shadow()?;
                if pushed.snapshot.is_some() || context.raster_space != RasterSpace::Screen {
                    return Err(NOT_LAYOUTS);
                }
                let one_more = is_3d || context.mix_blend_mode != MixBlendMode::Normal;
                let depth = self.deeper_context(1 + self.filters + usize::from(one_more))?;
                let has_effect = self.filters > 0 || context.mix_blend_mode != MixBlendMode::Normal;
                self.work.push_stacking_context(
                    context.clip_chain_id.and_then(number_of_chain),
                    has_effect,
                );
                self.open.push(Open::StackingContext(self.contexts));
                self.contexts = Contexts {
                    depth,
                    in_3d: is_3d,
                    frame: self.spatial_nodes[pushed.spatial_id.0].frame,
                };
            },
            DisplayItem::PopReferenceFrame => {
                self.not_in_shadow()?;
                let Some(Open::ReferenceFrame) = self.open.pop() else {
                    return Err("pops a reference frame that it did not push last");
                };
            },
            DisplayItem::PopStackingContext => {
                self.not_in_shadow()?;
                let Some(Open::StackingContext(outside)) = self.open.pop() else {
                    return Err("pops a stacking context that it did not push last");
                };
                self.contexts = outside;
                self.work.pop_stacking_context();
            },
            DisplayItem::PushShadow(shadow) => {
                let place = shadow.space_and_clip;
                self.place(place.spatial_id, place.clip_chain_id)?;
                self.shadow_frame = Some(self.spatial_nodes[place.spatial_id.0].frame);
                self.work.push_shadow(number_of_chain(place.clip_chain_id));
            },
            DisplayItem::PopAllShadows => {
                if self.shadow_frame.take().is_none() {
                    return Err("pops a shadow that it did not push");
                }
                self.work.pop_all_shadows();
            },
            DisplayItem::YuvImage(_) | DisplayItem::DebugMarker(_) => return Err(NOT_LAYOUTS),
        }
        // The arrays were for this item.
        self.stops = 0;
        self.filters = 0;
        Ok(())
    }

    fn end(self) -> Checked<DisplayListDepth> {
        self.not_in_shadow()?;
        if !self.open.is_empty() {
            return Err("ends before everything that it pushed is popped");
        }
        Ok(DisplayListDepth {
            deepest: Nesting {
                stacking_contexts: self.deepest,
                spatial_nodes: self
                    .spatial_nodes
                    .iter()
                    .map(|node| node.depth)
                    .max()
                    .unwrap_or_default(),
                clips: 0,
            },
            embedded: self.embedded,
            walks: self.work.walks(),
            work: self.work.total(),
        })
    }
}

#[cfg(test)]
mod tests;
