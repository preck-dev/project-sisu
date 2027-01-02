/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use app_units::{Au, MAX_AU};
use data_url::DataUrl;
use embedder_traits::ViewportDetails;
use euclid::default::{Transform2D, Vector2D};
use euclid::{Scale, Size2D};
use layout_api::{
    IFrameSize, LayoutElement, LayoutImageDestination, LayoutNode, SVGElementData, SVGHtml,
    SVGHtmlStep, SVGViewBox,
};
use malloc_size_of_derive::MallocSizeOf;
use net_traits::image_cache::{
    Image, ImageOrMetadataAvailable, VectorImage, VectorImageContent, content_region,
};
use net_traits::request::InternalRequest;
use rustc_hash::FxHashMap;
use script::layout_dom::ServoLayoutNode;
use servo_arc::Arc as ServoArc;
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_base::id::{BrowsingContextId, PipelineId};
use servo_url::ServoUrl;
use style::Zero;
use style::attr::AttrValue;
use style::computed_values::object_fit::T as ObjectFit;
use style::dom::OpaqueNode;
use style::logical_geometry::{LogicalAxis, WritingMode};
use style::properties::ComputedValues;
use style::url::ComputedUrl;
use style::values::CSSFloat;
use style::values::computed::Content;
use style::values::computed::image::Image as ComputedImage;
use style::values::generics::counters::{GenericContentItem, GenericContentItems};
use style::values::specified::length::LengthPercentage;
use url::Url;
use web_atoms::local_name;
use webrender_api::ImageKey;
use webrender_api::units::{DeviceIntSize, LayoutPoint, LayoutRect, LayoutSize};

use crate::containing_block::{ConstraintSpace, ContainingBlock, ContainingBlockSize};
use crate::context::{LayoutContext, LayoutImageCacheResult};
use crate::dom::NodeExt;
use crate::formatting_contexts::IndependentFormattingContext;
use crate::fragment_tree::{
    BaseFragment, BaseFragmentInfo, BoxFragment, CollapsedBlockMargins, Fragment,
    FragmentAndLogicalRect, FragmentChildren, IFrameFragment, ImageFragment, PhysicalBoxSides,
    PositioningFragment, SVGClip,
};
use crate::geom::{LogicalRect, LogicalVec2, PhysicalPoint, PhysicalRect, PhysicalSize};
use crate::layout_box_base::{IndependentFormattingContextLayoutResult, LayoutBoxBase};
use crate::positioned::PositioningContext;
use crate::sizing::{
    ComputeInlineContentSizes, InlineContentSizesResult, LazySize, SizeConstraint,
};
use crate::style_ext::{AspectRatio, Clamp, ComputedValuesExt, LayoutStyle};
use crate::{ArcRefCell, SharedStyle};

/// The most pixels that the parts of the picture of one inline SVG may have together. A page
/// chooses their size. The parts that do not fit are left out, from the last to be painted on.
const MAX_INLINE_SVG_AREA: u64 = 32 * 1024 * 1024;

/// Where the picture of a vector image goes, and what it is rasterized at.
struct PicturePlace {
    rect: PhysicalRect<Au>,
    raster_size: DeviceIntSize,
    /// How many pixels are rasterized.
    area: u64,
}

impl PicturePlace {
    /// The place of a picture that would fill `rect`, of which only `content` has something in it.
    /// `None` if that is nothing.
    fn new(
        mut rect: PhysicalRect<Au>,
        content: Option<VectorImageContent>,
        scale: f32,
    ) -> Option<Self> {
        let raster_size = Size2D::new(
            rect.width().scale_by(scale).to_px(),
            rect.height().scale_by(scale).to_px(),
        );
        let mut area = raster_size.width.max(0) as u64 * raster_size.height.max(0) as u64;
        // A part only covers what has something in it.
        if let Some(content) = content {
            let (full, region) = content_region(content, raster_size);
            if region.is_empty() {
                return None;
            }
            area = region.width() as u64 * region.height() as u64;
            let along =
                |length: Au, pixels: i32, full: i32| length.scale_by(pixels as f32 / full as f32);
            rect = PhysicalRect::new(
                PhysicalPoint::new(
                    rect.origin.x + along(rect.width(), region.min.x, full.width),
                    rect.origin.y + along(rect.height(), region.min.y, full.height),
                ),
                PhysicalSize::new(
                    along(rect.width(), region.width(), full.width),
                    along(rect.height(), region.height(), full.height),
                ),
            );
        }
        Some(Self {
            rect,
            raster_size,
            area,
        })
    }
}

/// The raster to show and where: that of `image` if it is ready, and else that of `previous`, where
/// `previous` belongs. `raster` is told whether it is asked for the previous picture.
fn shown_picture<T>(
    image: &VectorImage,
    previous: Option<&VectorImage>,
    place: impl Fn(&VectorImage) -> Option<PicturePlace>,
    raster: impl Fn(&VectorImage, DeviceIntSize, bool) -> Option<T>,
) -> Option<(T, PhysicalRect<Au>)> {
    let show = |image: &VectorImage, is_previous| {
        let place = place(image)?;
        Some((raster(image, place.raster_size, is_previous)?, place.rect))
    };
    show(image, false).or_else(|| show(previous?, true))
}

#[derive(Debug, MallocSizeOf)]
pub(crate) struct ReplacedContents {
    base_fragment_info: BaseFragmentInfo,
    pub kind: ReplacedContentKind,
    /// Whether or not this [`ReplacedContents`] is due to content replacement, i.e.
    /// `content: <image>` in style.
    pub is_content_replacement: bool,
    /// Whether or not this replaced element is selected by the document selection.
    #[conditional_malloc_size_of]
    pub selected: Arc<AtomicBool>,
    /// The style to use for selection overlays on top of this replaced content.
    pub selected_style: SharedStyle,
    /// The natural size of this replaced content.
    natural_size: NaturalSizes,
}

/// The natural dimensions of a replaced element, including a height, width, and
/// aspect ratio.
///
/// * Raster images always have an natural width and height, with 1 image pixel = 1px.
///   The natural ratio should be based on dividing those.
///   See <https://github.com/w3c/csswg-drafts/issues/4572> for the case where either is zero.
///   PNG specifically disallows this but I (SimonSapin) am not sure about other formats.
///
/// * Form controls have both natural width and height **but no natural ratio**.
///   See <https://github.com/w3c/csswg-drafts/issues/1044> and
///   <https://drafts.csswg.org/css-images/#natural-dimensions> “In general, […]”
///
/// * For SVG, see <https://svgwg.org/svg2-draft/coords.html#SizingSVGInCSS>
///   and again <https://github.com/w3c/csswg-drafts/issues/4572>.
///
/// * IFrames do not have natural width and height or natural ratio according
///   to <https://drafts.csswg.org/css-images/#intrinsic-dimensions>.
#[derive(Debug, MallocSizeOf)]
pub(crate) struct NaturalSizes {
    pub width: Option<Au>,
    pub height: Option<Au>,
    pub ratio: Option<CSSFloat>,
}

impl NaturalSizes {
    pub(crate) fn from_width_and_height(width: f32, height: f32) -> Self {
        // https://drafts.csswg.org/css-images/#natural-aspect-ratio:
        // "If an object has a degenerate natural aspect ratio (at least one part being
        // zero or infinity), it is treated as having no natural aspect ratio.""
        let ratio = if width.is_normal() && height.is_normal() {
            Some(width / height)
        } else {
            None
        };

        Self {
            width: Some(Au::from_f32_px(width)),
            height: Some(Au::from_f32_px(height)),
            ratio,
        }
    }

    /// Unlike [`Image::metadata`], which has a size for every image, this leaves out the
    /// dimensions that the image does not specify.
    pub(crate) fn from_vector_image(image: &VectorImage) -> Self {
        let natural_size = &image.natural_size;
        Self {
            width: natural_size.width.map(Au::from_f32_px),
            height: natural_size.height.map(Au::from_f32_px),
            ratio: natural_size.ratio,
        }
    }

    pub(crate) fn from_natural_size_in_dots(natural_size_in_dots: PhysicalSize<f64>) -> Self {
        // FIXME: should 'image-resolution' (when implemented) be used *instead* of
        // `script::dom::htmlimageelement::ImageRequest::current_pixel_density`?
        // https://drafts.csswg.org/css-images-4/#the-image-resolution
        let dppx = 1.0;
        let width = natural_size_in_dots.width as f32 / dppx;
        let height = natural_size_in_dots.height as f32 / dppx;
        Self::from_width_and_height(width, height)
    }

    pub(crate) fn empty() -> Self {
        Self {
            width: None,
            height: None,
            ratio: None,
        }
    }
}

#[derive(Debug, MallocSizeOf)]
pub(crate) struct CanvasInfo {
    pub source: Option<ImageKey>,
}

#[derive(Debug, MallocSizeOf)]
pub(crate) struct IFrameInfo {
    pub pipeline_id: PipelineId,
    pub browsing_context_id: BrowsingContextId,
}

#[derive(Debug, MallocSizeOf)]
pub(crate) struct ImageInfo {
    pub image: Option<Image>,
    pub showing_broken_image_icon: bool,
    pub url: Option<ServoUrl>,
    pub load_time: Option<CrossProcessInstant>,
}

#[derive(Debug, MallocSizeOf)]
pub(crate) struct VideoInfo {
    pub image_key: Option<ImageKey>,
    pub poster_or_src_url: Option<ServoUrl>,
    pub frame_load_time: Option<CrossProcessInstant>,
}

/// The `<foreignObject>` elements of an inline SVG, and the pictures that go between them.
#[derive(Debug, MallocSizeOf)]
pub(crate) struct SVGHtmlContent {
    #[conditional_malloc_size_of]
    pub html: std::sync::Arc<SVGHtml>,
    /// The picture above each of the cuts of `html`.
    pub pictures_above: Vec<Option<VectorImage>>,
    /// The one before each of these, to show while it is not ready.
    pub previous_pictures_above: Vec<Option<VectorImage>>,
    /// The content of each of the boxes of `html`. They are made after the replaced contents, and
    /// one is `None` if its element is gone.
    pub boxes: Vec<Option<ArcRefCell<IndependentFormattingContext>>>,
    /// The styles of the elements of the groups of `html`, which have their opacity.
    #[ignore_malloc_size_of = "Shared with the elements"]
    pub group_styles: FxHashMap<OpaqueNode, ServoArc<ComputedValues>>,
}

impl SVGHtmlContent {
    pub(crate) fn contexts(
        &self,
    ) -> impl Iterator<Item = &ArcRefCell<IndependentFormattingContext>> {
        self.boxes.iter().flatten()
    }
}

#[derive(Debug, MallocSizeOf)]
pub(crate) enum ReplacedContentKind {
    Image(ImageInfo),
    IFrame(IFrameInfo),
    Canvas(CanvasInfo),
    Video(VideoInfo),
    SVGElement {
        vector_image: Option<VectorImage>,
        /// What the element showed before a change of style, for as long as `vector_image` is not
        /// ready to be shown.
        /// Boxed because it is rarely there, to keep the enum small.
        previous_vector_image: Option<Box<VectorImage>>,
        has_viewbox: bool,
        /// [`SVGElementData::view_box`].
        view_box: Option<SVGViewBox>,
        /// [`SVGElementData::follows_size`].
        follows_size: bool,
        /// What goes on the picture, if the element has HTML that can be shown.
        html: Option<Box<SVGHtmlContent>>,
    },
    Audio,
}

impl ReplacedContentKind {
    pub(crate) fn paints_selection_highlight(&self) -> bool {
        !matches!(
            self,
            ReplacedContentKind::Audio |
                ReplacedContentKind::IFrame(..) |
                ReplacedContentKind::Canvas(..)
        )
    }
}

impl ReplacedContents {
    pub fn for_element(node: ServoLayoutNode<'_>, context: &LayoutContext) -> Option<Self> {
        if let Some(ref data_attribute_string) = node.as_typeless_object_with_data_attribute() &&
            let Some(url) = try_to_parse_image_data_url(data_attribute_string)
        {
            return Self::from_image_url(node, context, &ComputedUrl::Valid(ServoArc::new(url)));
        }

        let (kind, natural_size) = {
            if let Some((image_info, natural_size_in_dots)) = node.as_image() {
                if let Some(content_image) = Self::from_content_property(node, context) {
                    return Some(content_image);
                }
                (
                    ReplacedContentKind::Image(image_info),
                    NaturalSizes::from_natural_size_in_dots(natural_size_in_dots),
                )
            } else if let Some((canvas_info, natural_size_in_dots)) = node.as_canvas() {
                (
                    ReplacedContentKind::Canvas(canvas_info),
                    NaturalSizes::from_natural_size_in_dots(natural_size_in_dots),
                )
            } else if let Some(iframe_info) = node.as_iframe() {
                (
                    ReplacedContentKind::IFrame(iframe_info),
                    NaturalSizes::empty(),
                )
            } else if let Some((video_info, natural_size_in_dots)) = node.as_video() {
                (
                    ReplacedContentKind::Video(video_info),
                    natural_size_in_dots
                        .map_or_else(NaturalSizes::empty, NaturalSizes::from_natural_size_in_dots),
                )
            } else if let Some(svg_data) = node.as_svg() {
                Self::svg_kind_size(svg_data, context, node)
            } else if node
                .as_html_element()
                .is_some_and(|element| element.local_name() == &local_name!("audio"))
            {
                let natural_size = NaturalSizes {
                    width: None,
                    // 40px is the height of the controls.
                    // See /components/script/resources/media-controls.css
                    height: Some(Au::from_px(40)),
                    ratio: None,
                };
                (ReplacedContentKind::Audio, natural_size)
            } else {
                return Self::from_content_property(node, context);
            }
        };

        if let ReplacedContentKind::Image(ImageInfo {
            image: Some(Image::Raster(ref image)),
            ..
        }) = kind
        {
            context
                .image_resolver
                .handle_animated_image(node.opaque(), image.clone());
        }

        let paint_selection_highlight =
            kind.paints_selection_highlight() && node.replaced_is_selected();
        Some(Self {
            base_fragment_info: node.into(),
            kind,
            is_content_replacement: false,
            selected: Arc::new(AtomicBool::new(paint_selection_highlight)),
            selected_style: SharedStyle::new(node.selected_style(&context.style_context)),
            natural_size,
        })
    }

    fn svg_kind_size(
        svg_data: SVGElementData,
        context: &LayoutContext,
        node: ServoLayoutNode<'_>,
    ) -> (ReplacedContentKind, NaturalSizes) {
        let attr_to_computed = |attr_val: &AttrValue| {
            // See <https://github.com/w3c/csswg-drafts/issues/14117>:
            // > width and height only affect natural size if they're literal number-tokens,
            // > or dimension-tokens for an absolute length unit
            //
            // Note that numbers have already been converted into a length with px units.
            // The logic below avoids percentages, calc(), and non-absolute units.
            // Also requires a non-negative amount.
            match attr_val {
                AttrValue::LengthPercentage(_, Some(LengthPercentage::Length(length))) => length
                    .to_computed_pixel_length_without_context()
                    .ok()
                    .filter(|size| *size >= 0.),
                _ => None,
            }
        };
        let width = svg_data.width.and_then(attr_to_computed);
        let height = svg_data.height.and_then(attr_to_computed);

        let ratio = match (width, height) {
            (Some(width), Some(height)) if !width.is_zero() && !height.is_zero() => {
                Some(width / height)
            },
            _ => svg_data.view_box_ratio,
        };

        let natural_size = NaturalSizes {
            width: width.map(Au::from_f32_px),
            height: height.map(Au::from_f32_px),
            ratio,
        };

        let svg_source = match svg_data.source {
            None => {
                // The SVGSVGElement is not yet serialized, so we add it to a list
                // and hand it over to script to peform the serialization.
                context
                    .image_resolver
                    .queue_svg_element_for_serialization(node);
                None
            },
            // If `svg_source_result` is `Err()`, it means that the previous attempt
            // had errored, then don't attempt to serialize again.
            Some(svg_source_result) => svg_source_result.ok(),
        };

        let cached_image = svg_source.and_then(|svg_source| {
            context
                .image_resolver
                .get_cached_image_for_url(
                    node.opaque(),
                    svg_source,
                    LayoutImageDestination::BoxTreeConstruction,
                    InternalRequest::Yes,
                )
                .ok()
        });

        let to_vector_image = |image| match image {
            Image::Vector(mut vector_image) => {
                vector_image.svg_id = Some(svg_data.svg_id);
                vector_image
            },
            _ => unreachable!("SVG element can't contain a raster image."),
        };
        let vector_image = cached_image.map(to_vector_image);
        let previous_vector_image = svg_data
            .previous_source
            .and_then(|url| context.image_resolver.get_loaded_image_for_url(url))
            .map(|image| Box::new(to_vector_image(image)));

        let html = svg_data.html.map(|html| {
            let pictures_above = html
                .cuts
                .iter()
                .map(|cut| {
                    context
                        .image_resolver
                        .get_cached_image_for_url(
                            node.opaque(),
                            cut.picture_above.clone()?,
                            LayoutImageDestination::BoxTreeConstruction,
                            InternalRequest::Yes,
                        )
                        .ok()
                        .map(to_vector_image)
                })
                .collect();
            let previous_pictures_above = html
                .cuts
                .iter()
                .map(|cut| {
                    context
                        .image_resolver
                        .get_loaded_image_for_url(cut.previous_picture_above.clone()?)
                        .map(to_vector_image)
                })
                .collect();
            Box::new(SVGHtmlContent {
                html,
                pictures_above,
                previous_pictures_above,
                boxes: Vec::new(),
                group_styles: Default::default(),
            })
        });

        (
            ReplacedContentKind::SVGElement {
                vector_image,
                previous_vector_image,
                has_viewbox: svg_data.view_box_ratio.is_some(),
                view_box: svg_data.view_box,
                follows_size: svg_data.follows_size,
                html,
            },
            natural_size,
        )
    }

    fn from_content_property(node: ServoLayoutNode<'_>, context: &LayoutContext) -> Option<Self> {
        // If the `content` property is a single image URL, non-replaced boxes
        // and images get replaced with the given image.
        if let Content::Items(GenericContentItems { items, .. }) =
            node.style(&context.style_context).get_content() &&
            let [GenericContentItem::Image(image)] = items.as_slice()
        {
            // Invalid images are treated as zero-sized.
            let mut replaced_contents = Self::from_image(node, context, image)
                .unwrap_or_else(|| Self::zero_sized_invalid_image(node, context));

            replaced_contents.is_content_replacement = true;
            node.clear_fragments_and_dirty_fragment_caches_of_descendants();
            return Some(replaced_contents);
        }
        None
    }

    pub fn from_image_url(
        node: ServoLayoutNode<'_>,
        context: &LayoutContext,
        image_url: &ComputedUrl,
    ) -> Option<Self> {
        let ComputedUrl::Valid(image_url) = image_url else {
            return None;
        };
        let (image, width, height) = match context.image_resolver.get_or_request_image_or_meta(
            node.opaque(),
            image_url.clone().into(),
            LayoutImageDestination::BoxTreeConstruction,
            InternalRequest::No,
        ) {
            LayoutImageCacheResult::DataAvailable(img_or_meta) => match img_or_meta {
                ImageOrMetadataAvailable::ImageAvailable { image, .. } => {
                    if let Image::Raster(image) = &image {
                        context
                            .image_resolver
                            .handle_animated_image(node.opaque(), image.clone());
                    }
                    let metadata = image.metadata();
                    (Some(image), metadata.width as f32, metadata.height as f32)
                },
                ImageOrMetadataAvailable::MetadataAvailable(metadata, _id) => {
                    (None, metadata.width as f32, metadata.height as f32)
                },
            },
            LayoutImageCacheResult::Pending | LayoutImageCacheResult::LoadError => return None,
        };
        Some(Self {
            base_fragment_info: node.into(),
            kind: ReplacedContentKind::Image(ImageInfo {
                load_time: image.as_ref().and_then(|image| image.load_time()),
                image,
                showing_broken_image_icon: false,
                url: Some(image_url.clone().into()),
            }),
            is_content_replacement: false,
            selected: Arc::new(AtomicBool::new(node.replaced_is_selected())),
            selected_style: SharedStyle::new(node.selected_style(&context.style_context)),
            natural_size: NaturalSizes::from_width_and_height(width, height),
        })
    }

    pub fn from_image(
        element: ServoLayoutNode<'_>,
        context: &LayoutContext,
        image: &ComputedImage,
    ) -> Option<Self> {
        match image {
            ComputedImage::Url(image_url) => Self::from_image_url(element, context, image_url),
            _ => None, // TODO
        }
    }

    pub(crate) fn zero_sized_invalid_image(
        node: ServoLayoutNode<'_>,
        context: &LayoutContext,
    ) -> Self {
        Self {
            base_fragment_info: node.into(),
            kind: ReplacedContentKind::Image(ImageInfo {
                image: None,
                showing_broken_image_icon: false,
                url: None,
                load_time: None,
            }),
            is_content_replacement: false,
            selected: Default::default(),
            selected_style: SharedStyle::new(node.selected_style(&context.style_context)),
            natural_size: NaturalSizes::from_width_and_height(0., 0.),
        }
    }

    #[inline]
    fn is_broken_image(&self) -> bool {
        matches!(&self.kind, ReplacedContentKind::Image(image_info) if image_info.showing_broken_image_icon)
    }

    #[inline]
    fn content_size(
        &self,
        axis: LogicalAxis,
        preferred_aspect_ratio: Option<AspectRatio>,
        get_size_in_opposite_axis: &dyn Fn() -> SizeConstraint,
        get_fallback_size: &dyn Fn() -> Au,
    ) -> Au {
        let Some(ratio) = preferred_aspect_ratio else {
            return get_fallback_size();
        };
        let transfer = |size| ratio.compute_dependent_size(axis, size);
        match get_size_in_opposite_axis() {
            SizeConstraint::Definite(size) => transfer(size),
            SizeConstraint::MinMax(min_size, max_size) => get_fallback_size()
                .clamp_between_extremums(transfer(min_size), max_size.map(transfer)),
        }
    }

    fn calculate_fragment_rect(
        &self,
        style: &ServoArc<ComputedValues>,
        size: PhysicalSize<Au>,
    ) -> (PhysicalSize<Au>, PhysicalRect<Au>) {
        if let ReplacedContentKind::Image(ImageInfo {
            image: Some(Image::Raster(image)),
            showing_broken_image_icon: true,
            ..
        }) = &self.kind
        {
            let size = Size2D::new(
                Au::from_f32_px(image.metadata.width as f32),
                Au::from_f32_px(image.metadata.height as f32),
            )
            .min(size);
            return (PhysicalSize::zero(), size.into());
        }

        let natural_size = PhysicalSize::new(
            self.natural_size.width.unwrap_or(size.width),
            self.natural_size.height.unwrap_or(size.height),
        );

        let object_fit_size = self.natural_size.ratio.map_or(size, |width_over_height| {
            let preserve_aspect_ratio_with_comparison =
                |size: PhysicalSize<Au>, comparison: fn(&Au, &Au) -> bool| {
                    let candidate_width = size.height.scale_by(width_over_height);
                    if comparison(&candidate_width, &size.width) {
                        return PhysicalSize::new(candidate_width, size.height);
                    }

                    let candidate_height = size.width.scale_by(1. / width_over_height);
                    debug_assert!(comparison(&candidate_height, &size.height));
                    PhysicalSize::new(size.width, candidate_height)
                };

            match style.get_object_fit() {
                ObjectFit::Fill => size,
                ObjectFit::Contain => preserve_aspect_ratio_with_comparison(size, PartialOrd::le),
                ObjectFit::Cover => preserve_aspect_ratio_with_comparison(size, PartialOrd::ge),
                ObjectFit::None => natural_size,
                ObjectFit::ScaleDown => {
                    preserve_aspect_ratio_with_comparison(size.min(natural_size), PartialOrd::le)
                },
            }
        });

        let object_position = style.get_object_position();
        let horizontal_position = object_position
            .horizontal
            .to_used_value(size.width - object_fit_size.width);
        let vertical_position = object_position
            .vertical
            .to_used_value(size.height - object_fit_size.height);

        let object_position = PhysicalPoint::new(horizontal_position, vertical_position);
        (
            object_fit_size,
            PhysicalRect::new(object_position, object_fit_size),
        )
    }

    pub fn make_fragments(
        &self,
        layout_context: &LayoutContext,
        style: &ServoArc<ComputedValues>,
        size: PhysicalSize<Au>,
    ) -> Vec<FragmentAndLogicalRect> {
        let (object_fit_size, rect) = self.calculate_fragment_rect(style, size);
        let clip = PhysicalRect::new(PhysicalPoint::origin(), size);

        let base = BaseFragment::new(self.base_fragment_info, PhysicalSize::default());
        let logical_rect = |rect| {
            LogicalRect::from_physical(
                rect,
                style.writing_mode,
                LogicalVec2::from_physical_size(&size, style.writing_mode),
            )
        };
        match &self.kind {
            ReplacedContentKind::Image(image_info) => image_info
                .image
                .as_ref()
                .and_then(|image| {
                    let scale = layout_context.style_context.device_pixel_ratio();
                    let size = Size2D::new(
                        object_fit_size.width.scale_by(scale.0).to_px(),
                        object_fit_size.height.scale_by(scale.0).to_px(),
                    );
                    layout_context.image_resolver.image_key_from_cached_image(
                        image,
                        size,
                        self.base_fragment_info.tag.map(|tag| tag.node),
                    )
                })
                .map(|image_key| {
                    FragmentAndLogicalRect::new(
                        Fragment::Image(Arc::new(ImageFragment {
                            base,
                            style: style.clone().into(),
                            selected_style: self.selected_style.clone(),
                            clip,
                            image_key: Some(image_key),
                            showing_broken_image_icon: image_info.showing_broken_image_icon,
                            url: image_info.url.clone(),
                            load_time: image_info.load_time,
                            natural_width: self.natural_size.width,
                            natural_height: self.natural_size.height,
                            selected: self.selected.clone(),
                        })),
                        logical_rect(rect),
                    )
                })
                .into_iter()
                .collect(),
            ReplacedContentKind::Video(video_info) => {
                vec![FragmentAndLogicalRect::new(
                    Fragment::Image(Arc::new(ImageFragment {
                        base,
                        style: style.clone().into(),
                        selected_style: self.selected_style.clone(),
                        clip,
                        image_key: video_info.image_key,
                        showing_broken_image_icon: false,
                        url: video_info.poster_or_src_url.clone(),
                        load_time: video_info.frame_load_time,
                        natural_width: self.natural_size.width,
                        natural_height: self.natural_size.height,
                        selected: self.selected.clone(),
                    })),
                    logical_rect(rect),
                )]
            },
            ReplacedContentKind::IFrame(iframe) => {
                let size = Size2D::new(rect.size.width.to_f32_px(), rect.size.height.to_f32_px());
                let hidpi_scale_factor = layout_context.style_context.device_pixel_ratio();

                layout_context.iframe_sizes.lock().insert(
                    iframe.browsing_context_id,
                    IFrameSize {
                        browsing_context_id: iframe.browsing_context_id,
                        pipeline_id: iframe.pipeline_id,
                        viewport_details: ViewportDetails {
                            size,
                            hidpi_scale_factor: Scale::new(hidpi_scale_factor.0),
                            device_size: layout_context.device_size.cast_unit(),
                        },
                    },
                );
                vec![FragmentAndLogicalRect::new(
                    Fragment::IFrame(Arc::new(IFrameFragment {
                        base,
                        style: style.clone().into(),
                        pipeline_id: iframe.pipeline_id,
                    })),
                    logical_rect(rect),
                )]
            },
            ReplacedContentKind::Canvas(canvas_info) => {
                if self.natural_size.width == Some(Au::zero()) ||
                    self.natural_size.height == Some(Au::zero())
                {
                    return vec![];
                }

                let Some(image_key) = canvas_info.source else {
                    return vec![];
                };

                vec![FragmentAndLogicalRect::new(
                    Fragment::Image(Arc::new(ImageFragment {
                        base,
                        style: style.clone().into(),
                        selected_style: self.selected_style.clone(),
                        clip,
                        image_key: Some(image_key),
                        showing_broken_image_icon: false,
                        url: None,
                        load_time: None,
                        natural_width: self.natural_size.width,
                        natural_height: self.natural_size.height,
                        selected: self.selected.clone(),
                    })),
                    logical_rect(rect),
                )]
            },
            ReplacedContentKind::SVGElement {
                vector_image,
                previous_vector_image,
                has_viewbox,
                view_box,
                follows_size,
                html,
            } => {
                if *follows_size {
                    layout_context.image_resolver.note_svg_size(
                        self.base_fragment_info.tag.unwrap().node,
                        (size.width.to_f32_px(), size.height.to_f32_px()),
                    );
                }
                let vector_image = vector_image.as_ref().or(previous_vector_image.as_deref());
                let tag = self.base_fragment_info.tag.unwrap();
                let scale = layout_context.style_context.device_pixel_ratio();
                // Without a `viewBox` each picture has a size of its own, and one unit is one pixel.
                let picture_rect = |image: &VectorImage| {
                    if *has_viewbox {
                        let own_size = (image.metadata.width, image.metadata.height);
                        return view_box.map_or(rect, |view_box| {
                            view_box_picture_rect(&view_box, own_size, rect)
                        });
                    }
                    PhysicalSize::new(
                        image.metadata.width.try_into().map_or(MAX_AU, Au::from_px),
                        image.metadata.height.try_into().map_or(MAX_AU, Au::from_px),
                    )
                    .into()
                };
                let place = |image: &VectorImage| {
                    PicturePlace::new(
                        picture_rect(image),
                        image.content.as_deref().copied(),
                        scale.0,
                    )
                };
                let mut area_left = MAX_INLINE_SVG_AREA;
                let mut picture =
                    |image: &VectorImage, previous: Option<&VectorImage>, base: BaseFragment| {
                        // Counted whether it is ready or not, so that the same parts are left out
                        // each time.
                        if image.content.is_some() {
                            area_left = area_left.checked_sub(place(image)?.area)?;
                        }
                        let resolver = &layout_context.image_resolver;
                        let (raster, rect) =
                            shown_picture(image, previous, place, |image, size, is_previous| {
                                if is_previous {
                                    resolver.rasterized_vector_image(image, size)
                                } else {
                                    resolver.rasterize_vector_image(
                                        image.id,
                                        size,
                                        tag.node,
                                        image.svg_id,
                                    )
                                }
                            })?;
                        raster.id.map(|image_key| {
                            FragmentAndLogicalRect::new(
                                Fragment::Image(Arc::new(ImageFragment {
                                    base,
                                    style: style.clone().into(),
                                    selected_style: self.selected_style.clone(),
                                    clip,
                                    image_key: Some(image_key),
                                    showing_broken_image_icon: false,
                                    url: None,
                                    load_time: None,
                                    natural_width: self.natural_size.width,
                                    natural_height: self.natural_size.height,
                                    selected: self.selected.clone(),
                                })),
                                logical_rect(rect),
                            )
                        })
                    };

                let mut fragments: Vec<_> = vector_image
                    .and_then(|image| picture(image, previous_vector_image.as_deref(), base))
                    .into_iter()
                    .collect();
                let Some(content) = html else {
                    return fragments;
                };

                // What percentages refer to, and what takes the user units to the content box.
                let (viewport, to_content_box) = match content.html.view_box {
                    Some(view_box) if *has_viewbox => (
                        (view_box.width, view_box.height),
                        view_box_transform(&view_box, rect),
                    ),
                    _ => (
                        (size.width.to_f32_px(), size.height.to_f32_px()),
                        Transform2D::identity(),
                    ),
                };
                let [a, b, c, d, e, f] = content.html.root_transform;
                let to_content_box = to_content_box.then(&Transform2D::new(a, b, c, d, e, f));
                // What was painted before each group that is open.
                let mut open_groups = Vec::new();
                for (index, cut) in content.html.cuts.iter().enumerate() {
                    match cut.step {
                        SVGHtmlStep::Box(box_index) => {
                            let html_box = &content.html.boxes[box_index];
                            let [a, b, c, d, e, f] = html_box.transform;
                            let x = html_box.x.resolve(viewport.0);
                            let y = html_box.y.resolve(viewport.1);
                            let width = html_box.width.resolve(viewport.0);
                            let height = html_box.height.resolve(viewport.1);
                            let transform = Transform2D::translation(x, y)
                                .then(&Transform2D::new(a, b, c, d, e, f))
                                .then(&to_content_box);
                            // Large numbers and small ones can multiply to more than a number
                            // can hold.
                            let is_finite =
                                transform.to_array().iter().all(|value| value.is_finite());
                            // A box with a clip that cannot be shown is left out.
                            let clips: Option<Box<[SVGClip]>> = html_box
                                .clips
                                .iter()
                                .map(|clip| {
                                    SVGClip::new(
                                        clip,
                                        viewport,
                                        LayoutRect::from_origin_and_size(
                                            LayoutPoint::new(x, y),
                                            LayoutSize::new(width, height),
                                        ),
                                        &to_content_box,
                                    )
                                })
                                .collect();
                            if let Some(context) =
                                content.boxes.get(box_index).and_then(Option::as_ref) &&
                                let Some(clips) = clips &&
                                is_finite
                            {
                                let box_size = PhysicalSize::new(
                                    Au::from_f32_px(width),
                                    Au::from_f32_px(height),
                                );
                                fragments.push(FragmentAndLogicalRect::new(
                                    layout_foreign_object(
                                        layout_context,
                                        &context.borrow(),
                                        box_size,
                                        transform,
                                        clips,
                                    ),
                                    logical_rect(PhysicalRect::new(
                                        PhysicalPoint::origin(),
                                        box_size,
                                    )),
                                ));
                            }
                        },
                        SVGHtmlStep::GroupStart(_) => {
                            open_groups.push((std::mem::take(&mut fragments), cut.node));
                        },
                        SVGHtmlStep::GroupEnd => {
                            if let Some((before, node)) = open_groups.pop() {
                                let in_group = std::mem::replace(&mut fragments, before);
                                match content.group_styles.get(&node) {
                                    Some(group_style) => {
                                        let writing_mode = style.writing_mode;
                                        let logical_size =
                                            LogicalVec2::from_physical_size(&size, writing_mode);
                                        let group = PositioningFragment::new_group(
                                            group_style.clone(),
                                            size,
                                            FragmentChildren(in_group).into_physical_fragments(
                                                writing_mode,
                                                logical_size,
                                            ),
                                        );
                                        fragments.push(FragmentAndLogicalRect::new(
                                            Fragment::Positioning(group),
                                            logical_rect(PhysicalRect::new(
                                                PhysicalPoint::origin(),
                                                size,
                                            )),
                                        ));
                                    },
                                    None => fragments.extend(in_group),
                                }
                            }
                        },
                    }
                    let previous = content
                        .previous_pictures_above
                        .get(index)
                        .and_then(Option::as_ref);
                    let current = content.pictures_above.get(index).and_then(Option::as_ref);
                    if let Some(image) = current.or(previous) {
                        let base =
                            BaseFragment::new(self.base_fragment_info, PhysicalSize::default());
                        fragments.extend(picture(image, previous, base));
                    }
                }
                fragments
            },
            ReplacedContentKind::Audio => vec![],
        }
    }

    pub(crate) fn preferred_aspect_ratio(
        &self,
        style: &ComputedValues,
        padding_border_sums: &LogicalVec2<Au>,
        target_writing_mode: WritingMode,
    ) -> Option<AspectRatio> {
        if matches!(self.kind, ReplacedContentKind::Audio) {
            // This isn't specified, but other browsers don't support `aspect-ratio` on `<audio>`.
            // See <https://phabricator.services.mozilla.com/D118245>
            return None;
        }
        if self.is_broken_image() {
            // This isn't specified, but when an image is broken, we should prefer to the aspect
            // ratio from the style, rather than the aspect ratio from the broken image icon.
            // Note that the broken image icon *does* affect the content size of the image
            // though as we want the image to be as big as the icon if the size was not specified
            // in the style.
            style.preferred_aspect_ratio(None, padding_border_sums, target_writing_mode)
        } else {
            style.preferred_aspect_ratio(
                self.natural_size.ratio,
                padding_border_sums,
                target_writing_mode,
            )
        }
    }

    /// The inline size that would result from combining the natural size
    /// and the default object size, but disregarding the specified size.
    /// <https://drafts.csswg.org/css-images-3/#natural-dimensions>
    /// <https://drafts.csswg.org/css-images-3/#default-object-size>
    /// <https://drafts.csswg.org/css-images-3/#specified-size>
    pub(crate) fn fallback_inline_size(&self, writing_mode: WritingMode) -> Au {
        if writing_mode.is_horizontal() {
            self.natural_size.width.unwrap_or_else(|| Au::from_px(300))
        } else {
            self.natural_size.height.unwrap_or_else(|| Au::from_px(150))
        }
    }

    /// The block size that would result from combining the natural size
    /// and the default object size, but disregarding the specified size.
    /// <https://drafts.csswg.org/css-images-3/#natural-dimensions>
    /// <https://drafts.csswg.org/css-images-3/#default-object-size>
    /// <https://drafts.csswg.org/css-images-3/#specified-size>
    pub(crate) fn fallback_block_size(&self, writing_mode: WritingMode) -> Au {
        if writing_mode.is_horizontal() {
            self.natural_size.height.unwrap_or_else(|| Au::from_px(150))
        } else {
            self.natural_size.width.unwrap_or_else(|| Au::from_px(300))
        }
    }

    pub(crate) fn logical_natural_sizes(
        &self,
        writing_mode: WritingMode,
    ) -> LogicalVec2<Option<Au>> {
        if writing_mode.is_horizontal() {
            LogicalVec2 {
                inline: self.natural_size.width,
                block: self.natural_size.height,
            }
        } else {
            LogicalVec2 {
                inline: self.natural_size.height,
                block: self.natural_size.width,
            }
        }
    }

    #[inline]
    pub(crate) fn layout_style<'a>(&self, base: &'a LayoutBoxBase) -> LayoutStyle<'a> {
        LayoutStyle::Default(&base.style)
    }

    pub(crate) fn layout(
        &self,
        layout_context: &LayoutContext,
        containing_block_for_children: &ContainingBlock,
        preferred_aspect_ratio: Option<AspectRatio>,
        target_writing_mode: WritingMode,
        base: &LayoutBoxBase,
        lazy_block_size: &LazySize,
    ) -> IndependentFormattingContextLayoutResult {
        let inline_size = containing_block_for_children.inline_size();
        let content_block_size = self.content_size(
            LogicalAxis::Block,
            preferred_aspect_ratio,
            &|| SizeConstraint::Definite(inline_size),
            &|| self.fallback_block_size(target_writing_mode),
        );
        let size = LogicalVec2 {
            inline: inline_size,
            block: lazy_block_size.resolve(|| content_block_size),
        }
        .to_physical_size(target_writing_mode);
        IndependentFormattingContextLayoutResult {
            baselines: Default::default(),
            collapsible_margins_in_children: CollapsedBlockMargins::zero(),
            content_block_size,
            content_inline_size_for_table: None,
            // The result doesn't depend on `containing_block_for_children.size.block`,
            // but it depends on `lazy_block_size`, which is probably tied to that.
            depends_on_block_constraints: true,
            fragments: FragmentChildren(self.make_fragments(layout_context, &base.style, size)),
            specific_layout_info: None,
        }
    }

    pub(crate) fn is_svg_picture_only(&self) -> bool {
        matches!(
            self.kind,
            ReplacedContentKind::SVGElement { html: None, .. }
        )
    }

    pub(crate) fn svg_html_mut(&mut self) -> Option<&mut SVGHtmlContent> {
        match &mut self.kind {
            ReplacedContentKind::SVGElement { html, .. } => html.as_deref_mut(),
            _ => None,
        }
    }

    /// The boxes of the HTML in the `<foreignObject>` elements of an inline SVG.
    pub(crate) fn foreign_objects(
        &self,
    ) -> impl Iterator<Item = &ArcRefCell<IndependentFormattingContext>> {
        match &self.kind {
            ReplacedContentKind::SVGElement { html, .. } => html.as_deref(),
            _ => None,
        }
        .into_iter()
        .flat_map(SVGHtmlContent::contexts)
    }

    /// Set whether or not this [`ReplacedContents`] is selected. Returns `true` if anything
    /// changed.
    pub(crate) fn set_selection(&self, selected: bool) -> bool {
        // Only build a display list if the value changed and its content actually paints a
        // selection highlight.
        self.kind.paints_selection_highlight() &&
            self.selected.swap(selected, Ordering::Relaxed) != selected
    }
}

impl ComputeInlineContentSizes for ReplacedContents {
    fn compute_inline_content_sizes(
        &self,
        _: &LayoutContext,
        constraint_space: &ConstraintSpace,
    ) -> InlineContentSizesResult {
        debug_assert!(!constraint_space.has_quirky_block_size.0);
        let inline_content_size = self.content_size(
            LogicalAxis::Inline,
            constraint_space.preferred_aspect_ratio,
            &|| constraint_space.maybe_quirky_block_size,
            &|| self.fallback_inline_size(constraint_space.containing_block_writing_mode),
        );
        InlineContentSizesResult {
            sizes: inline_content_size.into(),
            depends_on_block_constraints: constraint_space.preferred_aspect_ratio.is_some(),
        }
    }
}

/// What takes the user units of an SVG with a `viewBox` to the place where its picture is, `rect`.
///
/// <https://svgwg.org/svg2-draft/coords.html#ComputingAViewportsTransform>
fn view_box_transform(view_box: &SVGViewBox, rect: PhysicalRect<Au>) -> Transform2D<f32> {
    let width = rect.size.width.to_f32_px();
    let height = rect.size.height.to_f32_px();
    let mut scale = (width / view_box.width, height / view_box.height);
    let mut offset = (rect.origin.x.to_f32_px(), rect.origin.y.to_f32_px());
    if let Some(align) = view_box.align {
        let both = if view_box.slice {
            scale.0.max(scale.1)
        } else {
            scale.0.min(scale.1)
        };
        scale = (both, both);
        offset.0 += (width - view_box.width * both) * align.0;
        offset.1 += (height - view_box.height * both) * align.1;
    }
    Transform2D::translation(-view_box.x, -view_box.y)
        .then_scale(scale.0, scale.1)
        .then_translate(Vector2D::new(offset.0, offset.1))
}

/// Where the picture of an SVG with a `viewBox` goes, for an element whose content is at `rect`.
/// The picture has the `viewBox` put into place for a viewport of its own size, `(width, height)`,
/// so that filling `rect` with it would distort the drawing where the two ratios differ.
fn view_box_picture_rect(
    view_box: &SVGViewBox,
    (width, height): (u32, u32),
    rect: PhysicalRect<Au>,
) -> PhysicalRect<Au> {
    // `preserveAspectRatio="none"` asks for just that.
    if view_box.align.is_none() {
        return rect;
    }
    let (width, height) = (width as f32, height as f32);
    let own_rect = PhysicalRect::new(
        PhysicalPoint::origin(),
        PhysicalSize::new(Au::from_f32_px(width), Au::from_f32_px(height)),
    );
    let in_picture = view_box_transform(view_box, own_rect);
    let in_element = view_box_transform(view_box, rect);
    let scale = in_element.m11 / in_picture.m11;
    if !scale.is_normal() {
        return rect;
    }
    PhysicalRect::new(
        PhysicalPoint::new(
            Au::from_f32_px(in_element.m31 - in_picture.m31 * scale),
            Au::from_f32_px(in_element.m32 - in_picture.m32 * scale),
        ),
        PhysicalSize::new(
            Au::from_f32_px(width * scale),
            Au::from_f32_px(height * scale),
        ),
    )
}

/// Lay out the content of a `<foreignObject>` in a box of this size.
fn layout_foreign_object(
    layout_context: &LayoutContext,
    context: &IndependentFormattingContext,
    size: PhysicalSize<Au>,
    transform: Transform2D<f32>,
    clips: Box<[SVGClip]>,
) -> Fragment {
    let style = context.style();
    let logical_size = LogicalVec2::from_physical_size(&size, style.writing_mode);
    let containing_block = ContainingBlock {
        size: ContainingBlockSize::new(
            logical_size.inline,
            SizeConstraint::Definite(logical_size.block),
        ),
        style,
    };
    let mut positioning_context = PositioningContext::default();
    let layout = context.layout(
        layout_context,
        &mut positioning_context,
        &containing_block,
        &(&containing_block).into(),
        None,
        &LazySize::intrinsic(),
    );
    let mut fragment = BoxFragment::new(
        context.base_fragment_info(),
        style.clone(),
        layout.fragments,
        size,
        PhysicalBoxSides::default(),
        None,
    );
    fragment.set_svg_transform(transform);
    fragment.set_svg_clips(clips);
    positioning_context.layout_collected_children(layout_context, &mut fragment);

    let fragment = Fragment::Box(Arc::new(fragment));
    context.base.set_fragment(fragment.clone());
    fragment
}

fn try_to_parse_image_data_url(string: &str) -> Option<Url> {
    if !string.starts_with("data:") {
        return None;
    }
    let data_url = DataUrl::process(string).ok()?;
    let mime_type = data_url.mime_type();
    if mime_type.type_ != "image" {
        return None;
    }

    // TODO: Find a better way to test for supported image formats. Currently this type of check is
    // repeated several places in Servo, but should be centralized somehow.
    if !matches!(
        mime_type.subtype.as_str(),
        "png" | "jpeg" | "gif" | "webp" | "bmp" | "ico"
    ) {
        return None;
    }

    Url::parse(string).ok()
}

#[cfg(test)]
mod tests {
    use net_traits::image_cache::PendingImageId;
    use pixels::{CorsStatus, ImageMetadata};

    use super::*;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> PhysicalRect<Au> {
        PhysicalRect::new(
            PhysicalPoint::new(Au::from_px(x), Au::from_px(y)),
            PhysicalSize::new(Au::from_px(width), Au::from_px(height)),
        )
    }

    /// The edges lie inside pixels, so that how they are rounded in `f32` does not matter.
    const SMALL: VectorImageContent = VectorImageContent {
        left: 0.105,
        top: 0.205,
        right: 0.295,
        bottom: 0.395,
    };
    const LARGE: VectorImageContent = VectorImageContent {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
    };

    fn image(id: u64, content: Option<VectorImageContent>) -> VectorImage {
        VectorImage {
            id: PendingImageId(id),
            svg_id: None,
            metadata: ImageMetadata {
                width: 100,
                height: 100,
            },
            natural_size: Default::default(),
            cors_status: CorsStatus::Safe,
            load_time: None,
            content: content.map(Box::new),
        }
    }

    fn place(image: &VectorImage) -> Option<PicturePlace> {
        PicturePlace::new(
            rect(10, 10, 100, 100),
            image.content.as_deref().copied(),
            1.0,
        )
    }

    /// The id and place of what is shown, when the pictures with the ids in `ready` are rasterized.
    fn shown(
        image: &VectorImage,
        previous: Option<&VectorImage>,
        ready: &[u64],
    ) -> Option<(u64, PhysicalRect<Au>)> {
        shown_picture(image, previous, place, |image, _, _| {
            ready.contains(&image.id.0).then_some(image.id.0)
        })
    }

    #[test]
    fn a_part_is_placed_where_it_has_something() {
        let whole = place(&image(1, None)).unwrap();
        assert_eq!(whole.rect, rect(10, 10, 100, 100));
        assert_eq!(whole.area, 10_000);
        // One pixel more on each side, for smooth edges.
        let part = place(&image(1, Some(SMALL))).unwrap();
        assert_eq!(part.rect, rect(19, 29, 22, 22));
        assert_eq!(part.area, 22 * 22);
        assert_eq!(part.raster_size, whole.raster_size);
    }

    #[test]
    fn the_previous_picture_stays_where_it_was() {
        let small = image(1, Some(SMALL));
        let large = image(2, Some(LARGE));
        let whole = image(3, None);
        let small_rect = rect(19, 29, 22, 22);
        let full_rect = rect(10, 10, 100, 100);

        assert_eq!(shown(&large, Some(&small), &[1]), Some((1, small_rect)));
        assert_eq!(shown(&small, Some(&large), &[2]), Some((2, full_rect)));
        assert_eq!(shown(&small, Some(&whole), &[3]), Some((3, full_rect)));
        assert_eq!(shown(&whole, Some(&small), &[1]), Some((1, small_rect)));
        assert_eq!(shown(&large, Some(&small), &[1, 2]), Some((2, full_rect)));
        assert_eq!(shown(&large, None, &[]), None);
    }
}
