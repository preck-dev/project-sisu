/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::borrow::Cow;
use std::cell::{Cell, OnceCell};
use std::cmp::min;
use std::collections::hash_map::Entry::{self, Occupied, Vacant};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::{mem, thread_local};

use embedder_traits::resources::ResourceBytes;
use imsz::imsz_from_reader;
use log::{debug, error, warn};
use malloc_size_of::{MallocConditionalSizeOf, MallocSizeOf as MallocSizeOfTrait, MallocSizeOfOps};
use malloc_size_of_derive::MallocSizeOf;
use mime::Mime;
use net_traits::image_cache::{
    FontResolver, Image, ImageCache, ImageCacheFactory, ImageCacheResponseCallback,
    ImageCacheResponseMessage, ImageCacheResult, ImageLoadListener, ImageOrMetadataAvailable,
    ImageResponse, PendingImageId, RasterizationCompleteResponse, RasterizationResult,
    SVG_PART_ATTRIBUTE, VectorImage, VectorImageContent, VectorImageNaturalSize, content_region,
};
use net_traits::request::CorsSettings;
use net_traits::{FetchResponseMsg, Metadata, NetworkError};
use paint_api::{CrossProcessPaintApi, ImageUpdate, SerializableImageData};
use parking_lot::Mutex;
use pixels::{
    CorsStatus, DecodedRasterImage, ImageCodec, ImageFrame, ImageMetadata, PixelData, PixelFormat,
    RasterImage, catch_decoder_panic, is_catching_decoder_panic, load_from_memory,
    svg_entities_are_within_limit, svg_entity_growth,
};
use profile_traits::mem::{Report, ReportKind};
use profile_traits::path;
use resvg::tiny_skia;
use resvg::usvg::{self};
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_base::generic_channel::GenericSharedMemory;
use servo_base::id::{PipelineId, WebViewId};
use servo_base::threadpool::ThreadPool;
use servo_url::{ImmutableOrigin, ServoUrl};
use uuid::Uuid;
use webrender_api::units::DeviceIntSize;
use webrender_api::{ImageDescriptor, ImageKey as WebRenderImageKey};

use crate::image_cache::KeyCacheState::PipelineClosed;
use crate::svg_circles::without_circles;
use crate::svg_drawing::{MAX_SVG_DRAWING, svg_drawing_work};
use crate::svg_work::{
    GZIP_MAGIC_NUMBER, MAX_SVG_WORK, is_svg_source_simple, is_svg_type, take_svg_work, unpack_svg,
};

const MAX_SVG_DEPTH: u32 = 500;

/// The largest number of bytes that the source of one SVG picture may have: unpacked, with what its
/// entities add, and with the SVG pictures in `data:` addresses inside of it.
///
/// `usvg` needs many times the size of the source in memory. The figures are in
/// `docs/measurements/svg-image-limits.md`.
const MAX_SVG_SOURCE: usize = 32 * 1024 * 1024;

thread_local! {
    /// How much of [`MAX_SVG_SOURCE`] is left to the picture that this thread parses, or `None` once
    /// something in the picture was too large. `usvg` parses the pictures inside of a picture on the
    /// same thread.
    static SVG_SOURCE_LEFT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Returns `true` if embedder's custom panic hook handler should *not* treat the panic
/// as a fatal error that requires termination of the engine.
///
/// This is needed to catch and silence panics in the decoders of pictures and in the `resvg`
/// crate. `servoshell` registers a custom panic hook that aborts the process in `hard_fail`
/// mode even when using `catch_unwind`.
pub fn should_panic_hook_suppress_termination() -> bool {
    is_catching_decoder_panic()
}

// We bake in rippy.png as a fallback, in case the embedder does not provide a broken
// image icon resource. This version is 229 bytes, so don't exchange it against
// something of higher resolution.
const FALLBACK_RIPPY: &[u8] = include_bytes!("resources/rippy.png");

/// The current SVG stack relies on `resvg` to provide the natural dimensions of
/// the SVG, which it automatically infers from the width/height/viewBox properties
/// of the SVG. Since these can be arbitrarily large, this can cause us to allocate
/// a pixmap with very large dimensions leading to the process being killed due to
/// memory exhaustion. For example, the `/css/css-transforms/perspective-svg-001.html`
/// test uses very large values for viewBox. Hence, we just clamp the maximum
/// width/height of the pixmap allocated for rasterization.
const MAX_SVG_PIXMAP_DIMENSION: u32 = net_traits::image_cache::MAX_SVG_PIXMAP_DIMENSION as u32;

/// The most pixels that the rasterized pictures of all inline SVGs of one page may have. A page
/// chooses their sizes and their number. 4 bytes each, so this is 512 MiB.
const MAX_INLINE_SVG_PAGE_AREA: u64 = 128 * 1024 * 1024;

/// Rasterizing an SVG at this size panics, for the test of what happens then.
#[cfg(feature = "test-util")]
pub const SIZE_THAT_PANICS: DeviceIntSize = DeviceIntSize::new(4999, 1);

//
// TODO(gw): Remaining work on image cache:
//     * Make use of the prefetch support in various parts of the code.
//     * Profile time in GetImageIfAvailable - might be worth caching these
//       results per paint / layout.
//
// MAYBE(Yoric):
//     * For faster lookups, it might be useful to store the LoadKey in the
//       DOM once we have performed a first load.

// ======================================================================
// Helper functions.
// ======================================================================

/// Why an SVG document is not shown.
enum SvgError {
    /// It cannot be read.
    Invalid(String),
    /// It is beyond one of our limits. The page is told so in its console.
    Refused(&'static str),
}

const SVG_TOO_LARGE: SvgError = SvgError::Refused("it is too large");

/// Parse an SVG document, and find out which natural dimensions it has.
fn parse_svg_document_in_memory(
    bytes: &[u8],
    usvg_options: Arc<usvg::Options>,
    font_resolver: Arc<dyn FontResolver>,
) -> Result<ParsedSvg, SvgError> {
    let image_string_href_resolver =
        Box::new(move |_: &str, _: &usvg::Options, _: &usvg::Resolvers| {
            // Do not try to load `href` in <image> as local file path.
            None
        });
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: svg_data_resolver(),
            resolve_string: image_string_href_resolver,
        },
        font: font_resolver.as_ref(),
    };

    SVG_SOURCE_LEFT.set(Some(MAX_SVG_SOURCE));
    let source = svg_source(bytes)?;
    let result = parse_svg_tree(&source, &usvg_options, &resolvers);
    // `usvg` leaves out a picture inside of this one that is refused, and goes on.
    if SVG_SOURCE_LEFT.get().is_none() {
        return Err(SvgError::Refused(
            "an SVG picture inside of it is too large",
        ));
    }
    result
}

/// Unpack the source of an SVG document if it is compressed, and refuse it if it is too large or its
/// entities could make it so. To be asked before the document is parsed.
fn svg_source(bytes: &[u8]) -> Result<Cow<'_, [u8]>, SvgError> {
    let left = SVG_SOURCE_LEFT.take().ok_or(SVG_TOO_LARGE)?;
    let source = unpack_svg(bytes, left).map_err(|length| {
        // What was unpacked for nothing counts too, or a picture could have that done many times.
        SVG_SOURCE_LEFT.set(left.checked_sub(length));
        SvgError::Invalid("it cannot be unpacked".into())
    })?;
    // `usvg` would unpack this again, without a limit.
    if matches!(source, Cow::Owned(_)) && source.starts_with(GZIP_MAGIC_NUMBER) {
        return Err(SvgError::Refused("it is compressed twice"));
    }

    if !svg_entities_are_within_limit(&source) {
        return Err(SvgError::Refused("its entities are too large"));
    }
    let growth = svg_entity_growth(&source);
    let left = left
        .checked_sub(source.len() + growth)
        .ok_or(SVG_TOO_LARGE)?;
    if !is_svg_source_simple(&source, growth) {
        return Err(SvgError::Refused(
            "it has too many attributes or namespaces",
        ));
    }
    SVG_SOURCE_LEFT.set(Some(left));
    Ok(source)
}

/// What `usvg` calls for the pictures in `data:` addresses. The limits hold for SVG in them too.
fn svg_data_resolver() -> usvg::ImageHrefDataResolverFn<'static> {
    let resolve = usvg::ImageHrefResolver::default_data_resolver();
    Box::new(move |mime, data, options, resolvers| {
        if !mime
            .split_once('/')
            .is_some_and(|(main, sub)| is_svg_type(main, sub))
        {
            return resolve(mime, data, options, resolvers);
        }
        let unpacked = match svg_source(&data).ok()? {
            Cow::Owned(unpacked) => Some(Arc::new(unpacked)),
            Cow::Borrowed(_) => None,
        };
        resolve(mime, unpacked.unwrap_or(data), options, resolvers)
    })
}

fn parse_svg_xml(text: &str) -> Result<usvg::roxmltree::Document<'_>, usvg::Error> {
    let parsing_options = usvg::roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    usvg::roxmltree::Document::parse_with_options(text, parsing_options)
        .map_err(usvg::Error::ParsingFailed)
}

fn parse_svg_tree(
    bytes: &[u8],
    usvg_options: &usvg::Options,
    resolvers: &usvg::Resolvers,
) -> Result<ParsedSvg, SvgError> {
    let invalid = |error: usvg::Error| SvgError::Invalid(error.to_string());
    // This is what `usvg::Tree::from_data` does as well.
    let text = std::str::from_utf8(bytes).map_err(|_| invalid(usvg::Error::NotAnUtf8Str))?;
    let document = parse_svg_xml(text).map_err(invalid)?;
    let new_source = without_circles(&document, usvg_options.max_depth);
    let new_document = new_source
        .as_deref()
        .map(parse_svg_xml)
        .transpose()
        .map_err(invalid)?;
    // The work has to be counted on the document that `usvg` gets. In the original, the count would
    // go round in a circle until it is too deep.
    let drawn = new_document.as_ref().unwrap_or(&document);
    take_svg_work(drawn, MAX_SVG_DEPTH, &Cell::new(MAX_SVG_WORK)).map_err(|_| {
        SvgError::Refused("it is too large, or it uses its parts too often or too deeply")
    })?;
    let svg_tree = usvg::Tree::from_xmltree(drawn, usvg_options, resolvers).map_err(invalid)?;
    let natural_size = natural_size_of_svg_document(&document, &svg_tree);
    let content = document
        .root_element()
        .has_attribute(SVG_PART_ATTRIBUTE)
        .then(|| content_of_svg_tree(&svg_tree));
    Ok((svg_tree, natural_size, content))
}

type ParsedSvg = (
    usvg::Tree,
    VectorImageNaturalSize,
    Option<VectorImageContent>,
);

/// What has something in it, with strokes and filters.
fn content_of_svg_tree(svg_tree: &usvg::Tree) -> VectorImageContent {
    // There are no bounds for a tree that draws nothing.
    let Some(bounds) = svg_tree.root().abs_layer_bounding_box() else {
        return VectorImageContent {
            left: 0.,
            top: 0.,
            right: 0.,
            bottom: 0.,
        };
    };
    // The rasterization scales from this size.
    let size = svg_tree.size().to_int_size();
    let (width, height) = (size.width() as f32, size.height() as f32);
    VectorImageContent {
        left: bounds.left() / width,
        top: bounds.top() / height,
        right: bounds.right() / width,
        bottom: bounds.bottom() / height,
    }
}

fn natural_size_of_svg_tree(svg_tree: &usvg::Tree) -> VectorImageNaturalSize {
    let size = svg_tree.size();
    VectorImageNaturalSize {
        width: Some(size.width()),
        height: Some(size.height()),
        ratio: Some(size.width() / size.height()),
    }
}

/// Find out which natural dimensions the given SVG document has. The size of the
/// [`usvg::Tree`] does not tell this, because `usvg` makes up a size for a document
/// that does not specify one.
///
/// <https://svgwg.org/svg2-draft/coords.html#SizingSVGInCSS>
fn natural_size_of_svg_document(
    document: &usvg::roxmltree::Document,
    svg_tree: &usvg::Tree,
) -> VectorImageNaturalSize {
    let root = document.root_element();
    let is_absolute = |name: &str| {
        root.attribute(name).is_some_and(|value| {
            let value = value.trim();
            value.starts_with(|character: char| {
                character.is_ascii_digit() || matches!(character, '.' | '+')
            }) && !value.ends_with('%')
        })
    };
    let (has_width, has_height) = (is_absolute("width"), is_absolute("height"));
    if has_width && has_height {
        return natural_size_of_svg_tree(svg_tree);
    }

    let ratio = root.attribute("viewBox").and_then(|view_box| {
        let mut numbers = view_box
            .split(|character: char| character.is_ascii_whitespace() || character == ',')
            .filter(|number| !number.is_empty())
            .map(|number| number.parse::<f32>().ok());
        let (width, height) = (numbers.nth(2)??, numbers.next()??);
        (width > 0.0 && height > 0.0).then_some(width / height)
    });
    let size = svg_tree.size();
    VectorImageNaturalSize {
        width: has_width.then_some(size.width()),
        height: has_height.then_some(size.height()),
        ratio,
    }
}

fn decode_bytes_sync(
    image_decoder: &dyn ImageCodec,
    key: LoadKey,
    bytes: &[u8],
    cors: CorsStatus,
    content_type: Option<Mime>,
    usvg_options: Arc<usvg::Options>,
    font_resolver: Arc<dyn FontResolver>,
) -> DecoderMsg {
    let is_svg_document = content_type.is_some_and(|content_type| {
        (
            content_type.type_(),
            content_type.subtype(),
            content_type.suffix(),
        ) == (mime::IMAGE, mime::SVG, Some(mime::XML))
    });

    // A picture that cannot be decoded is a broken picture, also if the decoder panics.
    let image = catch_decoder_panic(|| {
        if is_svg_document {
            match parse_svg_document_in_memory(bytes, usvg_options, font_resolver) {
                Ok((svg_tree, natural_size, content)) => {
                    Ok(RasterOrVectorImage::Vector(VectorImageData {
                        natural_size,
                        content,
                        svg_tree: Arc::new(svg_tree),
                        cors_status: cors,
                    }))
                },
                Err(SvgError::Invalid(error)) => {
                    warn!("Error when parsing SVG data: {error}");
                    Err(None)
                },
                Err(SvgError::Refused(reason)) => Err(Some(reason)),
            }
        } else {
            load_from_memory(image_decoder, bytes, cors)
                .map(RasterOrVectorImage::Raster)
                .ok_or(None)
        }
    })
    .unwrap_or(Err(None));

    DecoderMsg { key, image }
}

fn set_webrender_image_key(
    paint_api: &CrossProcessPaintApi,
    image: &mut RasterImage,
    image_key: WebRenderImageKey,
) {
    if image.id.is_some() {
        return;
    }

    let (descriptor, ipc_shared_memory, should_be_cached) =
        image.webrender_image_descriptor_and_data_for_frame(0);
    let data = SerializableImageData::Raw(ipc_shared_memory);

    paint_api.add_image(image_key, descriptor, data, should_be_cached);
    image.id = Some(image_key);
}

// ======================================================================
// Aux structs and enums.
// ======================================================================

/// <https://html.spec.whatwg.org/multipage/#list-of-available-images>
type ImageKey = (ServoUrl, ImmutableOrigin, Option<CorsSettings>);

// Represents all the currently pending loads/decodings. For
// performance reasons, loads are indexed by a dedicated load key.
#[derive(Default, MallocSizeOf)]
struct AllPendingLoads {
    // The loads, indexed by a load key. Used during most operations,
    // for performance reasons.
    loads: FxHashMap<LoadKey, PendingLoad>,

    // Get a load key from its url and requesting origin. Used ony when starting and
    // finishing a load or when adding a new listener.
    url_to_load_key: HashMap<ImageKey, LoadKey>,

    // A counter used to generate instances of LoadKey
    keygen: LoadKeyGenerator,
}

impl AllPendingLoads {
    fn new() -> AllPendingLoads {
        AllPendingLoads {
            loads: FxHashMap::default(),
            url_to_load_key: HashMap::default(),
            keygen: LoadKeyGenerator::new(),
        }
    }

    // get a PendingLoad from its LoadKey.
    fn get_by_key_mut(&mut self, key: &LoadKey) -> Option<&mut PendingLoad> {
        self.loads.get_mut(key)
    }

    fn remove(&mut self, key: &LoadKey) -> Option<PendingLoad> {
        self.loads.remove(key).inspect(|pending_load| {
            self.url_to_load_key
                .remove(&(
                    pending_load.url.clone(),
                    pending_load.load_origin.clone(),
                    pending_load.cors_setting,
                ))
                .unwrap();
        })
    }

    fn get_cached(
        &mut self,
        url: ServoUrl,
        origin: &ImmutableOrigin,
        cors_status: Option<CorsSettings>,
    ) -> CacheResult<'_> {
        match self
            .url_to_load_key
            .entry((url.clone(), origin.clone(), cors_status))
        {
            Occupied(url_entry) => {
                let load_key = url_entry.get();
                CacheResult::Hit(*load_key, self.loads.get_mut(load_key).unwrap())
            },
            Vacant(url_entry) => {
                let load_key = self.keygen.next();
                url_entry.insert(load_key);

                let pending_load = PendingLoad::new(url, origin.clone(), cors_status);
                match self.loads.entry(load_key) {
                    Occupied(_) => unreachable!(),
                    Vacant(load_entry) => {
                        let mut_load = load_entry.insert(pending_load);
                        CacheResult::Miss(Some((load_key, mut_load)))
                    },
                }
            },
        }
    }
}

/// Result of accessing a cache.
enum CacheResult<'a> {
    /// The value was in the cache.
    Hit(LoadKey, &'a mut PendingLoad),
    /// The value was not in the cache and needed to be regenerated.
    Miss(Option<(LoadKey, &'a mut PendingLoad)>),
}

/// Represents an image that has completed loading.
/// Images that fail to load (due to network or decode
/// failure) are still stored here, so that they aren't
/// fetched again.
#[derive(MallocSizeOf)]
struct CompletedLoad {
    image_response: ImageResponse,
    id: PendingImageId,
}

impl CompletedLoad {
    fn new(image_response: ImageResponse, id: PendingImageId) -> CompletedLoad {
        CompletedLoad { image_response, id }
    }
}

#[derive(Clone, MallocSizeOf)]
struct VectorImageData {
    #[conditional_malloc_size_of]
    svg_tree: Arc<usvg::Tree>,
    natural_size: VectorImageNaturalSize,
    content: Option<VectorImageContent>,
    cors_status: CorsStatus,
}

impl std::fmt::Debug for VectorImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VectorImageData").finish()
    }
}

enum RasterOrVectorImage {
    Raster(RasterImage),
    Vector(VectorImageData),
}

/// Message that the decoder worker threads send to the image cache.
struct DecoderMsg {
    key: LoadKey,
    /// If there is no image, the error says why if one of our limits is the reason.
    image: Result<RasterOrVectorImage, Option<&'static str>>,
}

#[derive(MallocSizeOf)]
enum ImageBytes {
    InProgress(Vec<u8>),
    Complete(#[conditional_malloc_size_of] Arc<Vec<u8>>),
}

impl ImageBytes {
    fn extend_from_slice(&mut self, data: &[u8]) {
        match *self {
            ImageBytes::InProgress(ref mut bytes) => bytes.extend_from_slice(data),
            ImageBytes::Complete(_) => panic!("attempted modification of complete image bytes"),
        }
    }

    fn mark_complete(&mut self) -> Arc<Vec<u8>> {
        let mut bytes = {
            let own_bytes = match *self {
                ImageBytes::InProgress(ref mut bytes) => bytes,
                ImageBytes::Complete(_) => panic!("attempted modification of complete image bytes"),
            };
            mem::take(own_bytes)
        };
        bytes.shrink_to_fit();
        let bytes = Arc::new(bytes);
        *self = ImageBytes::Complete(bytes.clone());
        bytes
    }

    fn as_slice(&self) -> &[u8] {
        match *self {
            ImageBytes::InProgress(ref bytes) => bytes,
            ImageBytes::Complete(ref bytes) => bytes,
        }
    }

    fn set_capacity(&mut self, size: usize) {
        match self {
            ImageBytes::InProgress(items) => items.reserve(size.saturating_sub(items.len())),
            ImageBytes::Complete(_) => error!("Want to set capacity on already completed image."),
        }
    }
}

// A key used to communicate during loading.
type LoadKey = PendingImageId;

#[derive(Default, MallocSizeOf)]
struct LoadKeyGenerator {
    counter: u64,
}

impl LoadKeyGenerator {
    fn new() -> LoadKeyGenerator {
        LoadKeyGenerator { counter: 0 }
    }
    fn next(&mut self) -> PendingImageId {
        self.counter += 1;
        PendingImageId(self.counter)
    }
}

#[derive(Debug)]
enum LoadResult {
    LoadedRasterImage(RasterImage),
    LoadedVectorImage(VectorImageData),
    FailedToLoadOrDecode,
    /// The image is beyond one of our limits, and why.
    Refused(&'static str),
}

/// Represents an image that is either being loaded
/// by the resource thread, or decoded by a worker thread.
#[derive(MallocSizeOf)]
struct PendingLoad {
    /// The bytes loaded so far. Reset to an empty vector once loading
    /// is complete and the buffer has been transmitted to the decoder.
    bytes: ImageBytes,

    /// Image metadata, if available.
    metadata: Option<ImageMetadata>,

    /// Once loading is complete, the result of the operation.
    result: Option<Result<(), NetworkError>>,

    /// The time when the response finished loading.
    response_end: Option<CrossProcessInstant>,

    /// The listeners that are waiting for this response to complete.
    listeners: Vec<ImageLoadListener>,

    /// The url being loaded. Do not forget that this may be several Mb
    /// if we are loading a data: url.
    url: ServoUrl,

    /// The origin that requested this load.
    load_origin: ImmutableOrigin,

    /// The CORS attribute setting for the requesting
    cors_setting: Option<CorsSettings>,

    /// The CORS status of this image response.
    cors_status: CorsStatus,

    /// The URL of the final response that contains a body.
    final_url: Option<ServoUrl>,

    /// The MIME type from the `Content-type` header of the HTTP response, if any.
    content_type: Option<Mime>,
}

impl PendingLoad {
    fn new(
        url: ServoUrl,
        load_origin: ImmutableOrigin,
        cors_setting: Option<CorsSettings>,
    ) -> PendingLoad {
        PendingLoad {
            bytes: ImageBytes::InProgress(vec![]),
            metadata: None,
            result: None,
            response_end: None,
            listeners: vec![],
            url,
            load_origin,
            final_url: None,
            cors_setting,
            cors_status: CorsStatus::Unsafe,
            content_type: None,
        }
    }

    fn add_listener(&mut self, listener: ImageLoadListener) {
        self.listeners.push(listener);
    }
}

#[derive(Default, MallocSizeOf)]
struct RasterizationTask {
    #[ignore_malloc_size_of = "Fn is difficult to measure"]
    listeners: Vec<(PipelineId, ImageCacheResponseCallback)>,
    result: Option<RasterImage>,
    /// A message for the page's console, if the picture is not drawn. The first listener gets it.
    refusal: Option<String>,
    /// The pixels that count towards [`MAX_INLINE_SVG_PAGE_AREA`], or 0 if this is not for an
    /// inline SVG.
    area: u64,
    /// How many inline SVGs ask for this size, see `ImageCacheStore::inline_svg_sizes`.
    users: u32,
}

/// Used for storing images that do not have a `WebRenderImageKey` yet.
#[derive(Debug, MallocSizeOf)]
enum PendingKey {
    RasterImage((LoadKey, RasterImage)),
    Svg((LoadKey, RasterImage, DeviceIntSize)),
}

/// The state of the `WebRenderImageKey`` cache
#[derive(Debug, Default, MallocSizeOf)]
enum KeyCacheState {
    /// We already requested a batch of keys.
    PendingBatch,
    /// We have some keys in the cache.
    Ready(Vec<WebRenderImageKey>),
    /// Currently filling images from the KeyCache. No new keys will be requested.
    Processing,
    /// We will not process any images anymore because the pipeline is shut down.
    #[default]
    PipelineClosed,
}

impl KeyCacheState {
    fn size(&self) -> usize {
        match self {
            KeyCacheState::PendingBatch |
            KeyCacheState::Processing |
            KeyCacheState::PipelineClosed => 0,
            KeyCacheState::Ready(items) => items.len(),
        }
    }
}

/// As getting new keys takes a round trip over the constellation, we keep a small cache of them.
/// Additionally, this cache will store image resources that do not have a key yet because those
/// are needed to complete the load.
#[derive(Default, MallocSizeOf)]
struct KeyCache {
    /// A cache of `WebRenderImageKey`.
    cache: KeyCacheState,
    /// These images are loaded but have no key assigned to yet.
    images_pending_keys: VecDeque<PendingKey>,
    /// A set of `LoadKey` and image size pairs which have been evicted
    /// but are either being rasterized or are in images_pending_key
    evicted_images: HashSet<(LoadKey, DeviceIntSize)>,
}

impl KeyCache {
    fn new() -> Self {
        KeyCache {
            cache: KeyCacheState::Ready(Vec::new()),
            images_pending_keys: VecDeque::new(),
            evicted_images: HashSet::new(),
        }
    }
}

#[derive(Debug, Default, MallocSizeOf)]
/// A structure that stores if a current SVG element with a PendingImageId and a DeviceIntSize is already being rasterized.
struct SvgRasterizationTaskStore(FxHashSet<(PendingImageId, DeviceIntSize)>);

impl SvgRasterizationTaskStore {
    /// Returns true if it is already being rasterized, otherwise false and sets it.
    fn is_or_set_being_rasterized(
        &mut self,
        pending_image_id: PendingImageId,
        size: DeviceIntSize,
    ) -> bool {
        !self.0.insert((pending_image_id, size))
    }

    /// Removes the task
    fn remove_being_rasterized(&mut self, pending_image_id: PendingImageId, size: DeviceIntSize) {
        self.0.remove(&(pending_image_id, size));
    }
}

/// Tell these listeners that the rasterization they wait for has ended. Only the first one gets the
/// `refusal`, so that the page's console has it once.
fn notify_rasterization_listeners(
    listeners: Vec<(PipelineId, ImageCacheResponseCallback)>,
    image_id: PendingImageId,
    requested_size: DeviceIntSize,
    refusal: &mut Option<String>,
) {
    for (pipeline_id, callback) in listeners {
        callback(ImageCacheResponseMessage::VectorImageRasterizationComplete(
            RasterizationCompleteResponse {
                pipeline_id,
                image_id,
                requested_size,
                refusal: refusal.take(),
            },
        ));
    }
}

/// ## Image cache implementation.
#[derive(MallocSizeOf)]
struct ImageCacheStore {
    /// Images that are loading over network, or decoding.
    pending_loads: AllPendingLoads,

    /// Images that have finished loading (successful or not)
    completed_loads: HashMap<ImageKey, CompletedLoad>,

    /// Vector (e.g. SVG) images that have been sucessfully loaded and parsed
    /// but are yet to be rasterized. Since the same SVG data can be used for
    /// rasterizing at different sizes, we use this hasmap to share the data.
    vector_images: FxHashMap<PendingImageId, VectorImageData>,

    /// Vector images for which rasterization at a particular size has started
    /// or completed. If completed, the `result` member of `RasterizationTask`
    /// contains the rasterized image.
    rasterized_vector_images: FxHashMap<(PendingImageId, DeviceIntSize), RasterizationTask>,

    /// Maps a pending image id to a set of sizes for which that image was requested
    svg_rasterization_task_store: SvgRasterizationTaskStore,

    /// The size at which each inline SVG last asked for each vector image.
    inline_svg_sizes: FxHashMap<(PendingImageId, Uuid), DeviceIntSize>,

    /// Rasterizations for inline SVGs that none of them asks for any more. They stay until
    /// [`MAX_INLINE_SVG_PAGE_AREA`] needs their room.
    stale_inline_svg_rasters: FxHashSet<(PendingImageId, DeviceIntSize)>,

    /// The pixels of all rasterizations for inline SVGs, done or under way.
    inline_svg_area: u64,

    /// [`MAX_INLINE_SVG_PAGE_AREA`], or less in a test.
    max_inline_svg_area: u64,

    /// The vector images that were too much work to draw at some size.
    refused_drawings: FxHashSet<PendingImageId>,

    /// The [`RasterImage`] used for the broken image icon, initialized lazily, only when necessary.
    #[conditional_malloc_size_of]
    broken_image_icon_image: OnceCell<Option<Arc<RasterImage>>>,

    /// Cross-process `Paint` API instance.
    paint_api: CrossProcessPaintApi,

    /// The [`WebView`] of the `Webview` associated with this [`ImageCache`].
    webview_id: WebViewId,

    /// The [`PipelineId`] of the `Pipeline` associated with this [`ImageCache`].
    pipeline_id: PipelineId,

    /// Main struct to handle the cache of `WebRenderImageKey` and
    /// images that do not have a key yet.
    key_cache: KeyCache,

    /// Counts how often the web view was hidden or shown.
    visibility_changes: u64,

    /// Whether the web view has been hidden for long enough that pictures are given back.
    releasing: bool,

    /// The pictures that painting has a stand-in for, by their keys.
    #[ignore_malloc_size_of = "Counted with the completed loads"]
    released: FxHashMap<WebRenderImageKey, Arc<RasterImage>>,

    /// Whether a picture was put back into painting since a screenshot last asked.
    restored_since_screenshot: bool,
}

impl ImageCacheStore {
    #[cfg(feature = "test-util")]
    fn number_of_rasterize_tasks(&self) -> usize {
        self.svg_rasterization_task_store.0.len()
    }

    /// Finishes loading the image by setting the WebRenderImageKey and calling `compete_load` or `complete_load_svg`.
    fn set_key_and_finish_load(&mut self, pending_image: PendingKey, image_key: WebRenderImageKey) {
        match pending_image {
            PendingKey::RasterImage((pending_id, mut raster_image)) => {
                // We can have concurrent sync and async loads for the same image, so if it's
                // not pending anymore we early return since the async result will be ignored in that case.
                if self.pending_loads.get_by_key_mut(&pending_id).is_none() {
                    return;
                }
                set_webrender_image_key(&self.paint_api, &mut raster_image, image_key);
                self.complete_load(pending_id, LoadResult::LoadedRasterImage(raster_image));
            },
            PendingKey::Svg((pending_id, mut raster_image, requested_size)) => {
                // We can have concurrent sync and async loads for the same image, so if it's
                // not pending anymore we early return since the async result will be ignored in that case.
                if !self
                    .rasterized_vector_images
                    .contains_key(&(pending_id, requested_size))
                {
                    return;
                }
                set_webrender_image_key(&self.paint_api, &mut raster_image, image_key);
                self.svg_rasterization_task_store
                    .remove_being_rasterized(pending_id, requested_size);
                self.complete_load_svg(raster_image, pending_id, requested_size);
            },
        }
    }

    /// If a key is available the image will be immediately loaded, otherwise it will load then the next batch of
    /// keys is received. Only call this if the image does not have a `LoadKey` yet.
    fn load_image_with_keycache(&mut self, pending_image: PendingKey) {
        if let PendingKey::Svg((pending_id, ref _raster_image, requested_size)) = pending_image &&
            self.key_cache
                .evicted_images
                .remove(&(pending_id, requested_size))
        {
            self.svg_rasterization_task_store
                .remove_being_rasterized(pending_id, requested_size);
            return;
        }
        match self.key_cache.cache {
            KeyCacheState::PendingBatch | KeyCacheState::Processing => {
                self.key_cache.images_pending_keys.push_back(pending_image);
            },
            KeyCacheState::Ready(ref mut cache) => match cache.pop() {
                Some(image_key) => {
                    self.set_key_and_finish_load(pending_image, image_key);
                },
                None => {
                    self.key_cache.images_pending_keys.push_back(pending_image);
                    self.fetch_more_image_keys();
                },
            },
            KeyCacheState::PipelineClosed => {},
        }
    }

    fn evict_image_from_keycache(
        &mut self,
        image_id: &PendingImageId,
        requested_size: &DeviceIntSize,
    ) {
        self.key_cache
            .evicted_images
            .insert((*image_id, *requested_size));
    }

    fn fetch_more_image_keys(&mut self) {
        self.key_cache.cache = KeyCacheState::PendingBatch;
        self.paint_api.generate_image_key_async(
            self.webview_id,
            self.pipeline_id,
            self.key_cache.images_pending_keys.len(),
        );
    }

    /// Insert received keys into the cache and complete the loading of images.
    fn insert_keys_and_load_images(&mut self, image_keys: Vec<WebRenderImageKey>) {
        match &mut self.key_cache.cache {
            KeyCacheState::Processing => {
                // We can set this now to ready as we have the exclusive write access.
                self.key_cache.cache = KeyCacheState::Ready(image_keys);
                let len = min(
                    self.key_cache.cache.size(),
                    self.key_cache.images_pending_keys.len(),
                );
                let images = self
                    .key_cache
                    .images_pending_keys
                    .drain(0..len)
                    .collect::<Vec<PendingKey>>();
                for key in images {
                    self.load_image_with_keycache(key);
                }
                // It is important to fetch new image keys as we might have missed previous returns.
                if !self.key_cache.images_pending_keys.is_empty() {
                    self.fetch_more_image_keys();
                }
            },
            KeyCacheState::PendingBatch | KeyCacheState::Ready(_) => {
                unreachable!("A batch was received while we didn't request one")
            },
            PipelineClosed => {},
        }
    }

    /// Complete the loading the of the rasterized svg image. This needs the `RasterImage` to
    /// already have a `WebRenderImageKey`.
    fn complete_load_svg(
        &mut self,
        rasterized_image: RasterImage,
        pending_image_id: PendingImageId,
        requested_size: DeviceIntSize,
    ) {
        let Some(task) = self
            .rasterized_vector_images
            .get_mut(&(pending_image_id, requested_size))
        else {
            return;
        };
        task.result = Some(rasterized_image);
        notify_rasterization_listeners(
            std::mem::take(&mut task.listeners),
            pending_image_id,
            requested_size,
            &mut task.refusal,
        );
    }

    /// Keep a message for the page's console: this picture is too much work to draw at this size.
    /// The page gets one for each picture, not one for each size.
    fn refuse_drawing(&mut self, image_id: PendingImageId, requested_size: DeviceIntSize) {
        let task = self
            .rasterized_vector_images
            .get_mut(&(image_id, requested_size));
        let (Some(task), true) = (task, self.refused_drawings.insert(image_id)) else {
            return;
        };
        // The address of an inline SVG holds the whole picture.
        let address: String = self
            .completed_loads
            .iter()
            .find(|(_, load)| load.id == image_id)
            .map(|((url, ..), _)| url.as_str().chars().take(200).collect())
            .unwrap_or_default();
        let message = format!(
            "The SVG picture {address} is not shown at {} x {} pixels: it is too much work to draw.",
            requested_size.width, requested_size.height
        );
        warn!("{message}");
        task.refusal = Some(message);
    }

    /// The rest of complete load. This requires that images have a valid `WebRenderImageKey`.
    fn complete_load(&mut self, key: LoadKey, load_result: LoadResult) {
        debug!("Completed decoding for {:?}", load_result);
        let pending_load = match self.pending_loads.remove(&key) {
            Some(load) => load,
            None => return,
        };
        let url = pending_load.final_url;
        let refusal = match load_result {
            LoadResult::Refused(reason) => {
                // The address of an inline SVG holds the whole picture.
                let address: String = pending_load.url.as_str().chars().take(200).collect();
                let message = format!("The SVG picture {address} is not shown: {reason}.");
                warn!("{message}");
                Some(message)
            },
            _ => None,
        };
        let image_response = match load_result {
            LoadResult::LoadedRasterImage(mut raster_image) => {
                assert!(raster_image.id.is_some());
                raster_image.load_time = pending_load.response_end;
                ImageResponse::Loaded(Image::Raster(Arc::new(raster_image)), url.unwrap())
            },
            LoadResult::LoadedVectorImage(vector_image) => {
                self.vector_images.insert(key, vector_image.clone());
                let content = vector_image.content.map(Box::new);
                let natural_dimensions = vector_image.svg_tree.size().to_int_size();
                let metadata = ImageMetadata {
                    width: natural_dimensions.width(),
                    height: natural_dimensions.height(),
                };

                let vector_image = VectorImage {
                    id: key,
                    svg_id: None,
                    metadata,
                    natural_size: vector_image.natural_size,
                    cors_status: vector_image.cors_status,
                    load_time: pending_load.response_end,
                    content,
                };
                ImageResponse::Loaded(Image::Vector(vector_image), url.unwrap())
            },
            LoadResult::FailedToLoadOrDecode | LoadResult::Refused(_) => {
                ImageResponse::FailedToLoadOrDecode
            },
        };

        let completed_load = CompletedLoad::new(image_response.clone(), key);
        self.completed_loads.insert(
            (
                pending_load.url,
                pending_load.load_origin,
                pending_load.cors_setting,
            ),
            completed_load,
        );

        for listener in pending_load.listeners {
            listener.respond_with_refusal(image_response.clone(), refusal.clone());
        }

        // A picture that arrives after the others were given back goes the same way.
        if self.releasing &&
            let ImageResponse::Loaded(Image::Raster(image), _) = image_response &&
            image.can_give_back_pixels()
        {
            let preview = image.preview_descriptor_and_data();
            self.release_picture(image, preview);
        }
    }

    /// Show `preview` in the place of `image`, and drop the decoded pixels.
    fn release_picture(
        &mut self,
        image: Arc<RasterImage>,
        preview: (ImageDescriptor, GenericSharedMemory),
    ) {
        let Some(key) = image.id else {
            return;
        };
        image.pixels.give_back();
        if let Entry::Vacant(entry) = self.released.entry(key) {
            let (descriptor, data) = preview;
            // The same key: whatever shows the picture goes on to show it.
            self.paint_api
                .update_image(key, descriptor, SerializableImageData::Raw(data), None);
            entry.insert(image);
        }
    }

    /// Put the picture of `key` back into painting, if it has a stand-in there and is shown.
    fn restore_picture(&mut self, key: WebRenderImageKey) {
        if self.releasing {
            return;
        }
        let Some(image) = self.released.remove(&key) else {
            return;
        };
        let (descriptor, data, _) = image.webrender_image_descriptor_and_data_for_frame(0);
        self.paint_api
            .update_image(key, descriptor, SerializableImageData::Raw(data), None);
        // Nothing else asks for a frame on a page that does not change.
        self.paint_api.generate_frame(vec![self.webview_id.into()]);
        self.restored_since_screenshot = true;
    }

    fn remove_rasterized_vector_image(
        &mut self,
        image_id: &PendingImageId,
        device_size: &DeviceIntSize,
    ) {
        if let Some(entry) = self
            .rasterized_vector_images
            .remove(&(*image_id, *device_size))
        {
            self.forget_inline_svg_raster((*image_id, *device_size), &entry);
            if let Some(result) = entry.result {
                if let Some(image_id) = result.id {
                    self.paint_api.update_images(
                        self.webview_id.into(),
                        vec![ImageUpdate::DeleteImage(image_id)].into(),
                    );
                }
            } else {
                // If there is no corresponding rasterized_vector_image result,
                // then the vector image is either being rasterized or is in
                // self.store.key_cache.pending_image_keys. Either way, we need to notify the
                // KeyCache that it was evicted.
                self.evict_image_from_keycache(image_id, device_size);
                // Nothing will come of this rasterization any more. Whoever waits for it would wait
                // forever, and hold up screenshots and its own next picture.
                notify_rasterization_listeners(entry.listeners, *image_id, *device_size, &mut None);
            }
        } else {
            // If there is no corresponding rasterized_vector_image result,
            // then the vector image is either being rasterized or is in
            // self.store.key_cache.pending_image_keys. Either way, we need to notify the
            // KeyCache that it was evicted.
            self.evict_image_from_keycache(image_id, device_size);
        }
    }

    /// Take a removed rasterization out of the count of the inline SVG pictures.
    fn forget_inline_svg_raster(
        &mut self,
        key: (PendingImageId, DeviceIntSize),
        task: &RasterizationTask,
    ) {
        self.inline_svg_area -= task.area;
        self.stale_inline_svg_rasters.remove(&key);
    }

    /// The inline SVG `svg_id` does not ask for this image at its last size any more.
    fn release_inline_svg_size(&mut self, image_id: PendingImageId, svg_id: Uuid) {
        let Some(size) = self.inline_svg_sizes.remove(&(image_id, svg_id)) else {
            return;
        };
        let Some(task) = self.rasterized_vector_images.get_mut(&(image_id, size)) else {
            return;
        };
        // A task that was dropped after a panic and made anew has not counted this one.
        task.users = task.users.saturating_sub(1);
        if task.users == 0 && task.area > 0 {
            self.stale_inline_svg_rasters.insert((image_id, size));
        }
    }

    /// Whether the inline SVG pictures of the page may get `area` more pixels. Drops what none of
    /// them asks for any more, if that makes room.
    fn make_room_for_inline_svg(&mut self, area: u64) -> bool {
        while self.inline_svg_area + area > self.max_inline_svg_area {
            // One that is under way is left to arrive.
            let Some((image_id, size)) = self
                .stale_inline_svg_rasters
                .iter()
                .find(|key| {
                    self.rasterized_vector_images
                        .get(key)
                        .is_some_and(|task| task.result.is_some())
                })
                .copied()
            else {
                return false;
            };
            self.remove_rasterized_vector_image(&image_id, &size);
        }
        true
    }

    /// Return a completed image if it exists, or None if there is no complete load
    /// or the complete load is not fully decoded or is unavailable.
    fn get_completed_image_if_available(
        &self,
        url: ServoUrl,
        origin: ImmutableOrigin,
        cors_setting: Option<CorsSettings>,
    ) -> Option<Result<(Image, ServoUrl), ()>> {
        self.completed_loads
            .get(&(url, origin, cors_setting))
            .map(|completed_load| match &completed_load.image_response {
                ImageResponse::Loaded(image, url) => Ok((image.clone(), url.clone())),
                ImageResponse::FailedToLoadOrDecode | ImageResponse::MetadataLoaded(_) => Err(()),
            })
    }

    /// Handle a message from one of the decoder worker threads or from a sync
    /// decoding operation.
    fn handle_decoder(&mut self, msg: DecoderMsg) {
        let image = match msg.image {
            Err(None) => LoadResult::FailedToLoadOrDecode,
            Err(Some(reason)) => LoadResult::Refused(reason),
            Ok(RasterOrVectorImage::Raster(raster_image)) => {
                self.load_image_with_keycache(PendingKey::RasterImage((msg.key, raster_image)));
                return;
            },
            Ok(RasterOrVectorImage::Vector(vector_image_data)) => {
                LoadResult::LoadedVectorImage(vector_image_data)
            },
        };
        self.complete_load(msg.key, image);
    }
}

pub struct ImageCacheFactoryImpl {
    /// The data to use for the broken image icon used when images cannot load.
    broken_image_icon_data: Arc<ResourceBytes>,
    /// Thread pool for image decoding
    thread_pool: Arc<ThreadPool>,
    /// The image codec to use for image caches created with this factory.
    image_decoder: Arc<dyn ImageCodec>,
}

impl ImageCacheFactoryImpl {
    pub fn new(image_decoder: Arc<dyn ImageCodec>, broken_image_icon_data: ResourceBytes) -> Self {
        debug!("Creating new ImageCacheFactoryImpl");

        Self {
            broken_image_icon_data: Arc::new(broken_image_icon_data),
            thread_pool: ThreadPool::global(),
            image_decoder,
        }
    }

    pub fn codec(&self) -> Arc<dyn ImageCodec> {
        self.image_decoder.clone()
    }
}

impl ImageCacheFactory for ImageCacheFactoryImpl {
    fn create(
        &self,
        webview_id: WebViewId,
        pipeline_id: PipelineId,
        paint_api: &CrossProcessPaintApi,
        font_resolver: Arc<dyn FontResolver>,
    ) -> Arc<dyn ImageCache> {
        let opt = usvg::Options {
            max_depth: MAX_SVG_DEPTH,
            ..usvg::Options::default()
        };

        Arc::new(ImageCacheImpl {
            store: Arc::new(Mutex::new(ImageCacheStore {
                pending_loads: AllPendingLoads::new(),
                completed_loads: HashMap::new(),
                vector_images: FxHashMap::default(),
                rasterized_vector_images: FxHashMap::default(),
                inline_svg_sizes: Default::default(),
                stale_inline_svg_rasters: Default::default(),
                inline_svg_area: 0,
                max_inline_svg_area: MAX_INLINE_SVG_PAGE_AREA,
                broken_image_icon_image: OnceCell::new(),
                paint_api: paint_api.clone(),
                pipeline_id,
                webview_id,
                key_cache: KeyCache::new(),
                visibility_changes: 0,
                releasing: false,
                released: FxHashMap::default(),
                restored_since_screenshot: false,
                svg_rasterization_task_store: SvgRasterizationTaskStore::default(),
                refused_drawings: FxHashSet::default(),
            })),
            inline_svg_users: Arc::new(Mutex::new(FxHashMap::default())),
            broken_image_icon_data: self.broken_image_icon_data.clone(),
            thread_pool: self.thread_pool.clone(),
            usvg_options: Arc::new(opt),
            usvg_font_resolver: font_resolver,
            image_codec: self.image_decoder.clone(),
        })
    }
}

pub struct ImageCacheImpl {
    /// Per-[`ImageCache`] data.
    store: Arc<Mutex<ImageCacheStore>>,
    /// For the picture of an inline SVG, the ids of all the `SVGSVGElement`s that show it.
    inline_svg_users: Arc<Mutex<FxHashMap<PendingImageId, FxHashSet<Uuid>>>>,
    /// The data to use for the broken image icon used when images cannot load.
    broken_image_icon_data: Arc<ResourceBytes>,
    /// Thread pool for image decoding. This is shared with other [`ImageCache`]s in the
    /// same process.
    thread_pool: Arc<ThreadPool>,
    /// The options for usvg. Contains a fontdb::Database and fontresolver.
    usvg_options: Arc<usvg::Options>,
    /// A font resolve used for resolving fonts when rasterizing SVGs.
    ///
    /// This is only used inside `usvg::Options` but is here so we can measure it.
    usvg_font_resolver: Arc<dyn FontResolver>,
    /// The [`ImageCodec`] instance we will use to decode and encode images.
    image_codec: Arc<dyn ImageCodec>,
}

impl ImageCache for ImageCacheImpl {
    fn memory_reports(&self, prefix: &str, ops: &mut MallocSizeOfOps) -> Vec<Report> {
        let store_size = self.store.lock().size_of(ops);
        let fontdb_size = self.usvg_options.conditional_size_of(ops);
        let broken_image_size = self.broken_image_icon_data.conditional_size_of(ops);
        let svg_id_map = self.inline_svg_users.conditional_size_of(ops);
        let svg_font_resolver = self.usvg_font_resolver.size_of(ops);
        vec![
            Report {
                path: path![prefix, "image-cache", "cache"],
                kind: ReportKind::ExplicitSystemHeapSize,
                size: store_size,
            },
            Report {
                path: path![prefix, "image-cache", "svg_id_map"],
                kind: ReportKind::ExplicitSystemHeapSize,
                size: svg_id_map,
            },
            Report {
                path: path![prefix, "image-cache", "broken_image_icon"],
                kind: ReportKind::ExplicitSystemHeapSize,
                size: broken_image_size,
            },
            Report {
                path: path![prefix, "image-cache", "svg_font_resolver"],
                kind: ReportKind::ExplicitSystemHeapSize,
                size: svg_font_resolver,
            },
            Report {
                path: path![prefix, "image-cache", "usvg_options"],
                kind: ReportKind::ExplicitSystemHeapSize,
                size: fontdb_size,
            },
        ]
    }

    #[cfg(feature = "test-util")]
    fn set_max_inline_svg_area(&self, area: u64) {
        self.store.lock().max_inline_svg_area = area;
    }

    #[cfg(feature = "test-util")]
    fn number_of_rasterize_tasks(&self) -> usize {
        self.store.lock().number_of_rasterize_tasks()
    }

    #[cfg(feature = "test-util")]
    fn number_of_images_waiting_for_keys(&self) -> usize {
        self.store.lock().key_cache.images_pending_keys.len()
    }

    fn get_image_key(&self) -> Option<WebRenderImageKey> {
        let mut store = self.store.lock();
        if let KeyCacheState::Ready(ref mut cache) = store.key_cache.cache {
            if let Some(image_key) = cache.pop() {
                return Some(image_key);
            }

            store.fetch_more_image_keys();
        }

        store
            .paint_api
            .generate_image_key_blocking(store.webview_id)
    }

    fn get_image(
        &self,
        url: ServoUrl,
        origin: ImmutableOrigin,
        cors_setting: Option<CorsSettings>,
    ) -> Option<Image> {
        let store = self.store.lock();
        let result = store.get_completed_image_if_available(url, origin, cors_setting);
        match result {
            Some(Ok((img, _))) => Some(img),
            _ => None,
        }
    }

    fn get_cached_image_status(
        &self,
        url: ServoUrl,
        origin: &ImmutableOrigin,
        cors_setting: Option<CorsSettings>,
    ) -> ImageCacheResult {
        let mut store = self.store.lock();
        if let Some(result) =
            store.get_completed_image_if_available(url.clone(), origin.clone(), cors_setting)
        {
            match result {
                Ok((image, image_url)) => {
                    debug!("{} is available", url);
                    return ImageCacheResult::Available(ImageOrMetadataAvailable::ImageAvailable {
                        image,
                        url: image_url,
                    });
                },
                Err(()) => {
                    debug!("{} is not available", url);
                    return ImageCacheResult::FailedToLoadOrDecode;
                },
            }
        }

        let result = store
            .pending_loads
            .get_cached(url.clone(), origin, cors_setting);
        match result {
            CacheResult::Hit(key, pl) => match (&pl.result, &pl.metadata) {
                (&Some(Ok(_)), _) => ImageCacheResult::Pending(key),
                (&None, Some(meta)) => {
                    debug!("Metadata available for {} ({:?})", url, key);
                    ImageCacheResult::Available(ImageOrMetadataAvailable::MetadataAvailable(
                        *meta, key,
                    ))
                },
                (&Some(Err(_)), _) | (&None, &None) => {
                    debug!("{} ({:?}) is still pending", url, key);
                    ImageCacheResult::Pending(key)
                },
            },
            CacheResult::Miss(Some((key, _pl))) => {
                debug!("Should be requesting {} ({:?})", url, key);
                ImageCacheResult::ReadyForRequest(key)
            },
            CacheResult::Miss(None) => {
                debug!("Couldn't find an entry for {}", url);
                ImageCacheResult::FailedToLoadOrDecode
            },
        }
    }

    fn add_rasterization_complete_listener(
        &self,
        pipeline_id: PipelineId,
        image_id: PendingImageId,
        requested_size: DeviceIntSize,
        callback: ImageCacheResponseCallback,
    ) {
        let refusal = {
            let mut store = self.store.lock();
            let key = (image_id, requested_size);
            // Nothing will come of an image or a task that is unknown, for example because the
            // rasterization has failed. Whoever asks is told so at once, and does not wait.
            if !store.vector_images.contains_key(&image_id) {
                warn!("Unknown image requested for rasterization for key {key:?}");
                None
            } else if let Some(task) = store.rasterized_vector_images.get_mut(&key) {
                // If `result` is `None`, the task is still pending.
                if task.result.is_none() {
                    task.listeners.push((pipeline_id, callback));
                    return;
                }
                task.refusal.take()
            } else {
                warn!("Image rasterization task not found in the cache for key {key:?}");
                None
            }
        };

        callback(ImageCacheResponseMessage::VectorImageRasterizationComplete(
            RasterizationCompleteResponse {
                pipeline_id,
                image_id,
                requested_size,
                refusal,
            },
        ));
    }

    fn rasterize_vector_image(
        &self,
        image_id: PendingImageId,
        requested_size: DeviceIntSize,
        svg_id: Option<Uuid>,
    ) -> RasterizationResult {
        let mut store = self.store.lock();
        let Some(vector_image) = store.vector_images.get(&image_id).cloned() else {
            warn!("Unknown image id {image_id:?} requested for rasterization");
            return RasterizationResult::InvalidSvgParameters;
        };

        if let Some(svg_id) = svg_id {
            self.inline_svg_users
                .lock()
                .entry(image_id)
                .or_default()
                .insert(svg_id);
        }

        // A part of an inline SVG is only rasterized where it has something.
        let region = svg_id
            .and(vector_image.content)
            .map(|content| content_region(content, requested_size).1);

        let natural_size = vector_image.svg_tree.size().to_int_size();
        let natural_tinyskia_size = {
            let width = natural_size.width().min(MAX_SVG_PIXMAP_DIMENSION);
            let height = natural_size.height().min(MAX_SVG_PIXMAP_DIMENSION);
            tiny_skia::IntSize::from_wh(width, height)
        };
        let tinyskia_requested_size = {
            let width = requested_size
                .width
                .try_into()
                .unwrap_or(0)
                .min(MAX_SVG_PIXMAP_DIMENSION);
            let height = requested_size
                .height
                .try_into()
                .unwrap_or(0)
                .min(MAX_SVG_PIXMAP_DIMENSION);
            tiny_skia::IntSize::from_wh(width, height).or(natural_tinyskia_size)
        };
        let Some(tinyskia_requested_size) = tinyskia_requested_size else {
            debug!(
                "Asked for requested size {:?} which has zero size, and natural size {:?} has zero dimension. Not returning image",
                requested_size, natural_size
            );
            return RasterizationResult::InvalidSvgParameters;
        };

        if natural_tinyskia_size.is_none() {
            debug!("SVG natural size has zero dimension. Not returning image");
            return RasterizationResult::InvalidSvgParameters;
        }
        if region.is_some_and(|region| region.is_empty()) {
            return RasterizationResult::InvalidSvgParameters;
        }

        let key = (image_id, requested_size);
        if let Some(svg_id) = svg_id &&
            store.inline_svg_sizes.get(&(image_id, svg_id)) != Some(&requested_size)
        {
            store.release_inline_svg_size(image_id, svg_id);
        }
        if !store.rasterized_vector_images.contains_key(&key) {
            let mut area = 0;
            if svg_id.is_some() {
                let (width, height) = region.map_or_else(
                    || tinyskia_requested_size.dimensions(),
                    |region| (region.width() as u32, region.height() as u32),
                );
                area = u64::from(width) * u64::from(height);
                if !store.make_room_for_inline_svg(area) {
                    debug!("The inline SVG pictures of the page are too large for one more");
                    return RasterizationResult::InvalidSvgParameters;
                }
                store.inline_svg_area += area;
            }
            store.rasterized_vector_images.insert(
                key,
                RasterizationTask {
                    area,
                    ..Default::default()
                },
            );
        }
        let store_ref = &mut *store;
        let entry = store_ref
            .rasterized_vector_images
            .get_mut(&key)
            .expect("Inserted above");
        if let Some(svg_id) = svg_id &&
            store_ref
                .inline_svg_sizes
                .insert((image_id, svg_id), requested_size)
                .is_none()
        {
            entry.users += 1;
            store_ref.stale_inline_svg_rasters.remove(&key);
        }
        // This early return relies on the fact that the result of image rasterization cannot
        // ever be `None`. If that were the case we would need to check whether the entry
        // in the `HashMap` was `Occupied` or not.
        if let Some(result) = entry.result.as_ref() {
            return RasterizationResult::Image(result.clone());
        }

        if store
            .svg_rasterization_task_store
            .is_or_set_being_rasterized(image_id, requested_size)
        {
            return RasterizationResult::PendingRasterization;
        }

        let store = self.store.clone();
        self.thread_pool.spawn(move || {
            let transform = tiny_skia::Transform::from_scale(
                tinyskia_requested_size.width() as f32 / natural_size.width() as f32,
                tinyskia_requested_size.height() as f32 / natural_size.height() as f32,
            );
            let transform = region.map_or(transform, |region| {
                transform.post_translate(-region.min.x as f32, -region.min.y as f32)
            });

            // Some SVG documents, primarily ones created by fuzzers, can cause resvg to fail
            // assertions and panic. We catch any panics in `resvg::render` here so that we don't
            // crash the whole engine for such cases. In case of a panic, the completion listeners
            // are called all the same, and find that there is no image.
            //
            // `catch_decoder_panic` also tells servoshell's custom panic hook not to end the
            // process, as it would when run in hard_fail mode.
            //
            // Catching should be safe here since we will remove the `vector_image`
            // from `store.vector_images` and won't use it again. This assumes `resvg::render`
            // doesn't use internal global state that could become invalid after the panic.
            let resvg_result = catch_decoder_panic(|| {
                #[cfg(feature = "test-util")]
                assert_ne!(requested_size, SIZE_THAT_PANICS, "wanted by a test");

                let (mut width, mut height) = region.map_or_else(
                    || tinyskia_requested_size.dimensions(),
                    |region| (region.width() as u32, region.height() as u32),
                );
                let is_refused = svg_drawing_work(
                    &vector_image.svg_tree,
                    transform,
                    width,
                    height,
                    MAX_SVG_DRAWING,
                )
                .is_err();
                if is_refused {
                    // One transparent pixel takes the place of the picture.
                    (width, height) = (1, 1);
                }
                let mut pixmap = tiny_skia::Pixmap::new(width, height).unwrap();
                if !is_refused {
                    resvg::render(&vector_image.svg_tree, transform, &mut pixmap.as_mut());
                }

                let bytes = pixmap.take();
                let frame = ImageFrame {
                    delay: None,
                    byte_range: 0..bytes.len(),
                    width,
                    height,
                };

                let image = RasterImage {
                    metadata: ImageMetadata { width, height },
                    format: PixelFormat::RGBA8,
                    frames: vec![frame],
                    pixels: PixelData::new(bytes),
                    id: None,
                    cors_status: vector_image.cors_status,
                    load_time: None,
                    is_opaque: false,
                    loop_count: None,
                };
                (image, is_refused)
            });

            match resvg_result {
                Some((rasterized_image, is_refused)) => {
                    let mut store = store.lock();
                    if is_refused {
                        store.refuse_drawing(image_id, requested_size);
                    }
                    store.load_image_with_keycache(PendingKey::Svg((
                        image_id,
                        rasterized_image,
                        requested_size,
                    )));
                },
                None => {
                    warn!("resvg panicked while rasterizing SVG image {image_id:?} at {requested_size:?}");
                    let mut store = store.lock();
                    // Clean up data for this rasterization request.
                    store
                        .svg_rasterization_task_store
                        .remove_being_rasterized(image_id, requested_size);
                    let task = store
                        .rasterized_vector_images
                        .remove(&(image_id, requested_size));
                    if let Some(task) = &task {
                        store.forget_inline_svg_raster((image_id, requested_size), task);
                    }

                    // Remove the `image_id` from `vector_images` so the check at the top of this
                    // method will fail for subsequent calls and won't trigger rasterization
                    // again. Note, however, this means subsequent rasterization requests for
                    // a different `requested_size` will also fail, but the panics in resvg so far
                    // seem indepenent of the size, so this should be good enough.
                    store.vector_images.remove(&image_id);
                    drop(store);

                    // Whoever waits for this rasterization would wait forever.
                    if let Some(task) = task {
                        notify_rasterization_listeners(
                            task.listeners,
                            image_id,
                            requested_size,
                            &mut None,
                        );
                    }
                },
            }
        });
        RasterizationResult::PendingRasterization
    }

    /// Add a new listener for the given pending image id. If the image is already present,
    /// the responder will still receive the expected response.
    fn add_listener(&self, listener: ImageLoadListener) {
        let mut store = self.store.lock();
        self.add_listener_with_store(&mut store, listener);
    }

    fn evict_inline_svg_picture(
        &self,
        url: &ServoUrl,
        origin: &ImmutableOrigin,
        svg_id: &Uuid,
    ) -> bool {
        let mut store = self.store.lock();
        let key = (url.clone(), origin.clone(), None);
        let Some(image_id) = store.completed_loads.get(&key).map(|load| load.id) else {
            return false;
        };

        let mut inline_svg_users = self.inline_svg_users.lock();
        if let Some(users) = inline_svg_users.get_mut(&image_id) {
            users.remove(svg_id);
            store.release_inline_svg_size(image_id, *svg_id);
            if !users.is_empty() {
                return false;
            }
            inline_svg_users.remove(&image_id);
        }

        store.completed_loads.remove(&key);
        store.vector_images.remove(&image_id);
        store.refused_drawings.remove(&image_id);
        let images_to_remove = store
            .rasterized_vector_images
            .keys()
            .filter(|(id, _size)| *id == image_id)
            .cloned()
            .collect::<Vec<_>>();
        for (id, requested_size) in images_to_remove {
            store.remove_rasterized_vector_image(&id, &requested_size);
        }
        true
    }

    /// Inform the image cache about a response for a pending request.
    fn notify_pending_response(&self, id: PendingImageId, action: FetchResponseMsg) {
        match (action, id) {
            (FetchResponseMsg::ProcessRequestBody(..), _) |
            (FetchResponseMsg::ProcessCspViolations(..), _) => (),
            (FetchResponseMsg::ProcessResponse(_, response), _) => {
                debug!("Received {:?} for {:?}", response.as_ref().map(|_| ()), id);
                let mut store = self.store.lock();
                if let Some(pending_load) = store.pending_loads.get_by_key_mut(&id) {
                    let (cors_status, metadata): (_, Option<Metadata>) = match response {
                        Ok(fetch_metadata) => {
                            (fetch_metadata.cors_status(), Some(fetch_metadata.into()))
                        },
                        Err(_) => (CorsStatus::Unsafe, None),
                    };
                    let (final_url, content_type) = metadata.map_or((None, None), |metadata| {
                        (
                            Some(metadata.final_url),
                            metadata
                                .content_type
                                .map(|content_type| content_type.into_inner().into()),
                        )
                    });
                    pending_load.final_url = final_url;
                    pending_load.content_type = content_type;
                    pending_load.cors_status = cors_status;
                } else {
                    debug!("Pending load for id {:?} already evicted from cache", id);
                }
            },
            (FetchResponseMsg::ProcessResponseChunk(_, data), _) => {
                debug!("Got some data for {:?}", id);
                let mut store = self.store.lock();
                if let Some(pending_load) = store.pending_loads.get_by_key_mut(&id) {
                    pending_load.bytes.extend_from_slice(&data);

                    // jmr0 TODO: possibly move to another task?
                    if pending_load.metadata.is_none() {
                        let mut reader = std::io::Cursor::new(pending_load.bytes.as_slice());
                        if let Ok(info) = imsz_from_reader(&mut reader) {
                            let img_metadata = ImageMetadata {
                                width: info.width as u32,
                                height: info.height as u32,
                            };
                            for listener in &pending_load.listeners {
                                listener.respond(ImageResponse::MetadataLoaded(img_metadata));
                            }
                            pending_load.metadata = Some(img_metadata);
                        }
                    }
                } else {
                    debug!("Pending load for id {:?} already evicted from cache", id);
                }
            },
            (FetchResponseMsg::ProcessResponseEOF(_, result, timing), key) => {
                debug!("Received EOF for {:?}", key);
                match result {
                    Ok(_) => {
                        let (bytes, cors_status, content_type) = {
                            let mut store = self.store.lock();
                            if let Some(pending_load) = store.pending_loads.get_by_key_mut(&id) {
                                pending_load.result = Some(Ok(()));
                                pending_load.response_end = Some(
                                    timing.response_end.unwrap_or_else(CrossProcessInstant::now),
                                );
                                debug!("Async decoding {} ({:?})", pending_load.url, key);
                                (
                                    pending_load.bytes.mark_complete(),
                                    pending_load.cors_status,
                                    pending_load.content_type.clone(),
                                )
                            } else {
                                debug!("Pending load for id {:?} already evicted from cache", id);
                                return;
                            }
                        };

                        let local_store = self.store.clone();
                        let usvg_options = self.usvg_options.clone();
                        let image_decoder = self.image_codec.clone();
                        let font_resolver = self.usvg_font_resolver.clone();
                        self.thread_pool.spawn(move || {
                            let msg = decode_bytes_sync(
                                image_decoder.as_ref(),
                                key,
                                &bytes,
                                cors_status,
                                content_type,
                                usvg_options,
                                font_resolver,
                            );
                            if let Ok(RasterOrVectorImage::Raster(image)) = &msg.image {
                                image.pixels.keep_source(bytes, image_decoder);
                            }
                            local_store.lock().handle_decoder(msg);
                        });
                    },
                    Err(error) => {
                        debug!("Processing error for {key:?}: {error:?}");
                        let mut store = self.store.lock();
                        store.complete_load(id, LoadResult::FailedToLoadOrDecode)
                    },
                }
            },
            (FetchResponseMsg::ProcessContentLength(_response_id, size), _key) => {
                let mut store = self.store.lock();
                if let Some(pending_load) = store.pending_loads.get_by_key_mut(&id) {
                    pending_load.bytes.set_capacity(size);
                }
            },
            (FetchResponseMsg::Accepted(..), _) => {},
        }
    }

    /// This method does not block
    fn dispatch_fill_key_cache_with_batch_of_keys(&self, image_keys: Vec<WebRenderImageKey>) {
        // This is safe to do because of the following reason.
        // The only way this can be in a unwelcome state is the following chain of events
        // dispatch_fill_key -> get_image_key -> fetch_image_keys -> insert_keys_and_load_images.
        // However, we ignore all calls for this when the state is set to processing. Returning
        // the state to anything else enforces that we have the exclusive write access to the KeyCache.
        self.store.lock().key_cache.cache = KeyCacheState::Processing;

        let store = self.store.clone();
        self.thread_pool.spawn(move || {
            store.lock().insert_keys_and_load_images(image_keys);
        });
    }

    fn clear(&self) {
        self.store.lock().clear();
        *self.inline_svg_users.lock() = Default::default();
    }

    fn set_hidden(&self, hidden: bool) -> u64 {
        let mut store = self.store.lock();
        store.visibility_changes += 1;
        if !hidden {
            store.releasing = false;
            // Each on its own, so that a large picture does not hold up the others.
            for (&key, image) in &store.released {
                let image = image.clone();
                let store = self.store.clone();
                self.thread_pool.spawn(move || {
                    // Decode without the lock. Until it is taken, painting shows the stand-in.
                    image.pixels.load();
                    let mut store = store.lock();
                    store.restore_picture(key);
                    // Hidden for long again in the meantime.
                    if store.releasing {
                        image.pixels.give_back();
                    }
                });
            }
        }
        store.visibility_changes
    }

    fn release_pictures(&self, hidden_since: u64) {
        let store = self.store.clone();
        self.thread_pool.spawn(move || {
            let images: Vec<Arc<RasterImage>> = {
                let mut store = store.lock();
                if store.visibility_changes != hidden_since {
                    return;
                }
                store.releasing = true;
                store
                    .completed_loads
                    .values()
                    .filter_map(|load| match &load.image_response {
                        ImageResponse::Loaded(Image::Raster(image), _)
                            if image.can_give_back_pixels() =>
                        {
                            Some(image.clone())
                        },
                        _ => None,
                    })
                    .collect()
            };
            for image in images {
                let preview = image.preview_descriptor_and_data();
                let mut store = store.lock();
                if store.visibility_changes != hidden_since {
                    return;
                }
                store.release_picture(image, preview);
            }
        });
    }

    fn restore_pictures_now(&self) -> bool {
        let mut store = self.store.lock();
        let keys: Vec<_> = store.released.keys().copied().collect();
        for key in keys {
            store.restore_picture(key);
        }
        std::mem::take(&mut store.restored_since_screenshot)
    }

    #[cfg(feature = "test-util")]
    fn number_of_released_pictures(&self) -> usize {
        self.store.lock().released.len()
    }

    fn get_broken_image_icon(&self) -> Option<Arc<RasterImage>> {
        let store = self.store.lock();
        store
            .broken_image_icon_image
            .get_or_init(|| {
                let mut image = load_from_memory(
                    self.image_codec.as_ref(),
                    self.broken_image_icon_data.as_ref().as_ref(),
                    CorsStatus::Unsafe,
                )
                .or_else(|| {
                    load_from_memory(
                        self.image_codec.as_ref(),
                        FALLBACK_RIPPY,
                        CorsStatus::Unsafe,
                    )
                })?;
                let image_key = store
                    .paint_api
                    .generate_image_key_blocking(store.webview_id)
                    .expect("Could not generate image key for broken image icon");
                set_webrender_image_key(&store.paint_api, &mut image, image_key);
                Some(Arc::new(image))
            })
            .clone()
    }

    fn decode_image(&self, buffer: &[u8]) -> Option<DecodedRasterImage> {
        if buffer.is_empty() {
            return None;
        }
        self.image_codec.decode_image(buffer)
    }

    fn codec(&self) -> Arc<dyn ImageCodec> {
        self.image_codec.clone()
    }
}

impl ImageCacheStore {
    /// Clear the image cache.
    // Webrender currently does not care about keys that are loaded but do not have an image attached to it.
    fn clear(&mut self) {
        let deletions: smallvec::SmallVec<_> = self
            .completed_loads
            .values()
            .filter_map(|load| match &load.image_response {
                ImageResponse::Loaded(Image::Raster(image), _) => {
                    image.id.map(ImageUpdate::DeleteImage)
                },
                _ => None,
            })
            .chain(
                self.rasterized_vector_images
                    .values()
                    .filter_map(|task| task.result.as_ref()?.id.map(ImageUpdate::DeleteImage)),
            )
            .chain(
                self.broken_image_icon_image
                    .get()
                    .and_then(|icon| icon.as_ref())
                    .and_then(|icon| icon.id)
                    .map(ImageUpdate::DeleteImage),
            )
            .collect();
        if !deletions.is_empty() {
            self.paint_api
                .update_images(self.webview_id.into(), deletions);
        }
        // Clear these fields, since `clear()` will be called multiple times,
        // explicitly on pipeline close, and again on Drop (as a safeguard,
        // since we could forget to explicitly clear).
        self.completed_loads = Default::default();
        self.vector_images = Default::default();
        self.rasterized_vector_images = Default::default();
        self.svg_rasterization_task_store = Default::default();
        self.inline_svg_sizes = Default::default();
        self.stale_inline_svg_rasters = Default::default();
        self.inline_svg_area = 0;
        self.refused_drawings = Default::default();
        self.pending_loads = Default::default();
        self.key_cache = Default::default();
        // Deleted above with the others.
        self.released = Default::default();

        let _ = self.broken_image_icon_image.take();
    }
}

impl Drop for ImageCacheStore {
    fn drop(&mut self) {
        self.clear();
    }
}

impl ImageCacheImpl {
    /// Require self.store.lock() before calling.
    fn add_listener_with_store(&self, store: &mut ImageCacheStore, listener: ImageLoadListener) {
        let id = listener.id;
        if let Some(load) = store.pending_loads.get_by_key_mut(&id) {
            if let Some(ref metadata) = load.metadata {
                listener.respond(ImageResponse::MetadataLoaded(*metadata));
            }
            load.add_listener(listener);
            return;
        }
        if let Some(load) = store.completed_loads.values().find(|l| l.id == id) {
            listener.respond(load.image_response.clone());
            return;
        }
        warn!("Couldn't find cached entry for listener {:?}", id);
    }
}
