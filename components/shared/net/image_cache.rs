/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::Arc;

use log::debug;
use malloc_size_of::{MallocSizeOf as MallocSizeOfTrait, MallocSizeOfOps};
use malloc_size_of_derive::MallocSizeOf;
use paint_api::CrossProcessPaintApi;
use pixels::{CorsStatus, DecodedRasterImage, ImageCodec, ImageMetadata, RasterImage};
use profile_traits::mem::Report;
use serde::{Deserialize, Serialize};
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_base::id::{PipelineId, WebViewId};
use servo_url::{ImmutableOrigin, ServoUrl};
use uuid::Uuid;
use webrender_api::ImageKey;
use webrender_api::units::{DeviceIntPoint, DeviceIntRect, DeviceIntSize};

use crate::FetchResponseMsg;
use crate::request::CorsSettings;

/// An interface for resolving font families and styles for SVG images.
pub trait FontResolver: resvg::usvg::FontResolver + Sync + Send + MallocSizeOfTrait {}

pub type VectorImageId = PendingImageId;

/// Represents either a raster image for which the pixel data is available or a vector image for
/// which only the natural dimensions are available and thus requires a further rasterization step
/// to render.
#[derive(Clone, Debug, MallocSizeOf)]
pub enum Image {
    /// A rasterized image. Pixel data is stored with premultiplied alpha.
    Raster(#[conditional_malloc_size_of] Arc<RasterImage>),
    /// A vector image that must be rasterized before it can be displayed.
    Vector(VectorImage),
}

#[derive(Clone, Debug, Deserialize, MallocSizeOf, Serialize)]
pub struct VectorImage {
    pub id: VectorImageId,
    pub svg_id: Option<Uuid>,
    /// The size that is used when the image has to have one. If the image does not specify
    /// its size, this is a guess: see [`Self::natural_size`].
    pub metadata: ImageMetadata,
    pub natural_size: VectorImageNaturalSize,
    pub cors_status: CorsStatus,
    pub load_time: Option<CrossProcessInstant>,
    /// For a part of an inline SVG: what has something in it. Such a picture is rasterized for an
    /// inline SVG only there, see [`content_region`].
    /// Boxed because it is rarely there, and layout keeps a `VectorImage` inline in its boxes.
    pub content: Option<Box<VectorImageContent>>,
}

/// An SVG with this attribute on its root is a part of the picture of an inline SVG.
pub const SVG_PART_ATTRIBUTE: &str = "data-svg-part";

/// The largest width and height of a rasterized vector image.
pub const MAX_SVG_PIXMAP_DIMENSION: i32 = 5000;

/// The part of a vector image that has something in it, in fractions of its width and height.
#[derive(Clone, Copy, Debug, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct VectorImageContent {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Of a vector image that is asked for at `size`: the size of the whole raster, and the pixels of it
/// that `content` covers, with one more on each side for smooth edges. These can be none.
pub fn content_region(
    content: VectorImageContent,
    size: DeviceIntSize,
) -> (DeviceIntSize, DeviceIntRect) {
    let full = DeviceIntSize::new(
        size.width.clamp(0, MAX_SVG_PIXMAP_DIMENSION),
        size.height.clamp(0, MAX_SVG_PIXMAP_DIMENSION),
    );
    let span = |start: f32, end: f32, length: i32| {
        let length_f32 = length as f32;
        // The casts saturate, and take NaN to 0.
        let start = ((start * length_f32).floor() as i32).saturating_sub(1);
        let end = ((end * length_f32).ceil() as i32).saturating_add(1);
        (start.clamp(0, length), end.clamp(0, length))
    };
    let (left, right) = span(content.left, content.right, full.width);
    let (top, bottom) = span(content.top, content.bottom, full.height);
    let region = DeviceIntRect::new(
        DeviceIntPoint::new(left, top),
        DeviceIntPoint::new(right.max(left), bottom.max(top)),
    );
    (full, region)
}

/// The natural dimensions of a vector image in CSS pixels. Any of them can be missing, for
/// example the width and the height of an SVG image that only has a `viewBox`.
///
/// <https://svgwg.org/svg2-draft/coords.html#SizingSVGInCSS>
#[derive(Clone, Copy, Debug, Default, Deserialize, MallocSizeOf, PartialEq, Serialize)]
pub struct VectorImageNaturalSize {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub ratio: Option<f32>,
}

impl Image {
    pub fn metadata(&self) -> ImageMetadata {
        match self {
            Image::Vector(image, ..) => image.metadata,
            Image::Raster(image) => image.metadata,
        }
    }

    pub fn cors_status(&self) -> CorsStatus {
        match self {
            Image::Vector(image) => image.cors_status,
            Image::Raster(image) => image.cors_status,
        }
    }

    pub fn as_raster_image(&self) -> Option<Arc<RasterImage>> {
        match self {
            Image::Raster(image) => Some(image.clone()),
            Image::Vector(..) => None,
        }
    }

    pub fn load_time(&self) -> Option<CrossProcessInstant> {
        match self {
            Image::Raster(image) => image.load_time,
            Image::Vector(image) => image.load_time,
        }
    }
}

/// Indicating either entire image or just metadata availability
#[derive(Clone, Debug, MallocSizeOf)]
pub enum ImageOrMetadataAvailable {
    ImageAvailable { image: Image, url: ServoUrl },
    MetadataAvailable(ImageMetadata, PendingImageId),
}

/// The result of requesting vector image rasterization.
#[derive(Clone, Debug, MallocSizeOf)]
pub enum RasterizationResult {
    /// The raster image is already available in the cache.
    Image(RasterImage),
    /// The image is being rasterized asynchronously.
    PendingRasterization,
    /// Rasterization was not started because the requested parameters were invalid.
    InvalidSvgParameters,
}

pub type ImageCacheResponseCallback = Box<dyn Fn(ImageCacheResponseMessage) + Send + 'static>;

/// This is optionally passed to the image cache when requesting
/// and image, and returned to the specified event loop when the
/// image load completes. It is typically used to trigger a reflow
/// and/or repaint.
#[derive(MallocSizeOf)]
pub struct ImageLoadListener {
    pipeline_id: PipelineId,
    pub id: PendingImageId,
    #[ignore_malloc_size_of = "Difficult to measure FnOnce"]
    callback: ImageCacheResponseCallback,
}

impl ImageLoadListener {
    pub fn new(
        callback: ImageCacheResponseCallback,
        pipeline_id: PipelineId,
        id: PendingImageId,
    ) -> ImageLoadListener {
        ImageLoadListener {
            pipeline_id,
            callback,
            id,
        }
    }

    pub fn respond(&self, response: ImageResponse) {
        self.respond_with_refusal(response, None);
    }

    /// Respond, and say why we refuse to show the image if we do.
    pub fn respond_with_refusal(&self, response: ImageResponse, refusal: Option<String>) {
        debug!("Notifying listener");
        (self.callback)(ImageCacheResponseMessage::NotifyPendingImageLoadStatus(
            PendingImageResponse {
                pipeline_id: self.pipeline_id,
                response,
                id: self.id,
                refusal,
            },
        ));
    }
}

/// The returned image.
#[derive(Clone, Debug, MallocSizeOf)]
pub enum ImageResponse {
    /// The requested image was loaded.
    Loaded(Image, ServoUrl),
    /// The request image metadata was loaded.
    MetadataLoaded(ImageMetadata),
    /// The requested image failed to load or decode.
    FailedToLoadOrDecode,
}

/// The unique id for an image that has previously been requested.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, MallocSizeOf, PartialEq, Serialize)]
pub struct PendingImageId(pub u64);

#[derive(Clone, Debug)]
pub struct PendingImageResponse {
    pub pipeline_id: PipelineId,
    pub response: ImageResponse,
    pub id: PendingImageId,
    /// A message for the page's console, if the image is beyond one of our limits.
    pub refusal: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RasterizationCompleteResponse {
    pub pipeline_id: PipelineId,
    pub image_id: PendingImageId,
    pub requested_size: DeviceIntSize,
    /// A message for the page's console, if the image is too much work to draw at this size. It is
    /// transparent then.
    pub refusal: Option<String>,
}

#[derive(Clone, Debug)]
pub enum ImageCacheResponseMessage {
    NotifyPendingImageLoadStatus(PendingImageResponse),
    VectorImageRasterizationComplete(RasterizationCompleteResponse),
}

// ======================================================================
// ImageCache public API.
// ======================================================================

pub enum ImageCacheResult {
    Available(ImageOrMetadataAvailable),
    FailedToLoadOrDecode,
    Pending(PendingImageId),
    ReadyForRequest(PendingImageId),
}

/// A shared [`ImageCacheFactory`] is a per-process data structure used to create an [`ImageCache`]
/// inside that process in any `ScriptThread`. This allows sharing the same font database (for
/// SVGs) and also decoding thread pool among all [`ImageCache`]s in the same process.
pub trait ImageCacheFactory: Sync + Send {
    fn create(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        paint_api: &CrossProcessPaintApi,
        font_resolver: Arc<dyn FontResolver>,
    ) -> Arc<dyn ImageCache>;
}

/// An [`ImageCache`] manages fetching and decoding images for a single `Pipeline` for its
/// `Document` and all of its associated `Worker`s.
pub trait ImageCache: Sync + Send {
    fn memory_reports(&self, prefix: &str, ops: &mut MallocSizeOfOps) -> Vec<Report>;

    #[cfg(feature = "test-util")]
    /// Returns the number of rasterization tasks
    fn number_of_rasterize_tasks(&self) -> usize;

    /// Lower the bound on the pictures of the inline SVGs of the page.
    #[cfg(feature = "test-util")]
    fn set_max_inline_svg_area(&self, area: u64);

    #[cfg(feature = "test-util")]
    /// Returns the number of loaded images that wait for a WebRender image key
    fn number_of_images_waiting_for_keys(&self) -> usize;

    /// Get an [`ImageKey`] to be used for external WebRender image management for
    /// things like canvas rendering. Returns `None` when an [`ImageKey`] cannot
    /// be generated properly.
    fn get_image_key(&self) -> Option<ImageKey>;

    /// Definitively check whether there is a cached, fully loaded image available.
    fn get_image(
        &self,
        url: ServoUrl,
        origin: ImmutableOrigin,
        cors_setting: Option<CorsSettings>,
    ) -> Option<Image>;

    /// Returns if the Image is already in the cache or not. If the Image is not yet completely decoded, we return [`ImageCacheResult::Pending`] or [`ImageCacheResult::Available`].
    fn get_cached_image_status(
        &self,
        url: ServoUrl,
        origin: &ImmutableOrigin,
        cors_setting: Option<CorsSettings>,
    ) -> ImageCacheResult;

    /// Returns `RasterizationResult::Image` if the given `image_id` has already been rasterized at the given `size`.
    /// Returns `RasterizationResult::PendingRasterization` if a new job was triggered to perform the rasterization.
    /// If a notification is needed after rasterization is completed, the `add_rasterization_complete_listener`
    /// API below can be used to add a listener.
    /// Returns `RasterizationResult::InvalidSvgParameters` if the parameters were invalid & no job was started.
    fn rasterize_vector_image(
        &self,
        image_id: VectorImageId,
        size: DeviceIntSize,
        svg_id: Option<Uuid>,
    ) -> RasterizationResult;

    /// Adds a new listener to be notified once the given `image_id` has been rasterized at
    /// the given `size`. The listener will receive a `VectorImageRasterizationComplete`
    /// message on the given `sender`, even if the listener is called after rasterization
    /// at has already completed.
    fn add_rasterization_complete_listener(
        &self,
        pipeline_id: PipelineId,
        image_id: VectorImageId,
        size: DeviceIntSize,
        callback: ImageCacheResponseCallback,
    );

    /// Tells the cache that the inline SVG with the given id no longer shows the picture at `url`.
    /// Inline SVGs with the same source share one picture. It is removed, with everything that was
    /// rasterized from it, once none of them shows it. Returns whether it was removed.
    fn evict_inline_svg_picture(
        &self,
        url: &ServoUrl,
        origin: &ImmutableOrigin,
        svg_id: &Uuid,
    ) -> bool;

    /// Synchronously get the broken image icon for this [`ImageCache`]. This will
    /// allocate space for this icon and upload it to WebRender.
    fn get_broken_image_icon(&self) -> Option<Arc<RasterImage>>;

    /// Add a new listener for the given pending image id. If the image is already present,
    /// the responder will still receive the expected response.
    fn add_listener(&self, listener: ImageLoadListener);

    /// Inform the image cache about a response for a pending request.
    fn notify_pending_response(&self, id: PendingImageId, action: FetchResponseMsg);

    /// Fills the image cache with a batch of keys.
    fn dispatch_fill_key_cache_with_batch_of_keys(&self, image_keys: Vec<ImageKey>);

    /// Clear the image cache.
    fn clear(&self);

    /// The page's web view is hidden or shown. When it is shown, the pictures that were given
    /// back are decoded again. Returns the number for [`Self::release_pictures`].
    fn set_hidden(&self, hidden: bool) -> u64;

    /// Give back the decoded pixels of the page's pictures, unless the web view was shown or
    /// hidden again since [`Self::set_hidden`] returned `hidden_since`.
    fn release_pictures(&self, hidden_since: u64);

    /// Put every picture back into painting before this returns, if the page is shown: for a
    /// screenshot, which must not catch a stand-in. Returns whether a picture was put back since
    /// the last call, by this one or before it.
    fn restore_pictures_now(&self) -> bool;

    /// The number of pictures that painting has only a stand-in for.
    #[cfg(feature = "test-util")]
    fn number_of_released_pictures(&self) -> usize;

    /// Takes an encoded image as a buffer of bytes and returns a decoded [`DecodedImage`].
    fn decode_image(&self, buffer: &[u8]) -> Option<DecodedRasterImage>;

    /// Returns the ImageCodec directly.
    fn codec(&self) -> Arc<dyn ImageCodec>;
}
