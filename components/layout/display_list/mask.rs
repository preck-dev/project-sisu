/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Painting of `mask-image`: <https://drafts.fxtf.org/css-masking-1/#the-mask-image>.
//!
//! WebRender can clip a stacking context with an image, but only with a single one that is not
//! tiled, and it reads the coverage from the image's red channel. So the mask layers of an
//! element are turned into one image with a single channel here, which holds how much of the
//! element is visible at each point. When there is one layer and one tile of it covers what is
//! to be seen (an icon, a gradient over the whole box), that image is the tile itself, and
//! WebRender does the scaling. Otherwise the layers are tiled and added up into an image of the
//! size of the element.
//!
//! The images are kept in [`MaskImages`] for as long as display lists use them.
//!
//! What a mask costs: the element becomes a stacking context, and WebRender draws that into a
//! surface of its own, of the size of the visible part of the element, before it puts it on the
//! page through the mask. The mask image takes one byte for each device pixel (at most
//! [`MAX_MASK_PIXELS`]) in this process until it is sent, and in the renderer while it is used.
//! It is made on the CPU, once, and again when the size of the element or the mask changes, so
//! an animated size or gradient makes a new image for every frame. An element without a mask
//! only pays for the look at its style.
//!
//! All masks of a display list share a [`MaskBudget`]. Once a page has used it up, its further
//! masks are made at a low resolution.
//!
//! Not supported: `mask-composite` (layers are always added), `mask-border`, and references to
//! an SVG `<mask>` element, for which the element is painted without a mask. Mask images are
//! fetched like background images, and not with CORS as the specification asks.

use app_units::Au;
use euclid::Point2D;
use net_traits::image_cache::Image as CachedImage;
use paint_api::{ImageBundle, ImageUpdate};
use pixels::{PixelFormat, RasterImage, scale_a8_image};
use rustc_hash::FxHashMap;
use servo_url::ServoUrl;
use style::computed_values::image_rendering::T as ImageRendering;
use style::computed_values::mask_clip::single_value::T as MaskClip;
use style::computed_values::mask_mode::single_value::T as MaskMode;
use style::computed_values::mask_origin::single_value::T as MaskOrigin;
use style::dom::OpaqueNode;
use style::properties::ComputedValues;
use style::values::computed::image::Image;
use url::Position;
use webrender_api::units::{DeviceIntSize, LayoutPoint, LayoutRect, LayoutSize};
use webrender_api::{
    BorderRadius, ClipChainId, ClipMode, ColorF, ComplexClipRegion, ExtendMode, FillRule,
    ImageDescriptor, ImageDescriptorFlags, ImageFormat, ImageKey, ImageMask,
};

use super::background::{TileLayout, get_cyclic, layout_tiles};
use super::gradient::{self, GradientGeometry, ResolvedGradient};
use super::{
    BuilderForBoxFragment, DisplayListBuilder, StackingContext, StackingContextFragments,
    ToWebRender, offset_radii, rgba,
};
use crate::context::{ResolveImageError, ResolvedImage};
use crate::fragment_tree::{BoxFragment, Fragment};
use crate::geom::PhysicalRect;
use crate::replaced::NaturalSizes;
use crate::style_ext::ComputedValuesExt;

/// The largest number of pixels in a mask image. A larger mask is made at a lower resolution
/// and scaled up. This is about the size of a 4K screen.
const MAX_MASK_PIXELS: usize = 4096 * 2048;

/// The number of pixels that all masks of one display list may take together.
const MAX_MASK_PIXELS_PER_DISPLAY_LIST: usize = 4 * MAX_MASK_PIXELS;

/// The number of pixels that a mask image may always have, even if nothing is left of the
/// budget. This is enough to recognize a shape, and in the order of what an element costs anyway.
const MIN_MASK_PIXELS: usize = 32 * 32;

/// The largest width or height of a mask image.
const MAX_MASK_DIMENSION: f32 = 8192.0;

/// The pixels that the masks of a display list may still take.
///
/// What a mask takes only depends on the page and not on which images exist already or are
/// ready. Otherwise the masks of an unchanged page could get another size in the next display
/// list, and would have to be made again.
pub(super) struct MaskBudget {
    remaining_pixels: usize,
}

impl Default for MaskBudget {
    fn default() -> Self {
        Self {
            remaining_pixels: MAX_MASK_PIXELS_PER_DISPLAY_LIST,
        }
    }
}

impl MaskBudget {
    /// Get the size for an image that should have the given size in device pixels, and take its
    /// pixels from the budget. `passes` says how often all the pixels are worked through.
    fn take(&mut self, size: LayoutSize, passes: usize) -> (u32, u32) {
        let max_pixels = (self.remaining_pixels / passes).clamp(MIN_MASK_PIXELS, MAX_MASK_PIXELS);
        let (width, height) = limit_size(size, max_pixels);
        let taken = (width as usize * height as usize).saturating_mul(passes);
        self.remaining_pixels = self.remaining_pixels.saturating_sub(taken);
        (width, height)
    }
}

/// The mask images that the last display list uses, by what they were made from.
pub(crate) struct MaskImages {
    /// The URL of the document. An image with this URL and a fragment is a reference to an
    /// element of the document and not an image.
    document_url: ServoUrl,
    images: FxHashMap<MaskImageKey, CachedMaskImage>,
    /// The images made since the last call to [`Self::take_new_images`], with their border.
    new_images: Vec<(ImageKey, ImageDescriptor, Vec<u8>)>,
}

struct CachedMaskImage {
    image: MaskImage,
    /// Whether the display list that is being built uses this image.
    used: bool,
}

/// An image that the renderer has. It has a border of one pixel that repeats the pixels at its
/// edge, because WebRender does not mask the pixels of an edge that is not aligned with the
/// screen (as in a rotated element) if the image ends there as well.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MaskImage {
    key: ImageKey,
    /// The size in pixels, without the border.
    width: usize,
    height: usize,
}

impl MaskImage {
    /// The rectangle for the image with its border, if the image without it covers `rect`.
    fn rect_with_border(&self, rect: LayoutRect) -> LayoutRect {
        rect.inflate(
            rect.width() / self.width as f32,
            rect.height() / self.height as f32,
        )
    }
}

impl MaskImages {
    pub(crate) fn new(document_url: ServoUrl) -> Self {
        Self {
            document_url,
            images: Default::default(),
            new_images: Default::default(),
        }
    }

    /// The update with all new images, which has to be sent to the renderer before the display
    /// list that uses them.
    pub(crate) fn take_new_images(&mut self) -> Vec<ImageUpdate> {
        if self.new_images.is_empty() {
            return Vec::new();
        }
        let new_images = std::mem::take(&mut self.new_images);
        vec![ImageUpdate::AddImages(ImageBundle::new(new_images))]
    }

    /// Forget all images that were not used since the last call, and return the updates that
    /// delete them from the renderer. These have to be sent after the new display list.
    pub(crate) fn remove_unused(&mut self) -> Vec<ImageUpdate> {
        let mut deletions = Vec::new();
        self.images.retain(|_, cached_image| {
            let used = std::mem::replace(&mut cached_image.used, false);
            if !used {
                deletions.push(ImageUpdate::DeleteImage(cached_image.image.key));
            }
            used
        });
        deletions
    }

    fn get_or_create(
        &mut self,
        key: MaskImageKey,
        generate_image_key: impl FnOnce() -> Option<ImageKey>,
        create: impl FnOnce() -> CoverageImage,
    ) -> Option<MaskImage> {
        if let Some(cached_image) = self.images.get_mut(&key) {
            cached_image.used = true;
            return Some(cached_image.image);
        }

        let image_key = generate_image_key()?;
        let coverage = create();
        let image = MaskImage {
            key: image_key,
            width: coverage.width,
            height: coverage.height,
        };
        let coverage = coverage.with_border();
        self.new_images
            .push((image_key, coverage.descriptor(), coverage.values));
        self.images
            .insert(key, CachedMaskImage { image, used: true });
        Some(image)
    }

    fn is_reference_into_document(&self, url: &url::Url) -> bool {
        url.fragment().is_some() &&
            url[..Position::AfterQuery] == self.document_url.as_url()[..Position::AfterQuery]
    }
}

/// Everything that the pixels of a mask image depend on. Numbers are kept as their bits.
#[derive(Eq, Hash, PartialEq)]
enum MaskImageKey {
    /// One tile of one layer.
    Tile(SourceKey),
    /// All layers, tiled and added up.
    Composite {
        width: u32,
        height: u32,
        layers: Vec<(SourceKey, [u32; 12])>,
    },
}

#[derive(Eq, Hash, PartialEq)]
enum SourceKey {
    Solid(u8),
    Image {
        image: ImageKey,
        width: u32,
        height: u32,
        luminance: bool,
        pixelated: bool,
    },
    Gradient {
        width: u32,
        height: u32,
        numbers: Vec<u32>,
    },
}

/// An image with one channel, from 0 (masked out) to 255 (visible).
#[derive(Debug, PartialEq)]
struct CoverageImage {
    width: usize,
    height: usize,
    values: Vec<u8>,
}

impl CoverageImage {
    /// Add a border of one pixel that repeats the pixels at the edge.
    fn with_border(&self) -> Self {
        let mut values = Vec::with_capacity((self.width + 2) * (self.height + 2));
        let rows = self.values.chunks_exact(self.width);
        let first_row = rows.clone().take(1);
        let last_row = rows.clone().skip(self.height - 1);
        for row in first_row.chain(rows).chain(last_row) {
            values.push(row[0]);
            values.extend_from_slice(row);
            values.push(row[self.width - 1]);
        }
        Self {
            width: self.width + 2,
            height: self.height + 2,
            values,
        }
    }

    fn descriptor(&self) -> ImageDescriptor {
        ImageDescriptor::new(
            self.width as i32,
            self.height as i32,
            ImageFormat::R8,
            ImageDescriptorFlags::empty(),
        )
    }
}

/// What a tile of a mask layer is made from.
enum MaskSource {
    Solid(u8),
    Image {
        image: RasterImage,
        image_key: ImageKey,
        width: u32,
        height: u32,
        luminance: bool,
        pixelated: bool,
    },
    Gradient {
        gradient: CoverageGradient,
        tile_size: LayoutSize,
        width: u32,
        height: u32,
    },
}

impl MaskSource {
    fn key(&self) -> SourceKey {
        match *self {
            MaskSource::Solid(value) => SourceKey::Solid(value),
            MaskSource::Image {
                image_key,
                width,
                height,
                luminance,
                pixelated,
                ..
            } => SourceKey::Image {
                image: image_key,
                width,
                height,
                luminance,
                pixelated,
            },
            MaskSource::Gradient {
                ref gradient,
                tile_size,
                width,
                height,
            } => {
                let mut numbers = gradient.numbers();
                numbers.extend([tile_size.width.to_bits(), tile_size.height.to_bits()]);
                SourceKey::Gradient {
                    width,
                    height,
                    numbers,
                }
            },
        }
    }

    /// Create the image of one tile.
    fn create_tile(&self) -> CoverageImage {
        match *self {
            MaskSource::Solid(value) => CoverageImage {
                width: 1,
                height: 1,
                values: vec![value],
            },
            MaskSource::Image {
                ref image,
                width,
                height,
                luminance,
                pixelated,
                ..
            } => coverage_of_raster_image(image, width, height, luminance, pixelated),
            MaskSource::Gradient {
                ref gradient,
                tile_size,
                width,
                height,
            } => gradient.create_tile(tile_size, width, height),
        }
    }
}

/// A mask layer that has at least one tile.
struct MaskLayer {
    source: MaskSource,
    tiles: TileLayout,
    /// The box of `mask-clip`. The layer masks out everything that is outside.
    clip_rect: LayoutRect,
}

impl MaskLayer {
    fn is_transparent(&self) -> bool {
        matches!(self.source, MaskSource::Solid(0))
    }
}

/// The only tile that can be seen inside of the clip, if there is only one.
fn only_visible_tile(tiles: &TileLayout, clip_rect: &LayoutRect) -> Option<LayoutRect> {
    let first_tile = LayoutRect::from_origin_and_size(tiles.bounds.min, tiles.tile_size);
    (!tiles.repeat || first_tile.contains_box(clip_rect)).then_some(first_tile)
}

/// The mask uses something that is not supported, so the element is painted without a mask.
struct UnsupportedMask;

impl DisplayListBuilder<'_> {
    /// Create the clip for the `mask-image` of the element that establishes the given stacking
    /// context. The clip also includes the stacking context's own one. Returns `None` if there
    /// is no mask or it is not supported.
    ///
    /// The result may only be used for a WebRender stacking context, and not for other display
    /// items, because WebRender does not support image masks on those.
    pub(super) fn create_mask_clip(
        &mut self,
        stacking_context: &StackingContext,
    ) -> Option<ClipChainId> {
        let StackingContextFragments::Fragment(fragment) = &stacking_context.fragment else {
            return None;
        };
        let fragment = &fragment.with_style();
        let style = fragment.style();
        if !style.has_mask_image() {
            return None;
        }

        let fragment_builder =
            BuilderForBoxFragment::new(fragment, stacking_context.containing_block_origin);
        let boxes = MaskBoxes::new(&fragment_builder);
        let node = fragment.base.tag.map(|tag| tag.node);
        let mask_style = style.get_svg();
        let mut layers = Vec::new();
        for index in 0..mask_style.mask_image.0.len() {
            match self.resolve_mask_layer(style, &boxes, node, index) {
                Ok(Some(layer)) => layers.push(layer),
                Ok(None) => {},
                Err(UnsupportedMask) => return None,
            }
        }

        let spatial_id = self.spatial_id(stacking_context.scroll_tree_node_id);
        let parent_clip_chain_id = match self.clip_chain_id(stacking_context.clip_id) {
            ClipChainId::INVALID => None,
            parent => Some(parent),
        };

        let Some((image, image_rect)) = self.create_mask_image(&layers) else {
            // No layer lets anything through, so nothing of the element is visible.
            let nothing = self.wr().define_clip_rect(spatial_id, LayoutRect::zero());
            return Some(self.define_clip_chain(parent_clip_chain_id, [nothing]));
        };

        let image_clip = self.wr().define_clip_image_mask(
            spatial_id,
            ImageMask {
                image: image.key,
                rect: image.rect_with_border(image_rect),
            },
            &[],
            FillRule::Nonzero,
        );
        let image_rect_clip = self.wr().define_clip_rect(spatial_id, image_rect);

        // `mask-clip` follows rounded corners, like `background-clip`. If the layers have
        // different boxes this is only done for their straight edges, when the image is made.
        let clips = &mask_style.mask_clip.0;
        let (clip_rect, radii) = if clips.iter().all(|clip| *clip == clips[0]) {
            boxes.clip_box(clips[0])
        } else {
            (image_rect, BorderRadius::zero())
        };
        let box_clip = if radii.is_zero() {
            self.wr().define_clip_rect(spatial_id, clip_rect)
        } else {
            self.wr().define_clip_rounded_rect(
                spatial_id,
                ComplexClipRegion {
                    rect: clip_rect,
                    radii,
                    mode: ClipMode::Clip,
                },
            )
        };

        Some(self.define_clip_chain(
            parent_clip_chain_id,
            [image_clip, image_rect_clip, box_clip],
        ))
    }

    /// Resolve one layer of the mask. Returns `None` for a layer that masks out everything:
    ///
    /// <https://drafts.fxtf.org/css-masking-1/#the-mask-image>
    /// > A mask reference that is an empty image (zero width or zero height), that fails to
    /// > download, is non-existent, or that cannot be displayed […] still counts as an image
    /// > layer of transparent black.
    fn resolve_mask_layer(
        &mut self,
        style: &ComputedValues,
        boxes: &MaskBoxes,
        node: Option<OpaqueNode>,
        index: usize,
    ) -> Result<Option<MaskLayer>, UnsupportedMask> {
        let mask_style = style.get_svg();
        let image = &mask_style.mask_image.0[index];
        let url = image_url(image);
        if url.is_some_and(|url| self.mask_images.is_reference_into_document(url)) {
            return Err(UnsupportedMask);
        }

        let resolved_image = match self.image_resolver.resolve_image(node, image) {
            Ok(resolved_image) => resolved_image,
            Err(ResolveImageError::NotImplementedYet) => return Err(UnsupportedMask),
            // This is not an image, so the fragment most likely means a `<mask>` element. The
            // URL of the document was already handled above, but a reference in a style sheet
            // of its own is resolved against the URL of that style sheet.
            Err(ResolveImageError::LoadError)
                if url.is_some_and(|url| url.fragment().is_some()) =>
            {
                return Err(UnsupportedMask);
            },
            Err(_) => return Ok(None),
        };

        let (clip_rect, _) = boxes.clip_box(*get_cyclic(&mask_style.mask_clip.0, index));
        let (positioning_area, _) = match get_cyclic(&mask_style.mask_origin.0, index) {
            MaskOrigin::ContentBox => boxes.content,
            MaskOrigin::PaddingBox => boxes.padding,
            MaskOrigin::BorderBox => boxes.border,
        };
        if clip_rect.is_empty() {
            return Ok(None);
        }

        let natural_sizes = match &resolved_image {
            ResolvedImage::Gradient(_) | ResolvedImage::Color(_) => NaturalSizes::empty(),
            ResolvedImage::Image { image, size, .. } => match image {
                CachedImage::Raster(_) => {
                    NaturalSizes::from_width_and_height(size.width, size.height)
                },
                CachedImage::Vector(vector_image) => NaturalSizes::from_vector_image(vector_image),
            },
        };
        let Some(tiles) = layout_tiles(
            clip_rect,
            positioning_area,
            natural_sizes,
            get_cyclic(&mask_style.mask_size.0, index),
            get_cyclic(&mask_style.mask_repeat.0, index),
            get_cyclic(&mask_style.mask_position_x.0, index),
            get_cyclic(&mask_style.mask_position_y.0, index),
        ) else {
            return Ok(None);
        };
        // An extreme aspect ratio can make a tile that is larger than any number.
        if !tiles.tile_size.is_finite() {
            return Ok(None);
        }

        let luminance = match get_cyclic(&mask_style.mask_mode.0, index) {
            // > If the <mask-reference> is of type <image>, the alpha values of the mask layer
            // > image should be used as the mask values.
            MaskMode::MatchSource | MaskMode::Alpha => false,
            MaskMode::Luminance => true,
        };
        let tile_size_in_pixels = tiles.tile_size * self.device_pixel_ratio.get();
        let source = match resolved_image {
            ResolvedImage::Color(color) => {
                let color = rgba(style.resolve_color(color));
                MaskSource::Solid(to_u8(coverage_of_color(color, luminance)))
            },
            ResolvedImage::Gradient(gradient) => {
                let gradient = gradient::resolve(style, gradient, tiles.tile_size);
                let gradient = CoverageGradient::new(gradient, luminance);
                // A gradient that does not change along an axis needs one pixel there.
                let (varies_in_x, varies_in_y) = gradient.varying_axes();
                let mut size = tile_size_in_pixels;
                if !varies_in_x {
                    size.width = 1.0;
                }
                if !varies_in_y {
                    size.height = 1.0;
                }
                let (width, height) = self.mask_budget.take(size, 1);
                MaskSource::Gradient {
                    gradient,
                    tile_size: tiles.tile_size,
                    width,
                    height,
                }
            },
            ResolvedImage::Image { image, .. } => {
                let pixelated = matches!(
                    style.get_inherited_box().image_rendering,
                    ImageRendering::Pixelated | ImageRendering::CrispEdges
                );
                // If WebRender only has to stretch the tile, the image can be smaller than the
                // tile. This saves scaling up small images here.
                let may_be_smaller = !pixelated &&
                    mask_style.mask_image.0.len() == 1 &&
                    only_visible_tile(&tiles, &clip_rect).is_some();

                let mut size = tile_size_in_pixels;
                if may_be_smaller && let CachedImage::Raster(image) = &image {
                    let frame = image.first_frame();
                    size = size.min(LayoutSize::new(frame.width as f32, frame.height as f32));
                }
                let (width, height) = self.mask_budget.take(size, 1);
                let image = match image {
                    CachedImage::Raster(image) => Some((*image).clone()),
                    CachedImage::Vector(vector_image) => node.and_then(|node| {
                        self.image_resolver.rasterize_vector_image(
                            vector_image.id,
                            DeviceIntSize::new(width as i32, height as i32),
                            node,
                            vector_image.svg_id,
                        )
                    }),
                };
                match image.and_then(|image| Some((image.id?, image))) {
                    Some((image_key, image)) => MaskSource::Image {
                        image,
                        image_key,
                        width,
                        height,
                        luminance,
                        pixelated,
                    },
                    // If a vector image is not available yet, the display list is built again
                    // later. Until then the layer is transparent, but it already takes its part
                    // of the budget, so that the other masks do not change their size then.
                    None => MaskSource::Solid(0),
                }
            },
        };

        Ok(Some(MaskLayer {
            source,
            tiles,
            clip_rect,
        }))
    }

    /// Get the image for the given layers, and the rectangle that it covers without its border.
    fn create_mask_image(&mut self, layers: &[MaskLayer]) -> Option<(MaskImage, LayoutRect)> {
        let image_cache = self.image_resolver.image_cache.clone();
        let generate_image_key = move || image_cache.get_image_key();

        if let [layer] = layers &&
            let Some(tile) = only_visible_tile(&layer.tiles, &layer.clip_rect)
        {
            if layer.is_transparent() {
                return None;
            }
            let image = self.mask_images.get_or_create(
                MaskImageKey::Tile(layer.source.key()),
                generate_image_key,
                || layer.source.create_tile(),
            )?;
            return Some((image, tile));
        }

        let area = layers
            .iter()
            .map(|layer| layer.clip_rect)
            .reduce(|a, b| a.union(&b))?;
        let (width, height) = self
            .mask_budget
            .take(area.size() * self.device_pixel_ratio.get(), layers.len());
        if layers.iter().all(MaskLayer::is_transparent) {
            return None;
        }
        let key = MaskImageKey::Composite {
            width,
            height,
            layers: layers
                .iter()
                .map(|layer| (layer.source.key(), layer_geometry(layer, area)))
                .collect(),
        };
        let image = self
            .mask_images
            .get_or_create(key, generate_image_key, || {
                composite(layers, area, width as usize, height as usize)
            })?;
        Some((image, area))
    }
}

/// Get a size with about the same aspect ratio and not more than the given number of pixels.
/// Neither the width nor the height is ever zero.
fn limit_size(size: LayoutSize, max_pixels: usize) -> (u32, u32) {
    // With this limit the number of pixels is always finite.
    let size = size.min(LayoutSize::new(1e15, 1e15));
    let max_pixels = max_pixels as f32;
    let scale = (max_pixels / size.area()).sqrt();
    let size = if scale < 1.0 {
        (size * scale).floor()
    } else {
        size.round()
    };
    let max_length = max_pixels.min(MAX_MASK_DIMENSION);
    let limit = |length: f32| length.clamp(1.0, max_length) as u32;
    (limit(size.width), limit(size.height))
}

/// The boxes that `mask-clip` and `mask-origin` can name, each with its corners.
struct MaskBoxes {
    border: (LayoutRect, BorderRadius),
    padding: (LayoutRect, BorderRadius),
    content: (LayoutRect, BorderRadius),
}

impl MaskBoxes {
    fn new(fragment_builder: &BuilderForBoxFragment) -> Self {
        let fragment = fragment_builder.fragment;
        if let Some(blocks) = blocks_in_inline_box(fragment) {
            let blocks = blocks
                .translate(fragment_builder.containing_block_origin.to_vector())
                .to_webrender();
            let blocks = (blocks, BorderRadius::zero());
            return Self {
                border: blocks,
                padding: blocks,
                content: blocks,
            };
        }

        let radii = fragment_builder.border_radius();
        let border_sides = fragment.border();
        let border_and_padding_sides = border_sides + fragment.padding();
        Self {
            border: (fragment_builder.border_rect, radii),
            padding: (
                *fragment_builder.padding_rect(),
                offset_radii(radii, -border_sides.to_webrender()),
            ),
            content: (
                *fragment_builder.content_rect(),
                offset_radii(radii, -border_and_padding_sides.to_webrender()),
            ),
        }
    }

    fn clip_box(&self, clip: MaskClip) -> (LayoutRect, BorderRadius) {
        match clip {
            MaskClip::ContentBox => self.content,
            MaskClip::PaddingBox => self.padding,
            // The other values are not valid for `mask-clip`.
            _ => self.border,
        }
    }
}

/// If the given fragment is the part of an inline box that has block-level boxes in it, get the
/// rectangle around those, in the coordinates of [`BoxFragment::border_rect`]. That part of the
/// inline box has no size of its own, but its mask applies to the blocks.
fn blocks_in_inline_box(fragment: &BoxFragment) -> Option<PhysicalRect<Au>> {
    if !fragment.style().get_box().display.is_inline_flow() {
        return None;
    }
    fragment
        .children
        .iter()
        .filter(|child| !matches!(child, Fragment::Float(_)))
        .filter_map(|child| {
            let child = child.retrieve_box_fragment()?;
            if child.block_level_layout_info.is_some() {
                Some(child.border_rect())
            } else {
                blocks_in_inline_box(&child)
            }
        })
        .reduce(|a, b| a.union(&b))
        .map(|blocks| blocks.translate(fragment.content_rect().origin.to_vector()))
}

fn image_url(image: &Image) -> Option<&url::Url> {
    match image {
        Image::Url(url) => url.url().map(|url| &**url),
        Image::ImageSet(image_set) => image_set
            .items
            .get(image_set.selected_index)
            .and_then(|item| image_url(&item.image)),
        _ => None,
    }
}

/// The numbers that decide where the tiles of a layer are in an image of the given area.
fn layer_geometry(layer: &MaskLayer, area: LayoutRect) -> [u32; 12] {
    let origin = area.min.to_vector();
    let bounds = layer.tiles.bounds.translate(-origin);
    let clip_rect = layer.clip_rect.translate(-origin);
    [
        area.width(),
        area.height(),
        bounds.min.x,
        bounds.min.y,
        bounds.max.x + layer.tiles.tile_spacing.width,
        bounds.max.y + layer.tiles.tile_spacing.height,
        layer.tiles.tile_size.width,
        layer.tiles.tile_size.height,
        clip_rect.min.x,
        clip_rect.min.y,
        clip_rect.max.x,
        clip_rect.max.y,
    ]
    .map(f32::to_bits)
}

/// Tile all layers over the area and add them up. The result has the given size.
fn composite(layers: &[MaskLayer], area: LayoutRect, width: usize, height: usize) -> CoverageImage {
    let mut values = vec![0; width * height];
    for layer in layers {
        let tile = layer.source.create_tile();
        let TileLayout {
            bounds,
            tile_size,
            tile_spacing,
            ..
        } = &layer.tiles;
        let clip_rect = &layer.clip_rect;
        let columns = tile_pixels_for_axis(
            (area.min.x, area.max.x, width),
            (clip_rect.min.x, clip_rect.max.x),
            (bounds.min.x, bounds.max.x),
            (tile_size.width, tile_spacing.width, tile.width),
        );
        let rows = tile_pixels_for_axis(
            (area.min.y, area.max.y, height),
            (clip_rect.min.y, clip_rect.max.y),
            (bounds.min.y, bounds.max.y),
            (tile_size.height, tile_spacing.height, tile.height),
        );
        for (row, tile_row) in values.chunks_exact_mut(width).zip(rows) {
            let Some(tile_row) = tile_row else {
                continue;
            };
            let tile_row = &tile.values[tile_row * tile.width..][..tile.width];
            for (value, column) in row.iter_mut().zip(&columns) {
                if let Some(column) = column {
                    *value = add_coverage(*value, tile_row[*column]);
                }
            }
        }
    }
    CoverageImage {
        width,
        height,
        values,
    }
}

/// For one axis, find the pixel of the tile that is painted at each pixel of the area, or
/// `None` where there is no tile.
fn tile_pixels_for_axis(
    (area_start, area_end, area_pixels): (f32, f32, usize),
    (clip_start, clip_end): (f32, f32),
    (bounds_start, bounds_end): (f32, f32),
    (tile_size, tile_spacing, tile_pixels): (f32, f32, usize),
) -> Vec<Option<usize>> {
    let pixel_size = (area_end - area_start) / area_pixels as f32;
    let visible = clip_start.max(bounds_start)..clip_end.min(bounds_end);
    (0..area_pixels)
        .map(|pixel| {
            let position = area_start + (pixel as f32 + 0.5) * pixel_size;
            if !visible.contains(&position) {
                return None;
            }
            let position_in_tile = (position - bounds_start) % (tile_size + tile_spacing);
            if position_in_tile >= tile_size {
                return None;
            }
            let tile_pixel = (position_in_tile / tile_size * tile_pixels as f32) as usize;
            Some(tile_pixel.min(tile_pixels - 1))
        })
        .collect()
}

/// The `add` operator of <https://drafts.fxtf.org/css-masking-1/#the-mask-composite>, which is
/// "source over" for the alpha channel.
fn add_coverage(a: u8, b: u8) -> u8 {
    a + pixels::multiply_u8_color(255 - a, b)
}

fn to_u8(value: f32) -> u8 {
    (value * 255.0).round() as u8
}

/// <https://drafts.fxtf.org/css-masking-1/#MaskValues>
fn luminance(red: f32, green: f32, blue: f32) -> f32 {
    0.2125 * red + 0.7154 * green + 0.0721 * blue
}

fn coverage_of_color(color: ColorF, use_luminance: bool) -> f32 {
    if use_luminance {
        luminance(color.r, color.g, color.b) * color.a
    } else {
        color.a
    }
}

/// Make a coverage image of the given size from the first frame of a raster image.
#[expect(clippy::fn_params_excessive_bools)]
fn coverage_of_raster_image(
    image: &RasterImage,
    width: u32,
    height: u32,
    use_luminance: bool,
    pixelated: bool,
) -> CoverageImage {
    let frame = image.first_frame();
    // The colors are already multiplied with the alpha value.
    let values: Vec<u8> = match (image.format, use_luminance) {
        (PixelFormat::RGBA8 | PixelFormat::BGRA8, false) => {
            let (pixels, _) = frame.bytes.as_chunks::<4>();
            pixels.iter().map(|[.., alpha]| *alpha).collect()
        },
        (PixelFormat::RGBA8, true) => {
            let (pixels, _) = frame.bytes.as_chunks::<4>();
            pixels
                .iter()
                .map(|[red, green, blue, _]| luminance_u8(*red, *green, *blue))
                .collect()
        },
        (PixelFormat::BGRA8, true) => {
            let (pixels, _) = frame.bytes.as_chunks::<4>();
            pixels
                .iter()
                .map(|[blue, green, red, _]| luminance_u8(*red, *green, *blue))
                .collect()
        },
        (PixelFormat::RGB8, true) => {
            let (pixels, _) = frame.bytes.as_chunks::<3>();
            pixels
                .iter()
                .map(|[red, green, blue]| luminance_u8(*red, *green, *blue))
                .collect()
        },
        // These have no alpha channel or are not produced by the image decoders.
        (PixelFormat::RGB8, false) | (PixelFormat::K8 | PixelFormat::KA8, _) => {
            vec![255; frame.width as usize * frame.height as usize]
        },
    };

    let values = scale_a8_image(
        (frame.width, frame.height).into(),
        values,
        (width, height).into(),
        pixelated,
    );
    CoverageImage {
        width: width as usize,
        height: height as usize,
        values,
    }
}

fn luminance_u8(red: u8, green: u8, blue: u8) -> u8 {
    luminance(red as f32, green as f32, blue as f32).round() as u8
}

/// A gradient whose stops are coverage values instead of colors. Because colors are mixed after
/// they are multiplied with their alpha value, mixing the coverage of two stops gives the same
/// result as the coverage of the mixed color.
struct CoverageGradient {
    geometry: GradientGeometry,
    /// The offsets and values of the stops, in the order of the offsets.
    stops: Vec<(f32, f32)>,
    repeating: bool,
}

impl CoverageGradient {
    fn new(gradient: ResolvedGradient, use_luminance: bool) -> Self {
        Self {
            geometry: gradient.geometry,
            stops: gradient
                .stops
                .iter()
                .map(|stop| (stop.offset, coverage_of_color(stop.color, use_luminance)))
                .collect(),
            repeating: gradient.extend_mode == ExtendMode::Repeat,
        }
    }

    fn numbers(&self) -> Vec<u32> {
        let (kind, geometry) = match self.geometry {
            GradientGeometry::Linear { start, end } => (0, [start.x, start.y, end.x, end.y]),
            GradientGeometry::Radial { center, radii } => {
                (1, [center.x, center.y, radii.width, radii.height])
            },
            GradientGeometry::Conic { center, angle } => (2, [center.x, center.y, angle, 0.0]),
        };
        let mut numbers = vec![kind, self.repeating as u32];
        numbers.extend(geometry.map(f32::to_bits));
        numbers.extend(
            self.stops
                .iter()
                .flat_map(|(offset, value)| [offset.to_bits(), value.to_bits()]),
        );
        numbers
    }

    /// Whether the gradient changes along the x axis and along the y axis.
    fn varying_axes(&self) -> (bool, bool) {
        match self.geometry {
            GradientGeometry::Linear { start, end } => (start.x != end.x, start.y != end.y),
            GradientGeometry::Radial { .. } | GradientGeometry::Conic { .. } => (true, true),
        }
    }

    fn create_tile(&self, tile_size: LayoutSize, width: u32, height: u32) -> CoverageImage {
        let pixel_width = tile_size.width / width as f32;
        let pixel_height = tile_size.height / height as f32;
        let mut values = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            for x in 0..width {
                values.push(to_u8(self.value_at_point(Point2D::new(
                    (x as f32 + 0.5) * pixel_width,
                    (y as f32 + 0.5) * pixel_height,
                ))));
            }
        }
        CoverageImage {
            width: width as usize,
            height: height as usize,
            values,
        }
    }

    fn value_at_point(&self, point: LayoutPoint) -> f32 {
        let offset = match self.geometry {
            GradientGeometry::Linear { start, end } => {
                let line = end - start;
                (point - start).dot(line) / line.square_length()
            },
            GradientGeometry::Radial { center, radii } => {
                let from_center = point - center;
                (from_center.x / radii.width).hypot(from_center.y / radii.height)
            },
            GradientGeometry::Conic { center, angle } => {
                let from_center = point - center;
                let point_angle = from_center.x.atan2(-from_center.y);
                (point_angle - angle).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU
            },
        };
        // A degenerate gradient is painted in its last color.
        self.value_at_offset(if offset.is_nan() {
            f32::INFINITY
        } else {
            offset
        })
    }

    fn value_at_offset(&self, mut offset: f32) -> f32 {
        let (Some(first), Some(last)) = (self.stops.first(), self.stops.last()) else {
            return 0.0;
        };
        let length = last.0 - first.0;
        if self.repeating && length > 0.0 && offset.is_finite() {
            offset = first.0 + (offset - first.0).rem_euclid(length);
        }

        let next_index = self.stops.partition_point(|stop| stop.0 <= offset);
        if next_index == 0 {
            return first.1;
        }
        let previous = self.stops[next_index - 1];
        let Some(next) = self.stops.get(next_index) else {
            return last.1;
        };
        let progress = (offset - previous.0) / (next.0 - previous.0);
        previous.1 + (next.1 - previous.1) * progress
    }
}

#[cfg(test)]
mod tests {
    use euclid::Size2D;
    use webrender_api::IdNamespace;
    use webrender_api::units::LayoutVector2D;

    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> LayoutRect {
        LayoutRect::from_origin_and_size(Point2D::new(x, y), Size2D::new(width, height))
    }

    fn linear(start: (f32, f32), end: (f32, f32), stops: &[(f32, f32)]) -> CoverageGradient {
        CoverageGradient {
            geometry: GradientGeometry::Linear {
                start: start.into(),
                end: end.into(),
            },
            stops: stops.to_vec(),
            repeating: false,
        }
    }

    fn solid_layer(value: u8, tile: LayoutRect, clip_rect: LayoutRect, repeat: bool) -> MaskLayer {
        MaskLayer {
            source: MaskSource::Solid(value),
            tiles: TileLayout {
                bounds: if repeat {
                    LayoutRect::new(tile.min, clip_rect.max)
                } else {
                    tile
                },
                tile_size: tile.size(),
                tile_spacing: LayoutSize::zero(),
                repeat,
            },
            clip_rect,
        }
    }

    #[test]
    fn tiles_repeat_with_their_spacing() {
        // Tiles of 2 pixels with a gap of 1.
        assert_eq!(
            tile_pixels_for_axis((0.0, 7.0, 7), (0.0, 7.0), (0.0, 7.0), (2.0, 1.0, 2)),
            [Some(0), Some(1), None, Some(0), Some(1), None, Some(0)]
        );
    }

    #[test]
    fn tiles_stay_in_the_clip_and_the_bounds() {
        assert_eq!(
            tile_pixels_for_axis((0.0, 6.0, 6), (1.0, 6.0), (-1.0, 4.0), (3.0, 0.0, 3)),
            [None, Some(2), Some(0), Some(1), None, None]
        );
    }

    #[test]
    fn tile_pixels_follow_the_device_scale() {
        assert_eq!(
            tile_pixels_for_axis((10.0, 12.0, 4), (0.0, 99.0), (10.0, 12.0), (2.0, 0.0, 4)),
            [Some(0), Some(1), Some(2), Some(3)]
        );
    }

    #[test]
    fn layers_are_added() {
        let area = rect(0.0, 0.0, 3.0, 1.0);
        let layers = [
            solid_layer(128, rect(0.0, 0.0, 2.0, 1.0), area, false),
            solid_layer(128, rect(1.0, 0.0, 1.0, 1.0), area, false),
        ];
        assert_eq!(composite(&layers, area, 3, 1).values, [128, 192, 0]);
    }

    #[test]
    fn a_single_tile_is_recognized() {
        let clip_rect = rect(0.0, 0.0, 10.0, 10.0);
        let small_tile = rect(2.0, 2.0, 5.0, 5.0);
        let only_tile = |tile, repeat| {
            only_visible_tile(&solid_layer(255, tile, clip_rect, repeat).tiles, &clip_rect)
        };
        assert_eq!(only_tile(small_tile, false), Some(small_tile));
        assert_eq!(only_tile(small_tile, true), None);
        assert_eq!(only_tile(clip_rect, true), Some(clip_rect));
    }

    #[test]
    fn gradients_are_mixed_between_their_stops() {
        let gradient = linear((0.0, 0.0), (0.0, 4.0), &[(0.0, 0.0), (1.0, 1.0)]);
        assert_eq!(gradient.varying_axes(), (false, true));
        assert_eq!(
            gradient.create_tile(Size2D::new(4.0, 4.0), 1, 4).values,
            [32, 96, 159, 223]
        );
    }

    #[test]
    fn gradients_have_hard_edges_and_flat_ends() {
        let gradient = linear(
            (0.0, 0.0),
            (1.0, 0.0),
            &[(0.25, 0.5), (0.5, 0.5), (0.5, 1.0), (0.75, 1.0)],
        );
        assert_eq!(gradient.value_at_offset(-1.0), 0.5);
        assert_eq!(gradient.value_at_offset(0.49), 0.5);
        assert_eq!(gradient.value_at_offset(0.5), 1.0);
        assert_eq!(gradient.value_at_offset(2.0), 1.0);
    }

    #[test]
    fn repeating_gradients_repeat() {
        let mut gradient = linear((0.0, 0.0), (1.0, 0.0), &[(0.0, 0.0), (0.5, 1.0)]);
        gradient.repeating = true;
        assert_eq!(gradient.value_at_offset(0.75), 0.5);
        assert_eq!(gradient.value_at_offset(-0.25), 0.5);
    }

    #[test]
    fn radial_and_conic_gradients() {
        let mut gradient = linear((0.0, 0.0), (1.0, 0.0), &[(0.0, 0.0), (1.0, 1.0)]);
        gradient.geometry = GradientGeometry::Radial {
            center: Point2D::new(5.0, 5.0),
            radii: Size2D::new(4.0, 2.0),
        };
        assert_eq!(gradient.value_at_point(Point2D::new(7.0, 5.0)), 0.5);
        assert_eq!(gradient.value_at_point(Point2D::new(5.0, 6.0)), 0.5);

        // Without a size, everything has the last color.
        gradient.geometry = GradientGeometry::Radial {
            center: Point2D::new(5.0, 5.0),
            radii: Size2D::zero(),
        };
        assert_eq!(gradient.value_at_point(Point2D::new(5.0, 5.0)), 1.0);

        // A conic gradient starts at the top and goes clockwise.
        gradient.geometry = GradientGeometry::Conic {
            center: Point2D::new(5.0, 5.0),
            angle: 0.0,
        };
        assert_eq!(gradient.value_at_point(Point2D::new(9.0, 5.0)), 0.25);
        assert_eq!(gradient.value_at_point(Point2D::new(5.0, 9.0)), 0.5);
    }

    #[test]
    fn luminance_and_alpha_of_colors() {
        let green = ColorF::new(0.0, 1.0, 0.0, 0.5);
        assert_eq!(coverage_of_color(green, false), 0.5);
        assert_eq!(coverage_of_color(green, true), 0.3577);
    }

    #[test]
    fn large_masks_are_limited() {
        let limit = |width, height| limit_size(Size2D::new(width, height), MAX_MASK_PIXELS);
        assert_eq!(limit(20.4, 0.1), (20, 1));
        assert_eq!(limit(4096.0, 2048.0), (4096, 2048));
        let (width, height) = limit(1000.0, 100_000.0);
        assert_eq!(height, MAX_MASK_DIMENSION as u32);
        assert!((width * height) as usize <= MAX_MASK_PIXELS);
    }

    #[test]
    fn limited_sizes_are_never_zero_or_too_large() {
        let lengths = [
            0.0,
            1e-30,
            0.6,
            1.5,
            33.0,
            5000.0,
            1e19,
            1e38,
            f32::INFINITY,
        ];
        for max_pixels in [MIN_MASK_PIXELS, 5000, MAX_MASK_PIXELS] {
            for (width, height) in lengths.iter().flat_map(|a| lengths.map(|b| (*a, b))) {
                let limited = limit_size(Size2D::new(width, height), max_pixels);
                assert!(limited.0 > 0 && limited.1 > 0, "{width} {height}");
                assert!(
                    limited.0 as usize * limited.1 as usize <= max_pixels,
                    "{width} {height} {max_pixels}: {limited:?}"
                );
            }
        }
    }

    #[test]
    fn masks_share_a_budget() {
        let full = Size2D::new(4096.0, 2048.0);
        let sizes = || {
            let mut budget = MaskBudget::default();
            [(); 6].map(|_| budget.take(full, 1))
        };
        // Four full masks, and then the shape is still there.
        assert_eq!(sizes()[..4], [(4096, 2048); 4]);
        assert_eq!(sizes()[4..], [(45, 22); 2]);
        // The next display list of the same page has the same sizes.
        assert_eq!(sizes(), sizes());

        // Small masks are not touched by that.
        let mut budget = MaskBudget {
            remaining_pixels: 0,
        };
        assert_eq!(budget.take(Size2D::new(24.0, 24.0), 1), (24, 24));
    }

    #[test]
    fn every_layer_counts_for_the_budget() {
        let mut budget = MaskBudget::default();
        assert_eq!(budget.take(Size2D::new(1000.0, 1000.0), 3), (1000, 1000));
        assert_eq!(
            budget.remaining_pixels,
            MAX_MASK_PIXELS_PER_DISPLAY_LIST - 3_000_000
        );

        // With 32 layers, a 32nd of the budget is left for the size of the image.
        let mut budget = MaskBudget::default();
        let (width, height) = budget.take(Size2D::new(4096.0, 2048.0), 32);
        assert_eq!((width, height), (1448, 724));
        assert!(budget.remaining_pixels < MIN_MASK_PIXELS * 32);
    }

    #[test]
    fn many_images_are_sent_together() {
        let mut images = MaskImages::new(ServoUrl::parse("https://example.org/").unwrap());
        for value in 0..=64 {
            images.get_or_create(
                MaskImageKey::Tile(SourceKey::Solid(value)),
                || Some(ImageKey::new(IdNamespace(1), value as u32)),
                || MaskSource::Solid(value).create_tile(),
            );
        }

        // There is one piece of shared memory for all of them, however many there are.
        let updates = images.take_new_images();
        let [ImageUpdate::AddImages(bundle)] = &updates[..] else {
            panic!("{updates:?}");
        };
        let sent = Vec::from_iter(bundle.iter().map(|(key, descriptor, data)| {
            assert_eq!(descriptor.size, DeviceIntSize::new(3, 3));
            (key.1, data.to_vec())
        }));
        let expected = (0..=64).map(|value| (value, vec![value as u8; 9]));
        assert_eq!(sent, Vec::from_iter(expected));
        assert!(images.take_new_images().is_empty());
    }

    #[test]
    fn images_are_kept_while_they_are_used() {
        let mut images = MaskImages::new(ServoUrl::parse("https://example.org/").unwrap());
        let image_key = ImageKey::new(IdNamespace(1), 1);
        let tile = || MaskSource::Solid(7).create_tile();
        let key = || MaskImageKey::Tile(SourceKey::Solid(7));

        let image = images
            .get_or_create(key(), || Some(image_key), tile)
            .unwrap();
        assert_eq!((image.key, image.width, image.height), (image_key, 1, 1));
        assert_eq!(images.take_new_images().len(), 1);
        assert!(images.remove_unused().is_empty());

        // The second display list uses the same image, which is not made again.
        assert_eq!(
            images.get_or_create(key(), || unreachable!(), || unreachable!()),
            Some(image)
        );
        assert!(images.take_new_images().is_empty());
        assert!(images.remove_unused().is_empty());

        // The third one does not use it.
        assert!(matches!(
            images.remove_unused()[..],
            [ImageUpdate::DeleteImage(deleted)] if deleted == image_key
        ));
        assert!(images.remove_unused().is_empty());
    }

    #[test]
    fn the_border_repeats_the_edge() {
        let image = CoverageImage {
            width: 2,
            height: 1,
            values: vec![1, 2],
        };
        assert_eq!(
            image.with_border(),
            CoverageImage {
                width: 4,
                height: 3,
                values: vec![1, 1, 2, 2, 1, 1, 2, 2, 1, 1, 2, 2],
            }
        );
        let image = MaskImage {
            key: ImageKey::new(IdNamespace(1), 1),
            width: 2,
            height: 1,
        };
        assert_eq!(
            image.rect_with_border(rect(10.0, 10.0, 4.0, 4.0)),
            rect(8.0, 6.0, 8.0, 12.0)
        );
    }

    #[test]
    fn references_into_the_document() {
        let images = MaskImages::new(ServoUrl::parse("https://example.org/a?b#c").unwrap());
        let is_reference = |url| images.is_reference_into_document(&url::Url::parse(url).unwrap());
        assert!(is_reference("https://example.org/a?b#mask"));
        assert!(!is_reference("https://example.org/a?b"));
        assert!(!is_reference("https://example.org/icons.svg#mask"));
    }

    #[test]
    fn the_position_of_the_element_does_not_change_the_key() {
        let layer_at = |offset: f32| {
            let offset = LayoutVector2D::new(offset, offset);
            let clip_rect = rect(0.0, 0.0, 8.0, 8.0).translate(offset);
            let tile = rect(0.0, 0.0, 2.0, 2.0).translate(offset);
            layer_geometry(&solid_layer(255, tile, clip_rect, true), clip_rect)
        };
        assert_eq!(layer_at(0.0), layer_at(16.0));
    }
}
