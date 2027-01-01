/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use embedder_traits::resources::ResourceBytes;
use flate2::Compression;
use flate2::write::GzEncoder;
use malloc_size_of_derive::MallocSizeOf;
use net::image_cache::{ImageCacheFactoryImpl, SIZE_THAT_PANICS};
use net_traits::image_cache::{
    FontResolver, ImageCache, ImageCacheFactory, ImageCacheResponseMessage, ImageCacheResult,
    ImageLoadListener, ImageOrMetadataAvailable, ImageResponse, PendingImageId,
    PendingImageResponse, RasterizationResult, VectorImage,
};
use net_traits::request::RequestId;
use net_traits::{
    FetchMetadata, FetchResponseMsg, FilteredMetadata, Metadata, NetworkError, ResourceFetchTiming,
    ResourceTimingType,
};
use paint_api::{
    CrossProcessPaintApi, ImageUpdate, PaintMessage, SerializableImageData, image_keys_in_a_batch,
};
use pixels::{
    DecodedRasterImage, DefaultImageCodec, ImageCodec, ImageFrame, ImageMetadata, PixelFormat,
    RasterImage,
};
// For dummy Font Resolver
use resvg::usvg::Font;
use servo_base::id::{TEST_PIPELINE_ID, TEST_WEBVIEW_ID};
use servo_base::threadpool::ThreadPool;
use servo_url::ServoUrl;
use uuid::Uuid;
use webrender_api::ImageKey;
use webrender_api::units::DeviceIntSize;

use crate::mock_origin;

#[derive(MallocSizeOf)]
struct DummyFontResolver(
    #[ignore_malloc_size_of = "Only for tests"] Arc<resvg::usvg::FontdbResolver>,
);

impl DummyFontResolver {
    fn new() -> Self {
        DummyFontResolver(Arc::new(resvg::usvg::FontdbResolver::system()))
    }
}

impl FontResolver for DummyFontResolver {}
impl resvg::usvg::FontResolver for DummyFontResolver {
    fn select_font(&self, font: &Font) -> Option<resvg::usvg::FontKey> {
        self.0.select_font(font)
    }

    fn select_fallback(
        &self,
        c: char,
        font: &Font,
        used: &[resvg::usvg::FontKey],
    ) -> Option<resvg::usvg::FontKey> {
        self.0.select_fallback(c, font, used)
    }

    fn load(&self, key: resvg::usvg::FontKey) -> Option<resvg::usvg::FontData> {
        self.0.load(key)
    }
}

fn create_test_image_cache() -> (Arc<dyn ImageCache>, Receiver<u32>) {
    create_test_image_cache_with(
        Arc::new(DefaultImageCodec::default()),
        Arc::new(DummyFontResolver::new()),
    )
}

fn create_test_image_cache_with(
    image_decoder: Arc<dyn ImageCodec>,
    font_resolver: Arc<dyn FontResolver>,
) -> (Arc<dyn ImageCache>, Receiver<u32>) {
    let (sender, receiver) = unbounded();
    let paint_api = CrossProcessPaintApi::dummy_with_callback(Some(Box::new(move |msg| {
        if let PaintMessage::GenerateImageKeysForPipeline(_, _, waiting) = msg {
            let _ = sender.send(waiting);
        }
    })));

    let factory = ImageCacheFactoryImpl::new(image_decoder, ResourceBytes::from_vec(vec![]));
    let cache = factory.create(TEST_WEBVIEW_ID, TEST_PIPELINE_ID, &paint_api, font_resolver);
    (cache, receiver)
}

fn handle_pending_key_requests(cache: &Arc<dyn ImageCache>, receiver: &Receiver<u32>) {
    while let Ok(waiting) = receiver.try_recv() {
        cache.dispatch_fill_key_cache_with_batch_of_keys(batch_of_keys(waiting));
    }
}

/// The batch that `Paint` answers with, at the preference's default.
fn batch_of_keys(waiting: u32) -> Vec<ImageKey> {
    (0..image_keys_in_a_batch(waiting, 10))
        .map(|i| ImageKey::new(webrender_api::IdNamespace(42), i as u32))
        .collect()
}

/// Issue #1656: the keys for many images at once take few round trips, not one for every ten.
#[test]
fn test_many_images_waiting_for_keys_take_few_batches() {
    const IMAGES: usize = 250;
    let (cache, key_receiver) = create_test_image_cache();
    let origin = mock_origin();
    let (sender, receiver) = unbounded();
    for n in 0..IMAGES {
        let url = ServoUrl::parse(&format!("http://example.com/{n}.jpeg")).unwrap();
        let id = match cache.get_cached_image_status(url, &origin, None) {
            ImageCacheResult::ReadyForRequest(id) => id,
            _ => panic!("Expected ReadyForRequest"),
        };
        cache.add_listener(create_test_listener(id, sender.clone()));
        for response in [
            FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
            FetchResponseMsg::ProcessResponseChunk(create_request_id(), jpeg_image_bytes().into()),
            FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
        ] {
            cache.notify_pending_response(id, response);
        }
    }

    // No key is given before every image is decoded and waits for one.
    let first = key_receiver
        .recv_timeout(Duration::from_secs(30))
        .expect("Expected a request for keys");
    let decoded_by = Instant::now() + Duration::from_secs(30);
    while cache.number_of_images_waiting_for_keys() < IMAGES {
        assert!(Instant::now() < decoded_by, "the images were not decoded");
        std::thread::sleep(Duration::from_millis(10));
    }
    cache.dispatch_fill_key_cache_with_batch_of_keys(batch_of_keys(first));

    let mut batches = 1;
    let mut loaded = 0;
    let loaded_by = Instant::now() + Duration::from_secs(30);
    while loaded < IMAGES {
        assert!(Instant::now() < loaded_by, "{loaded} of {IMAGES} loaded");
        while let Ok(waiting) = key_receiver.try_recv() {
            batches += 1;
            cache.dispatch_fill_key_cache_with_batch_of_keys(batch_of_keys(waiting));
        }
        while let Ok(response) = receiver.try_recv() {
            if matches!(response, ImageResponse::Loaded(..)) {
                loaded += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    // The first batch of 10, then 100, 100 and 40.
    assert_eq!(batches, 4);
}

fn create_test_listener(id: PendingImageId, sender: Sender<ImageResponse>) -> ImageLoadListener {
    let callback = Box::new(move |msg: ImageCacheResponseMessage| {
        if let ImageCacheResponseMessage::NotifyPendingImageLoadStatus(PendingImageResponse {
            response,
            ..
        }) = msg
        {
            let _ = sender.send(response);
        }
    });
    ImageLoadListener::new(callback, TEST_PIPELINE_ID, id)
}

fn jpeg_image_bytes() -> Vec<u8> {
    include_bytes!("test.jpeg").to_vec()
}

fn svg_image_bytes() -> Vec<u8> {
    br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
    <circle cx="50" cy="50" r="40" fill="red"/>
</svg>"#
        .to_vec()
}

fn create_test_metadata(mime_type: Option<mime::Mime>) -> FetchMetadata {
    let url = ServoUrl::parse("http://example.com").unwrap();
    let mut metadata = Metadata::default(url);
    metadata.set_content_type(mime_type.as_ref());
    FetchMetadata::Filtered {
        filtered: FilteredMetadata::Opaque,
        unsafe_: metadata,
    }
}

fn create_request_id() -> RequestId {
    RequestId(Uuid::nil())
}

fn create_timing() -> ResourceFetchTiming {
    ResourceFetchTiming::new(ResourceTimingType::Resource)
}

#[test]
fn test_get_cached_image_status_before_request() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.png").unwrap();
    let origin = mock_origin();

    let result = cache.get_cached_image_status(url, &origin, None);

    match result {
        ImageCacheResult::ReadyForRequest(id) => {
            assert!(id.0 > 0);
        },
        _ => panic!("Expected ReadyForRequest"),
    }
}

#[test]
fn test_get_cached_image_status_no_response_data() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.png").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    let result = cache.get_cached_image_status(url, &origin, None);

    match result {
        ImageCacheResult::Pending(pending_id) => {
            assert_eq!(id, pending_id);
        },
        _ => panic!("Expected Pending after initial request"),
    }
}

#[test]
fn test_notify_pending_response_with_headers() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.png").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
    );

    let result = cache.get_cached_image_status(url, &origin, None);

    match result {
        ImageCacheResult::Pending(pending_id) => {
            assert_eq!(id, pending_id);
        },
        _ => panic!("Expected Pending after headers received"),
    }
}

#[test]
fn test_notify_pending_response_with_partial_chunk() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.png").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
    );

    let small_chunk = vec![0u8; 10];
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), small_chunk.into()),
    );

    let result = cache.get_cached_image_status(url, &origin, None);

    match result {
        ImageCacheResult::Pending(pending_id) => {
            assert_eq!(id, pending_id);
        },
        _ => panic!("Expected Pending with insufficient data"),
    }
}

#[test]
fn test_notify_pending_response_with_metadata_chunk() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/test.jpeg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
    );

    let jpeg_bytes = jpeg_image_bytes();
    let metadata_chunk = jpeg_bytes[..200.min(jpeg_bytes.len())].to_vec();
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), metadata_chunk.into()),
    );

    let result = cache.get_cached_image_status(url, &origin, None);

    match result {
        ImageCacheResult::Available(ImageOrMetadataAvailable::MetadataAvailable(metadata, _)) => {
            assert!(metadata.width > 0);
            assert!(metadata.height > 0);
        },
        ImageCacheResult::Pending(_) => {},
        _ => panic!("Expected MetadataAvailable or Pending"),
    }
}

#[test]
fn test_notify_pending_response_complete() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/test.jpeg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
    );

    let jpeg_bytes = jpeg_image_bytes();
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), jpeg_bytes.into()),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    );

    loop {
        handle_pending_key_requests(&cache, &key_receiver);
        std::thread::sleep(std::time::Duration::from_millis(10));
        let result = cache.get_cached_image_status(url.clone(), &origin, None);
        if matches!(
            result,
            ImageCacheResult::Available(ImageOrMetadataAvailable::ImageAvailable { .. })
        ) {
            break;
        }
    }

    let image = cache.get_image(url, origin, None);
    assert!(image.is_some());
    assert!(image.unwrap().as_raster_image().is_some());
}

#[test]
fn test_notify_pending_response_network_error() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.png").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Err(NetworkError::InvalidMethod)),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(
            create_request_id(),
            Err(NetworkError::InvalidMethod),
            create_timing(),
        ),
    );

    let result = cache.get_cached_image_status(url, &origin, None);
    assert!(matches!(result, ImageCacheResult::FailedToLoadOrDecode));
}

#[test]
fn test_image_listener_on_complete_response() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/test.jpeg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    let (sender, receiver) = unbounded();
    let listener = create_test_listener(id, sender);

    cache.add_listener(listener);

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
    );

    let jpeg_bytes = jpeg_image_bytes();
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), jpeg_bytes.into()),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    );

    loop {
        handle_pending_key_requests(&cache, &key_receiver);
        match receiver.recv_timeout(Duration::from_millis(10)) {
            Ok(response) => match response {
                ImageResponse::Loaded(..) | ImageResponse::MetadataLoaded(..) => break,
                _ => {},
            },
            Err(_) => {},
        }
    }
}

#[test]
fn test_image_listener_on_network_error() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.png").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    let (sender, receiver) = unbounded();
    let listener = create_test_listener(id, sender);

    cache.add_listener(listener);

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Err(NetworkError::InvalidMethod)),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(
            create_request_id(),
            Err(NetworkError::InvalidMethod),
            create_timing(),
        ),
    );

    match receiver.recv_timeout(std::time::Duration::from_millis(100)) {
        Ok(ImageResponse::FailedToLoadOrDecode) => {},
        Ok(_) => panic!("Expected FailedToLoadOrDecode response"),
        Err(_) => panic!("Expected to receive error response"),
    }
}

#[test]
fn test_image_listener_on_metadata_available() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/test.jpeg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    let (sender, receiver) = unbounded();
    let listener = create_test_listener(id, sender);

    cache.add_listener(listener);

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
    );

    let jpeg_bytes = jpeg_image_bytes();
    let metadata_chunk = jpeg_bytes[..200.min(jpeg_bytes.len())].to_vec();
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), metadata_chunk.into()),
    );

    match receiver.recv_timeout(std::time::Duration::from_millis(100)) {
        Ok(ImageResponse::MetadataLoaded(metadata)) => {
            assert!(metadata.width > 0);
            assert!(metadata.height > 0);
        },
        Ok(_) => {},
        Err(_) => {},
    }
}

#[test]
fn test_get_image_returns_none_when_not_loaded() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.png").unwrap();
    let origin = mock_origin();

    let image = cache.get_image(url, origin, None);
    assert!(image.is_none());
}

#[test]
fn test_multiple_listeners_same_image() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/test.jpeg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    let (sender1, receiver1) = unbounded();
    let listener1 = create_test_listener(id, sender1);

    let (sender2, receiver2) = unbounded();
    let listener2 = create_test_listener(id, sender2);

    cache.add_listener(listener1);
    cache.add_listener(listener2);

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
    );

    let jpeg_bytes = jpeg_image_bytes();
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), jpeg_bytes.into()),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    );

    loop {
        handle_pending_key_requests(&cache, &key_receiver);
        match receiver1.recv_timeout(Duration::from_millis(10)) {
            Ok(ImageResponse::Loaded(..) | ImageResponse::MetadataLoaded(..)) => break,
            Ok(_) => {},
            Err(_) => {},
        }
    }

    loop {
        handle_pending_key_requests(&cache, &key_receiver);
        match receiver2.recv_timeout(Duration::from_millis(10)) {
            Ok(ImageResponse::Loaded(..) | ImageResponse::MetadataLoaded(..)) => break,
            Ok(_) => {},
            Err(_) => {},
        }
    }
}

#[test]
fn test_cached_image_reuse() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/test.jpeg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
    );

    let jpeg_bytes = jpeg_image_bytes();
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), jpeg_bytes.into()),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    );

    loop {
        handle_pending_key_requests(&cache, &key_receiver);
        std::thread::sleep(std::time::Duration::from_millis(10));
        let result = cache.get_cached_image_status(url.clone(), &origin, None);
        if matches!(result, ImageCacheResult::Available(_)) {
            break;
        }
    }
}

/// Load the given SVG document and wait until it is in the cache.
fn load_svg_image(svg_bytes: Vec<u8>) -> (Arc<dyn ImageCache>, VectorImage) {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(
            create_request_id(),
            Ok(create_test_metadata(Some(mime::IMAGE_SVG))),
        ),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), svg_bytes.into()),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    );

    let vec_img = loop {
        handle_pending_key_requests(&cache, &key_receiver);
        std::thread::sleep(std::time::Duration::from_millis(10));
        let result = cache.get_cached_image_status(url.clone(), &origin, None);
        let ImageCacheResult::Available(ImageOrMetadataAvailable::ImageAvailable { image, .. }) =
            result
        else {
            continue;
        };

        let net_traits::image_cache::Image::Vector(vec_img) = image else {
            panic!("Expected vector image");
        };
        break vec_img;
    };
    (cache, vec_img)
}

#[test]
fn test_svg_rasterization() {
    let (cache, vec_img) = load_svg_image(svg_image_bytes());
    let size = webrender_api::units::DeviceIntSize::new(100, 100);
    cache.rasterize_vector_image(vec_img.id, size, None);
}

#[test]
fn test_natural_size_of_svg() {
    let natural_size = |attributes: &str| {
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" {attributes}></svg>"#);
        let (_, image) = load_svg_image(svg.into_bytes());
        let size = image.natural_size;
        (size.width, size.height, size.ratio)
    };

    assert_eq!(
        natural_size(r#"width="30" height="20px" viewBox="0 0 10 10""#),
        (Some(30.), Some(20.), Some(1.5))
    );
    assert_eq!(
        natural_size(r#"viewBox="0 0 10 20""#),
        (None, None, Some(0.5))
    );
    assert_eq!(
        natural_size(r#"width="100%" height="100%" viewBox="1,2,40,20""#),
        (None, None, Some(2.))
    );
    assert_eq!(
        natural_size(r#"width="30" viewBox="0 0 10 20""#),
        (Some(30.), None, Some(0.5))
    );
    assert_eq!(natural_size(r#"height="30""#), (None, Some(30.), None));
    assert_eq!(natural_size(""), (None, None, None));
}

#[test]
fn test_natural_size_of_compressed_svg() {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 20"></svg>"#)
        .unwrap();
    let (_, image) = load_svg_image(encoder.finish().unwrap());
    let size = image.natural_size;
    assert_eq!(
        (size.width, size.height, size.ratio),
        (None, None, Some(0.5))
    );
}

fn gzip(source: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(source).unwrap();
    encoder.finish().unwrap()
}

/// Whether the SVG is shown. If not, it is broken like a picture that cannot be read.
fn is_svg_shown(source: &[u8]) -> bool {
    let (cache, key_receiver) = create_test_image_cache();
    is_picture_shown(&cache, &key_receiver, "image.svg", mime::IMAGE_SVG, source)
}

fn is_picture_shown(
    cache: &Arc<dyn ImageCache>,
    key_receiver: &Receiver<u32>,
    name: &str,
    mime_type: mime::Mime,
    source: &[u8],
) -> bool {
    let url = ServoUrl::parse(&format!("http://example.com/{name}")).unwrap();
    let origin = mock_origin();
    let ImageCacheResult::ReadyForRequest(id) =
        cache.get_cached_image_status(url.clone(), &origin, None)
    else {
        panic!("Expected ReadyForRequest");
    };
    for message in [
        FetchResponseMsg::ProcessResponse(
            create_request_id(),
            Ok(create_test_metadata(Some(mime_type))),
        ),
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), source.to_vec().into()),
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    ] {
        cache.notify_pending_response(id, message);
    }
    loop {
        handle_pending_key_requests(cache, key_receiver);
        match cache.get_cached_image_status(url.clone(), &origin, None) {
            ImageCacheResult::Available(ImageOrMetadataAvailable::ImageAvailable { .. }) => {
                return true;
            },
            ImageCacheResult::FailedToLoadOrDecode => return false,
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// Panics for every file but the JPEG of these tests, as a decoder with a fault would.
struct PanickingCodec;

impl ImageCodec for PanickingCodec {
    fn decode_image(&self, buffer: &[u8]) -> Option<DecodedRasterImage> {
        assert_eq!(buffer, jpeg_image_bytes(), "wanted by the test");
        DefaultImageCodec::default().decode_image(buffer)
    }
}

/// `usvg` asks for a font while it reads an SVG with text.
#[derive(MallocSizeOf)]
struct PanickingFontResolver;

impl FontResolver for PanickingFontResolver {}
impl resvg::usvg::FontResolver for PanickingFontResolver {
    fn select_font(&self, _: &Font) -> Option<resvg::usvg::FontKey> {
        panic!("wanted by the test");
    }

    fn select_fallback(
        &self,
        _: char,
        _: &Font,
        _: &[resvg::usvg::FontKey],
    ) -> Option<resvg::usvg::FontKey> {
        panic!("wanted by the test");
    }

    fn load(&self, _: resvg::usvg::FontKey) -> Option<resvg::usvg::FontData> {
        panic!("wanted by the test");
    }
}

// A picture that cannot be decoded is a broken picture.
#[test]
fn test_picture_whose_decoder_panics_is_broken() {
    let (cache, receiver) =
        create_test_image_cache_with(Arc::new(PanickingCodec), Arc::new(DummyFontResolver::new()));
    let is_shown =
        |name, source: &[u8]| is_picture_shown(&cache, &receiver, name, mime::IMAGE_JPEG, source);
    assert!(!is_shown("bad.jpeg", b"a file that makes a decoder panic"));
    // The next picture is decoded as if nothing had happened.
    assert!(is_shown("good.jpeg", &jpeg_image_bytes()));
}

#[test]
fn test_svg_whose_parser_panics_is_broken() {
    let (cache, receiver) = create_test_image_cache_with(
        Arc::new(DefaultImageCodec::default()),
        Arc::new(PanickingFontResolver),
    );
    let is_shown =
        |name, source: &[u8]| is_picture_shown(&cache, &receiver, name, mime::IMAGE_SVG, source);
    let text = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">
        <text y="9">a</text></svg>"#;
    assert!(is_svg_shown(text));
    assert!(!is_shown("bad.svg", text));
    assert!(is_shown("good.svg", &svg_image_bytes()));
}

/// An SVG with an entity of `length` bytes that is used `uses` times.
fn svg_with_entity(length: usize, uses: usize) -> Vec<u8> {
    let entity = "x".repeat(length);
    let content = r#"<g class="&a;"/>"#.repeat(uses);
    format!(
        r#"<!DOCTYPE svg [<!ENTITY a "{entity}">]>
        <svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{content}</svg>"#
    )
    .into_bytes()
}

/// An SVG that shows a picture in a `data:` address `uses` times.
fn svg_with_picture(mime: &str, picture: &[u8], uses: usize) -> Vec<u8> {
    let picture: String = picture.iter().map(|byte| format!("%{byte:02x}")).collect();
    let content = r##"<use xlink:href="#a"/>"##.repeat(uses);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
        width="10" height="10">
        <defs><image id="a" xlink:href="data:{mime},{picture}"/></defs>{content}</svg>"#
    )
    .into_bytes()
}

#[test]
fn test_svg_with_too_large_entities_is_broken() {
    assert!(is_svg_shown(&svg_with_entity(80, 50)));
    // 60 kB that become 30 MB: more than entities may add, and less than a picture may have.
    assert!(!is_svg_shown(&svg_with_entity(10_000, 3_000)));
}

#[test]
fn test_compressed_svg_with_too_large_entities_is_broken() {
    assert!(is_svg_shown(&gzip(&svg_with_entity(80, 50))));
    assert!(!is_svg_shown(&gzip(&svg_with_entity(10_000, 3_000))));
}

#[test]
fn test_svg_that_is_compressed_twice_is_broken() {
    let picture = gzip(&gzip(&svg_with_entity(80, 50)));
    assert!(!is_svg_shown(&picture));
    let svg = svg_with_picture("image/svg+xml", &picture, 1);
    assert!(!is_svg_shown(&svg));
}

#[test]
fn test_svg_that_is_too_large_when_unpacked_is_broken() {
    let svg = |spaces: usize| {
        let content = " ".repeat(spaces);
        gzip(
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{content}</svg>"#
            )
            .as_bytes(),
        )
    };
    assert!(is_svg_shown(&svg(1024 * 1024)));
    assert!(!is_svg_shown(&svg(32 * 1024 * 1024)));
}

#[test]
fn test_svg_inside_of_svg_has_the_same_limits() {
    let small = svg_with_entity(80, 50);
    let large = svg_with_entity(10_000, 3_000);
    for mime in ["image/svg+xml", "text/plain"] {
        for (small, large) in [(small.clone(), large.clone()), (gzip(&small), gzip(&large))] {
            assert!(is_svg_shown(&svg_with_picture(mime, &small, 1)));
            assert!(!is_svg_shown(&svg_with_picture(mime, &large, 1)));
        }
    }
}

#[test]
fn test_svgs_inside_of_svg_have_one_limit_together() {
    // The entities add 10 MB, which is allowed for each.
    let picture = svg_with_entity(10_000, 1_000);
    let svg = |uses| svg_with_picture("image/svg+xml", &picture, uses);
    assert!(is_svg_shown(&svg(2)));
    assert!(!is_svg_shown(&svg(10)));
}

/// 31 MB in a compressed picture whose checksum is wrong, which shows only at its end.
fn broken_gzip() -> Vec<u8> {
    let mut picture = gzip(&vec![b' '; 31 * 1024 * 1024]);
    let checksum = picture.len() - 8;
    picture[checksum] ^= 0xff;
    picture
}

#[test]
fn test_broken_compressed_svg_counts_with_what_was_unpacked() {
    let svg = |uses| svg_with_picture("image/svg+xml", &broken_gzip(), uses);
    // Only the picture inside is broken.
    assert!(is_svg_shown(&svg(1)));
    // The second one is beyond the 32 MB of source, and far from the limit of the work.
    assert!(!is_svg_shown(&svg(2)));
}

#[test]
fn test_svg_of_drawing_programs_is_shown() {
    // Adobe Illustrator 16, with a document type and eight entities.
    let illustrator =
        include_bytes!("../../../tests/wpt/tests/css/css-images/support/1x1-green.svg");
    assert!(illustrator.windows(8).any(|bytes| bytes == b"<!ENTITY"));
    assert!(is_svg_shown(illustrator));
    // Inkscape 0.43.
    assert!(is_svg_shown(include_bytes!(
        "../../../tests/blink_perf_tests/perf_tests/svg/resources/Samurai.svg"
    )));
    // CorelDRAW, with a document type.
    assert!(is_svg_shown(include_bytes!(
        "../../../tests/blink_perf_tests/perf_tests/svg/resources/HarveyRayner.svg"
    )));
    // Adobe Illustrator 9, 1.8 MB with style sheets.
    assert!(is_svg_shown(include_bytes!(
        "../../../tests/blink_perf_tests/perf_tests/svg/resources/Worldcup.svg"
    )));
}

#[test]
fn test_svg_of_maps_and_icon_sheets_is_shown() {
    // MapGen, 2.4 MB.
    assert!(is_svg_shown(include_bytes!(
        "../../../tests/blink_perf_tests/perf_tests/svg/resources/WorldIso.svg"
    )));
    // Another map, 1.1 MB.
    assert!(is_svg_shown(include_bytes!(
        "../../../tests/blink_perf_tests/perf_tests/svg/resources/MtSaintHelens.svg"
    )));
    // The icons of Font Awesome.
    assert!(is_svg_shown(include_bytes!(
        "../../../tests/wpt/tests/tools/wave/www/webfonts/fa-solid-900.svg"
    )));
    // Symbols that use symbols, six deep. No other file in the tree is so much work.
    assert!(is_svg_shown(include_bytes!(
        "../../../tests/blink_perf_tests/perf_tests/svg/resources/SierpinskiCarpet.svg"
    )));
}

fn svg(defs: &str, content: &str) -> Vec<u8> {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">
        <defs>{defs}</defs>{content}</svg>"#
    )
    .into_bytes()
}

/// A picture with a picture in it and so on, each inside of `groups` groups.
fn pictures_in_pictures(pictures: usize, groups: usize) -> Vec<u8> {
    let mut source = svg("", r#"<path d="M0 0h1v1z"/>"#);
    for _ in 0..pictures {
        let picture: String = gzip(&source)
            .iter()
            .map(|byte| format!("%{byte:02x}"))
            .collect();
        let content = format!(
            r#"{}<image href="data:image/svg+xml,{picture}"/>{}"#,
            "<g>".repeat(groups),
            "</g>".repeat(groups)
        );
        source = svg("", &content);
    }
    source
}

/// Small pictures that would need more than a gigabyte of memory, many seconds or the whole stack.
/// Each is a test of its own, so that each has the time of a test and a slow one has a name.
#[cfg(target_os = "linux")]
mod test_svg_that_grows_is_broken {
    use super::*;

    const WITH_LITTLE_MEMORY: &str = "SVG_WITH_LITTLE_MEMORY";

    /// Runs the test `name` of this module again in a process of its own with little memory, and
    /// there checks that the picture is broken.
    fn check(name: &str, source: impl FnOnce() -> Vec<u8>) {
        if std::env::var_os(WITH_LITTLE_MEMORY).is_none() {
            run_with_little_memory(name);
            return;
        }
        let source = source();
        assert!(source.len() < 2 * 1024 * 1024);
        assert!(!is_svg_shown(&source));
    }

    fn run_with_little_memory(name: &str) {
        let test = format!("image_cache::test_svg_that_grows_is_broken::{name}");
        // `ulimit` counts in kilobytes: 1.5 GB of addresses, with the program and its threads.
        let output = std::process::Command::new("sh")
            .args(["-c", r#"ulimit -v 1500000 && exec "$0" "$@""#])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", &test])
            .env("MALLOC_ARENA_MAX", "1")
            .env(WITH_LITTLE_MEMORY, "1")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stdout);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{log}{errors}");
        assert!(log.contains("1 passed"), "{log}");
    }

    /// A path with 40,000 lines.
    fn path() -> String {
        format!(r#"<path id="a" d="M0 0h1v1{}"/>"#, "h1".repeat(40_000))
    }

    fn shape(attribute: &str) -> String {
        format!(r#"<rect width="9" height="9" {attribute}/>"#)
    }

    fn uses() -> Vec<u8> {
        svg(&path(), &r##"<use href="#a"/>"##.repeat(5_000))
    }

    /// `first`, and then what `level` gives for each level from 1.
    fn nested(levels: usize, first: &str, level: impl Fn(usize) -> String) -> String {
        let levels: String = (1..=levels).map(level).collect();
        format!("{first}{levels}")
    }

    /// Masks whose shapes have the mask before, `uses` times each.
    fn masks_in_masks(levels: usize, uses: usize) -> Vec<u8> {
        let first = r#"<mask id="l0"><path d="M0 0h1v1z"/></mask>"#;
        let masks = nested(levels, first, |level| {
            let below = level - 1;
            let shape = format!(r#"<rect width="1" height="1" mask="url(#l{below})"/>"#);
            format!(r#"<mask id="l{level}">{}</mask>"#, shape.repeat(uses))
        });
        svg(&masks, &shape(&format!(r#"mask="url(#l{levels})""#)))
    }

    /// Clip paths that `usvg` makes only once. Each has a shape, and `uses` more that have the clip
    /// path before.
    fn shared_clip_paths(levels: usize, uses: usize) -> String {
        let shape = r#"<rect width="9" height="9"/>"#;
        let first = format!(r#"<clipPath id="l0">{shape}</clipPath>"#);
        nested(levels, &first, |level| {
            let below = shape.replace("/>", &format!(r#" clip-path="url(#l{})"/>"#, level - 1));
            let below = below.repeat(uses);
            format!(r#"<clipPath id="l{level}">{shape}{below}</clipPath>"#)
        })
    }

    #[test]
    fn a_use() {
        check("a_use", uses);
    }

    #[test]
    fn a_use_compressed() {
        check("a_use_compressed", || gzip(&uses()));
    }

    #[test]
    fn a_use_in_a_picture_inside() {
        check("a_use_in_a_picture_inside", || {
            let picture = uses();
            svg_with_picture("image/svg+xml", &picture, 1)
        });
    }

    #[test]
    fn uses_in_uses() {
        check("uses_in_uses", || {
            let first = r#"<path id="l0" d="M0 0h1v1z"/>"#;
            let groups = nested(25, first, |level| {
                let below = format!(r##"<use href="#l{}"/>"##, level - 1).repeat(2);
                format!(r#"<g id="l{level}">{below}</g>"#)
            });
            svg(&groups, r##"<use href="#l25"/>"##)
        });
    }

    #[test]
    fn a_clip_path() {
        check("a_clip_path", || {
            let path = path();
            let units = r#"clipPathUnits="objectBoundingBox""#;
            let clip_path = format!(r#"<clipPath id="c" {units}>{path}</clipPath>"#);
            svg(&clip_path, &shape(r#"clip-path="url(#c)""#).repeat(5_000))
        });
    }

    #[test]
    fn a_mask() {
        check("a_mask", || {
            let mask = format!(r#"<mask id="c">{}</mask>"#, path());
            svg(&mask, &shape(r#"mask="url(#c)""#).repeat(5_000))
        });
    }

    fn pattern() -> String {
        let path = path();
        format!(r#"<pattern id="c" width="1" height="1">{path}</pattern>"#)
    }

    #[test]
    fn a_pattern() {
        check("a_pattern", || {
            let content = shape(r#"fill="url(#c)""#).repeat(5_000);
            svg(&pattern(), &content)
        });
    }

    #[test]
    fn a_pattern_of_a_text() {
        check("a_pattern_of_a_text", || {
            let places = "1 ".repeat(5_000);
            let letters = "a".repeat(5_000);
            let text = format!(r#"<text fill="url(#c)" x="{places}">{letters}</text>"#);
            svg(&pattern(), &text)
        });
    }

    #[test]
    fn a_marker() {
        check("a_marker", || {
            let marker = format!(r#"<marker id="c">{}</marker>"#, path());
            let lines = "h1".repeat(5_000);
            let line = format!(r#"<path marker-mid="url(#c)" d="M0 0{lines}"/>"#);
            svg(&marker, &line)
        });
    }

    #[test]
    fn masks_in_masks_twice_each() {
        check("masks_in_masks_twice_each", || masks_in_masks(25, 2));
    }

    #[test]
    fn very_deep_masks() {
        check("very_deep_masks", || masks_in_masks(20_000, 1));
    }

    #[test]
    fn a_broken_compressed_picture_inside() {
        check("a_broken_compressed_picture_inside", || {
            let picture = broken_gzip();
            svg_with_picture("image/svg+xml", &picture, 1_000)
        });
    }

    #[test]
    fn shared_clip_paths_in_clip_paths() {
        check("shared_clip_paths_in_clip_paths", || {
            let content = shape(r#"clip-path="url(#l40)""#);
            svg(&shared_clip_paths(40, 2), &content)
        });
    }

    #[test]
    fn very_deep_shared_clip_paths() {
        check("very_deep_shared_clip_paths", || {
            let content = nested(5_000, "", |level| {
                let attribute = format!(r#"clip-path="url(#l{level})""#);
                shape(&attribute)
            });
            svg(&shared_clip_paths(5_000, 1), &content)
        });
    }

    #[test]
    fn deep_pictures_in_pictures() {
        let source = || pictures_in_pictures(20, 480);
        check("deep_pictures_in_pictures", source);
    }

    #[test]
    fn a_parameter_entity() {
        check("a_parameter_entity", || {
            let source = svg_with_entity(100_000, 20_000);
            let source = String::from_utf8(source).unwrap();
            source.replace("<!ENTITY a", "<!ENTITY % a").into_bytes()
        });
    }
}

#[test]
fn test_svg_resources_that_are_used_often_are_shown() {
    let shapes = |attribute: &str| format!(r#"<path d="M0 0h1v1z" {attribute}/>"#).repeat(1_000);
    for (defs, attribute) in [
        (
            r#"<clipPath id="a"><path d="M0 0h1v1z"/></clipPath>"#,
            "clip-path",
        ),
        (r#"<mask id="a"><path d="M0 0h1v1z"/></mask>"#, "mask"),
        (
            r#"<pattern id="a" width="1" height="1"><path d="M0 0h1v1z"/></pattern>"#,
            "fill",
        ),
        (
            r#"<marker id="a"><path d="M0 0h1v1z"/></marker>"#,
            "marker-mid",
        ),
    ] {
        let content = shapes(&format!(r#"{attribute}="url(#a)""#));
        assert!(is_svg_shown(&svg(defs, &content)), "{attribute}");
    }
}

/// The deepest resources that are allowed must not need more of the stack than there is.
#[test]
fn test_deepest_svg_is_shown() {
    let groups = |levels: usize| format!("{}{}", "<g>".repeat(levels), "</g>".repeat(levels));
    assert!(is_svg_shown(&svg("", &groups(490))));
    let levels = 20;
    let markers: String = (1..=levels)
        .map(|level| {
            let below = level - 1;
            format!(
                r#"<marker id="m{level}"><path d="M0 0h1" marker-start="url(#m{below})"/></marker>"#
            )
        })
        .collect();
    let content = format!(r#"<path d="M0 0h1" marker-start="url(#m{levels})"/>"#);
    let first = r#"<marker id="m0"><path d="M0 0h1v1z"/></marker>"#;
    assert!(is_svg_shown(&svg(&format!("{first}{markers}"), &content)));
    // The most pictures, and the most groups with a few pictures.
    assert!(is_svg_shown(&pictures_in_pictures(20, 0)));
    assert!(is_svg_shown(&pictures_in_pictures(4, 90)));
}

#[test]
fn test_refused_svg_says_why() {
    let refusal = |source: &[u8]| {
        let (cache, _key_receiver) = create_test_image_cache();
        let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
        let ImageCacheResult::ReadyForRequest(id) =
            cache.get_cached_image_status(url, &mock_origin(), None)
        else {
            panic!("Expected ReadyForRequest");
        };
        let (sender, receiver) = unbounded();
        let callback = Box::new(move |message: ImageCacheResponseMessage| {
            if let ImageCacheResponseMessage::NotifyPendingImageLoadStatus(response) = message &&
                matches!(response.response, ImageResponse::FailedToLoadOrDecode)
            {
                let _ = sender.send(response.refusal);
            }
        });
        cache.add_listener(ImageLoadListener::new(callback, TEST_PIPELINE_ID, id));
        for message in [
            FetchResponseMsg::ProcessResponse(
                create_request_id(),
                Ok(create_test_metadata(Some(mime::IMAGE_SVG))),
            ),
            FetchResponseMsg::ProcessResponseChunk(create_request_id(), source.to_vec().into()),
            FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
        ] {
            cache.notify_pending_response(id, message);
        }
        receiver.recv_timeout(Duration::from_secs(60)).unwrap()
    };
    // One that cannot be read is broken, but no limit of ours is the reason.
    assert_eq!(refusal(b"<svg"), None);
    let entities = refusal(&svg_with_entity(10_000, 3_000)).unwrap();
    assert!(
        entities.contains("http://example.com/image.svg"),
        "{entities}"
    );
    assert!(entities.contains("entities"), "{entities}");
    let path = format!(r#"<path id="a" d="M0 0{}"/>"#, "h1".repeat(40_000));
    let uses = refusal(&svg(&path, &r##"<use href="#a"/>"##.repeat(5_000))).unwrap();
    assert!(uses.contains("too often"), "{uses}");
}

#[test]
fn test_rasterization_listener() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(
            create_request_id(),
            Ok(create_test_metadata(Some(mime::IMAGE_SVG))),
        ),
    );

    let svg_bytes = svg_image_bytes();
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), svg_bytes.into()),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    );

    let vec_img = loop {
        handle_pending_key_requests(&cache, &key_receiver);
        std::thread::sleep(std::time::Duration::from_millis(10));
        let result = cache.get_cached_image_status(url.clone(), &origin, None);
        let ImageCacheResult::Available(ImageOrMetadataAvailable::ImageAvailable { image, .. }) =
            result
        else {
            continue;
        };

        let net_traits::image_cache::Image::Vector(vec_img) = image else {
            panic!("Expected vector image");
        };
        break vec_img;
    };

    let size = webrender_api::units::DeviceIntSize::new(100, 100);
    let notified = Arc::new(AtomicBool::new(false));
    let notified_clone = notified.clone();

    let callback = Box::new(move |msg: ImageCacheResponseMessage| {
        if let ImageCacheResponseMessage::VectorImageRasterizationComplete(_) = msg {
            notified_clone.store(true, Ordering::SeqCst);
        }
    });

    cache.rasterize_vector_image(vec_img.id, size, None);

    cache.add_rasterization_complete_listener(TEST_PIPELINE_ID, vec_img.id, size, callback);

    loop {
        handle_pending_key_requests(&cache, &key_receiver);
        if notified.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
/// Test if multiple rasterization requests rasterize the svg only once.
fn test_svg_rasterization_do_not_double_rasterize() {
    let (cache, _key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(
            create_request_id(),
            Ok(create_test_metadata(Some(mime::IMAGE_SVG))),
        ),
    );

    let svg_bytes = svg_image_bytes();
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), svg_bytes.into()),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    );

    let vec_img = loop {
        std::thread::sleep(std::time::Duration::from_millis(10));
        let result = cache.get_cached_image_status(url.clone(), &origin, None);
        let ImageCacheResult::Available(ImageOrMetadataAvailable::ImageAvailable { image, .. }) =
            result
        else {
            continue;
        };

        let net_traits::image_cache::Image::Vector(vec_img) = image else {
            panic!("Expected vector image");
        };
        break vec_img;
    };

    let size = webrender_api::units::DeviceIntSize::new(100, 100);
    // Because we do not set image keys yet, the rasterization task will never finish, so we know the added tasks will stay in the queue.
    assert!(matches!(
        cache.rasterize_vector_image(vec_img.id, size, None),
        RasterizationResult::PendingRasterization
    ));
    assert!(matches!(
        cache.rasterize_vector_image(vec_img.id, size, None),
        RasterizationResult::PendingRasterization
    ));
    assert_eq!(cache.number_of_rasterize_tasks(), 1);
}

/// Draw an SVG of 40 by 10 pixels, and return the colors in the middle of its four squares.
fn colors_of_squares(content: &str) -> [[u8; 4]; 4] {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let source = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
         width='40' height='10'>{content}</svg>"
    );
    let image_id = load_svg_source(&cache, &key_receiver, &url, source.into_bytes());
    let size = webrender_api::units::DeviceIntSize::new(40, 10);
    let image = loop {
        if let RasterizationResult::Image(image) =
            cache.rasterize_vector_image(image_id, size, None)
        {
            break image;
        }
        handle_pending_key_requests(&cache, &key_receiver);
        std::thread::sleep(Duration::from_millis(10));
    };
    [5, 15, 25, 35].map(|x| {
        let start = (5 * 40 + x) * 4;
        image.pixels.load()[start..start + 4].try_into().unwrap()
    })
}

const NOTHING: [u8; 4] = [0, 0, 0, 0];
const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// `first`, `second` and `third` each show a square and use the next one.
const CIRCLE_OF_THREE: &str = "<defs>\
    <g id='first'><path fill='red' d='M0 0h10v10h-10z'/><use href='#second'/></g>\
    <g id='second'><path fill='lime' d='M10 0h10v10h-10z'/><use xlink:href='#third'/></g>\
    <g id='third'><path fill='blue' d='M20 0h10v10h-10z'/><use href=' #first '/></g>\
    </defs>";

#[test]
fn test_svg_circle_of_uses_loses_only_the_last_use() {
    // Wherever the circle is entered, each of the three is there once.
    for entry in ["first", "second", "third"] {
        let content = format!(
            "{CIRCLE_OF_THREE}<path fill='red' d='M30 0h10v10h-10z'/><use href='#{entry}'/>"
        );
        assert_eq!(
            colors_of_squares(&content),
            [RED, LIME, BLUE, RED],
            "{entry}"
        );
    }
}

#[test]
fn test_svg_circle_of_uses_is_entered_in_two_places() {
    // The second one is drawn over the first, and needs all three of them too.
    let content = format!(
        "{CIRCLE_OF_THREE}<use href='#second'/><path fill='red' d='M0 0h40v10h-40z'/>\
         <use href='#third'/>"
    );
    assert_eq!(colors_of_squares(&content), [RED, LIME, BLUE, RED]);
}

#[test]
fn test_svg_element_that_uses_itself_is_drawn() {
    let content = "<defs><g id='itself'><path fill='red' d='M0 0h10v10h-10z'/>\
                   <use href='#itself' x='10'/></g></defs><use href='#itself' x='20'/>";
    assert_eq!(colors_of_squares(content), [NOTHING, NOTHING, RED, NOTHING]);
}

#[test]
fn test_svg_use_of_an_element_around_the_way_to_it_closes_a_circle() {
    // The way goes over `inner`, so `outer`, which has `inner` in it, cannot be used again.
    // That is so too if `inner` is itself used in the circle.
    for use_of_inner in ["", "<use href='#inner'/>"] {
        let content = format!(
            "<defs><g id='outer'><path fill='red' d='M0 0h10v10h-10z'/>\
             <g id='inner'><path fill='lime' d='M10 0h10v10h-10z'/>\
             <use href='#back'/></g></g>\
             <g id='back'><path fill='blue' d='M20 0h10v10h-10z'/>\
             <use href='#outer'/>{use_of_inner}</g></defs><use href='#inner'/>"
        );
        assert_eq!(
            colors_of_squares(&content),
            [NOTHING, LIME, BLUE, NOTHING],
            "{use_of_inner}"
        );
    }
}

#[test]
fn test_svg_circle_of_uses_keeps_the_rest_of_the_document() {
    // What a new source has to keep: styles, gradients, entities and characters with a meaning.
    // The id of the first copy is taken.
    let content = "<style>g > .lime { fill: lime }</style><defs>\
                   <linearGradient id='circle-0'><stop stop-color='blue'/></linearGradient>\
                   <g id='one'><path class='lime' d='M0 0h10v10h-10z'/><use href='#two'/></g>\
                   <g id='two'><path fill='url(#circle-0)' d='M10 0h10v10h-10z'/>\
                   <text>&lt;&amp;&quot;</text><use href='#one'/></g></defs>\
                   <use href='#one'/><use href='#two' x='20'/>";
    assert_eq!(colors_of_squares(content), [LIME, BLUE, LIME, BLUE]);
}

#[test]
fn test_svg_with_very_many_ways_through_its_circles_comes_to_an_end() {
    // Each element uses all of them.
    let svg = |number: usize| {
        let uses: String = (0..number)
            .map(|i| format!("<use href='#g{i}'/>"))
            .collect();
        let elements: String = (0..number)
            .map(|i| format!("<g id='g{i}'>{uses}</g>"))
            .collect();
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='10'>\
             <defs>{elements}</defs><use href='#g0'/></svg>"
        )
        .into_bytes()
    };
    // The source without circles is small enough, but its uses are too much work for `usvg`.
    assert!(!is_svg_shown(&svg(12)));
    // There are more ways through these than atoms, so `usvg` gets the original. It leaves out
    // each `<use>` of an element that uses itself, which are all of them here.
    assert!(is_svg_shown(&svg(40)));
}

/// An SVG with this content and a circle that only `svg_circles.rs` can take out: without its new
/// source, the drawing is not shown.
fn svg_with_circle(content: &str) -> Vec<u8> {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
         width='40' height='10'>{CIRCLE_OF_THREE}<use href='#first'/>{content}</svg>"
    )
    .into_bytes()
}

#[test]
fn test_svg_circle_does_not_multiply_a_long_namespace() {
    // Without the prefix, each of the elements has the whole address.
    let svg = |address: usize, elements: usize| {
        svg_with_circle(&format!(
            "<g xmlns:p='{}'>{}</g>",
            "u".repeat(address),
            "<p:a/>".repeat(elements)
        ))
    };
    assert!(is_svg_shown(&svg(100, 100)));
    // 63 kB that would become 30 MB.
    assert!(!is_svg_shown(&svg(3_000, 10_000)));
}

#[test]
fn test_svg_circle_does_not_multiply_escaped_characters() {
    let svg = |marks: usize| svg_with_circle(&format!("<desc>{}</desc>", "\"".repeat(marks)));
    assert!(is_svg_shown(&svg(1_000)));
    // 3 MB that would become 18 MB.
    assert!(!is_svg_shown(&svg(3_000_000)));
}

#[test]
fn test_svg_with_too_many_uses_deep_inside_of_a_circle_is_broken() {
    // All 450 elements around a `<use>` are used, and are kept for it.
    let svg = |uses: usize| {
        let elements: String = (0..450).map(|i| format!("<g id='g{i}'>")).collect();
        let uses_of_all: String = (0..450).map(|i| format!("<use href='#g{i}'/>")).collect();
        svg_with_circle(&format!(
            "{elements}{uses_of_all}{}{}",
            "<use href='#g0'/>".repeat(uses),
            "</g>".repeat(450)
        ))
    };
    assert!(is_svg_shown(&svg(500)));
    assert!(!is_svg_shown(&svg(2_500)));
}

#[test]
fn test_svg_with_a_circle_has_the_limit_of_the_work_too() {
    // Each use is as much work as the path has bytes, 160 kB. The limit is about 100 million.
    let path = format!("<path id='long' d='M0 0{}'/>", "l1 1".repeat(40_000));
    let svg = |uses: usize| {
        let uses = "<use href='#long'/>".repeat(uses);
        svg_with_circle(&format!("<defs>{path}</defs>{uses}"))
    };
    assert!(is_svg_shown(&svg(100)));
    assert!(!is_svg_shown(&svg(1_000)));
}

/// Load an SVG at `url`, and wait until it is there.
fn load_svg(
    cache: &Arc<dyn ImageCache>,
    key_receiver: &Receiver<u32>,
    url: &ServoUrl,
) -> PendingImageId {
    load_svg_source(cache, key_receiver, url, svg_image_bytes())
}

/// Load an SVG with this source at `url`, and wait until it is there.
fn load_svg_source(
    cache: &Arc<dyn ImageCache>,
    key_receiver: &Receiver<u32>,
    url: &ServoUrl,
    source: Vec<u8>,
) -> PendingImageId {
    let id = request_svg(cache, url, source);
    loop {
        handle_pending_key_requests(cache, key_receiver);
        if cache.get_image(url.clone(), mock_origin(), None).is_some() {
            return id;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Give the cache an SVG with this source at `url`.
fn request_svg(cache: &Arc<dyn ImageCache>, url: &ServoUrl, source: Vec<u8>) -> PendingImageId {
    let ImageCacheResult::ReadyForRequest(id) =
        cache.get_cached_image_status(url.clone(), &mock_origin(), None)
    else {
        panic!("Expected ReadyForRequest");
    };
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(
            create_request_id(),
            Ok(create_test_metadata(Some(mime::IMAGE_SVG))),
        ),
    );
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), source.into()),
    );
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    );
    id
}

/// Rasterize an SVG for the inline SVG with the given id, and wait until that is done.
fn rasterize_svg(
    cache: &Arc<dyn ImageCache>,
    key_receiver: &Receiver<u32>,
    image_id: PendingImageId,
    svg_id: Uuid,
) {
    let size = webrender_api::units::DeviceIntSize::new(100, 100);
    while !matches!(
        cache.rasterize_vector_image(image_id, size, Some(svg_id)),
        RasterizationResult::Image(_)
    ) {
        handle_pending_key_requests(cache, key_receiver);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn test_inline_svg_picture_stays_while_another_svg_shows_it() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let origin = mock_origin();
    let size = webrender_api::units::DeviceIntSize::new(100, 100);
    let (first, second) = (Uuid::from_u128(1), Uuid::from_u128(2));

    let image_id = load_svg(&cache, &key_receiver, &url);
    rasterize_svg(&cache, &key_receiver, image_id, first);
    // The picture is ready by now, so the second one starts no work of its own.
    rasterize_svg(&cache, &key_receiver, image_id, second);

    assert!(!cache.evict_inline_svg_picture(&url, &origin, &first));
    assert!(cache.get_image(url.clone(), origin.clone(), None).is_some());
    assert!(matches!(
        cache.rasterize_vector_image(image_id, size, Some(second)),
        RasterizationResult::Image(_)
    ));

    assert!(cache.evict_inline_svg_picture(&url, &origin, &second));
    assert!(cache.get_image(url.clone(), origin.clone(), None).is_none());
    assert!(matches!(
        cache.rasterize_vector_image(image_id, size, None),
        RasterizationResult::InvalidSvgParameters
    ));
}

#[test]
fn test_inline_svg_keeps_its_picture_while_it_gets_a_new_one() {
    let (cache, key_receiver) = create_test_image_cache();
    let old_url = ServoUrl::parse("http://example.com/old.svg").unwrap();
    let new_url = ServoUrl::parse("http://example.com/new.svg").unwrap();
    let size = webrender_api::units::DeviceIntSize::new(100, 100);
    let svg_id = Uuid::from_u128(1);

    let old_id = load_svg(&cache, &key_receiver, &old_url);
    rasterize_svg(&cache, &key_receiver, old_id, svg_id);
    let new_id = load_svg(&cache, &key_receiver, &new_url);
    rasterize_svg(&cache, &key_receiver, new_id, svg_id);

    assert!(matches!(
        cache.rasterize_vector_image(old_id, size, Some(svg_id)),
        RasterizationResult::Image(_)
    ));
    assert!(cache.evict_inline_svg_picture(&old_url, &mock_origin(), &svg_id));
    assert!(matches!(
        cache.rasterize_vector_image(new_id, size, Some(svg_id)),
        RasterizationResult::Image(_)
    ));
}

#[test]
fn test_evicted_inline_svg_picture_ends_the_wait_for_it() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let size = webrender_api::units::DeviceIntSize::new(100, 100);
    let svg_id = Uuid::from_u128(1);

    let image_id = load_svg(&cache, &key_receiver, &url);
    // This cannot end by itself, because nobody answers the request for image keys.
    assert!(matches!(
        cache.rasterize_vector_image(image_id, size, Some(svg_id)),
        RasterizationResult::PendingRasterization
    ));
    let (sender, receiver) = unbounded();
    cache.add_rasterization_complete_listener(
        TEST_PIPELINE_ID,
        image_id,
        size,
        Box::new(move |message| {
            if let ImageCacheResponseMessage::VectorImageRasterizationComplete(response) = message {
                let _ = sender.send((response.image_id, response.requested_size));
            }
        }),
    );
    assert!(receiver.try_recv().is_err());

    assert!(cache.evict_inline_svg_picture(&url, &mock_origin(), &svg_id));
    assert_eq!(receiver.try_recv(), Ok((image_id, size)));
}

#[test]
fn test_failed_rasterization_ends_the_wait_for_it() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let image_id = load_svg(&cache, &key_receiver, &url);
    let size = SIZE_THAT_PANICS;

    let (sender, receiver) = unbounded();
    let listen = |name: &'static str| {
        let sender = sender.clone();
        cache.add_rasterization_complete_listener(
            TEST_PIPELINE_ID,
            image_id,
            size,
            Box::new(move |message| {
                if let ImageCacheResponseMessage::VectorImageRasterizationComplete(response) =
                    message
                {
                    let _ = sender.send((name, response.image_id, response.requested_size));
                }
            }),
        );
    };

    // Every thread of the pool is busy until the first listener is there.
    let (release, busy) = unbounded::<()>();
    for _ in 0..256 {
        let busy = busy.clone();
        ThreadPool::global().spawn(move || {
            let _ = busy.recv();
        });
    }
    assert!(matches!(
        cache.rasterize_vector_image(image_id, size, None),
        RasterizationResult::PendingRasterization
    ));
    listen("before");
    assert!(receiver.try_recv().is_err());
    drop(release);
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(10)),
        Ok(("before", image_id, size))
    );

    listen("after");
    assert_eq!(receiver.try_recv(), Ok(("after", image_id, size)));
    assert!(receiver.try_recv().is_err());
    assert!(matches!(
        cache.rasterize_vector_image(image_id, size, None),
        RasterizationResult::InvalidSvgParameters
    ));
}

#[test]
fn test_listener_for_an_unknown_rasterization_does_not_wait() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let image_id = load_svg(&cache, &key_receiver, &url);

    // The image is known, and nobody has asked for this size of it.
    let (sender, receiver) = unbounded();
    cache.add_rasterization_complete_listener(
        TEST_PIPELINE_ID,
        image_id,
        webrender_api::units::DeviceIntSize::new(100, 100),
        Box::new(move |_| {
            let _ = sender.send(());
        }),
    );
    assert_eq!(receiver.try_recv(), Ok(()));
}

#[test]
fn test_svg_rasterize_zero_size_fallback() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let origin = mock_origin();

    let id = match cache.get_cached_image_status(url.clone(), &origin, None) {
        ImageCacheResult::ReadyForRequest(id) => id,
        _ => panic!("Expected ReadyForRequest"),
    };

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponse(
            create_request_id(),
            Ok(create_test_metadata(Some(mime::IMAGE_SVG))),
        ),
    );

    let svg_bytes = svg_image_bytes();
    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseChunk(create_request_id(), svg_bytes.into()),
    );

    cache.notify_pending_response(
        id,
        FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
    );

    let vec_img = loop {
        handle_pending_key_requests(&cache, &key_receiver);
        std::thread::sleep(std::time::Duration::from_millis(10));
        let result = cache.get_cached_image_status(url.clone(), &origin, None);
        let ImageCacheResult::Available(ImageOrMetadataAvailable::ImageAvailable { image, .. }) =
            result
        else {
            continue;
        };

        let net_traits::image_cache::Image::Vector(vec_img) = image else {
            panic!("Expected vector image");
        };
        break vec_img;
    };

    let size = webrender_api::units::DeviceIntSize::new(0, 100);
    assert!(matches!(
        cache.rasterize_vector_image(vec_img.id, size, None),
        RasterizationResult::PendingRasterization
    ));
    let size = webrender_api::units::DeviceIntSize::new(100, 0);
    assert!(matches!(
        cache.rasterize_vector_image(vec_img.id, size, None),
        RasterizationResult::PendingRasterization
    ));
    let size = webrender_api::units::DeviceIntSize::new(0, 0);
    assert!(matches!(
        cache.rasterize_vector_image(vec_img.id, size, None),
        RasterizationResult::PendingRasterization
    ));

    assert!(matches!(
        cache.rasterize_vector_image(net_traits::image_cache::PendingImageId(99999), size, None),
        RasterizationResult::InvalidSvgParameters
    ));
}

/// Many half-transparent groups, each on a layer of its own. This is little work for a small
/// picture and very much for a large one.
fn svg_with_layers() -> Vec<u8> {
    let shapes = r#"<rect width="10" height="10"/><rect width="9" height="9"/>"#;
    svg(
        "",
        &format!(r#"<g opacity="0.5">{shapes}</g>"#).repeat(1_000),
    )
}

/// Rasterize the picture at this size. Returns how large the result is, whether it shows anything,
/// and the messages for the page's console.
fn rasterize(
    cache: &Arc<dyn ImageCache>,
    image_id: PendingImageId,
    side: i32,
) -> (u32, bool, Vec<String>) {
    let size = webrender_api::units::DeviceIntSize::new(side, side);
    let messages = || {
        let (sender, receiver) = unbounded();
        // Two nodes can wait for the same picture.
        for _ in 0..2 {
            let sender = sender.clone();
            cache.add_rasterization_complete_listener(
                TEST_PIPELINE_ID,
                image_id,
                size,
                Box::new(move |message| {
                    if let ImageCacheResponseMessage::VectorImageRasterizationComplete(response) =
                        message
                    {
                        let _ = sender.send(response.refusal);
                    }
                }),
            );
        }
        (0..2)
            .filter_map(|_| receiver.recv_timeout(Duration::from_secs(60)).unwrap())
            .collect::<Vec<_>>()
    };

    assert!(matches!(
        cache.rasterize_vector_image(image_id, size, None),
        RasterizationResult::PendingRasterization
    ));
    let mut refusals = messages();
    // Whoever asks later does not get the message again.
    refusals.extend(messages());
    let RasterizationResult::Image(image) = cache.rasterize_vector_image(image_id, size, None)
    else {
        panic!("Expected an image");
    };
    let is_shown = image.pixels.load().iter().any(|byte| *byte != 0);
    (image.metadata.width, is_shown, refusals)
}

#[test]
fn test_svg_that_is_too_much_work_to_draw_is_transparent() {
    let (cache, image) = load_svg_image(svg_with_layers());
    // So that no rasterization has to wait for a key.
    let keys = (0..10).map(|key| ImageKey::new(webrender_api::IdNamespace(42), key));
    cache.dispatch_fill_key_cache_with_batch_of_keys(keys.collect());

    assert_eq!(rasterize(&cache, image.id, 100), (100, true, vec![]));

    let (width, is_shown, refusals) = rasterize(&cache, image.id, 4_000);
    assert_eq!((width, is_shown), (1, false));
    let [refusal] = refusals.as_slice() else {
        panic!("Expected one message: {refusals:?}");
    };
    assert!(refusal.contains("http://example.com/image.svg is not shown at 4000 x 4000"));

    // Another size is counted again, but the console has one message for each picture.
    assert_eq!(rasterize(&cache, image.id, 5_000), (1, false, vec![]));
    assert_eq!(rasterize(&cache, image.id, 200), (200, true, vec![]));
    assert_eq!(cache.number_of_rasterize_tasks(), 0);
}

/// A part of an inline SVG that draws a rectangle of 32 by 64 at 16, 32 in a picture of 128 by 128.
const SVG_PART: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" data-svg-part="">"#,
    r#"<rect x="16" y="32" width="32" height="64" fill="red"/></svg>"#,
);

fn wait_for_raster(
    cache: &Arc<dyn ImageCache>,
    key_receiver: &Receiver<u32>,
    image_id: PendingImageId,
    size: DeviceIntSize,
    svg_id: Uuid,
) -> RasterImage {
    loop {
        match cache.rasterize_vector_image(image_id, size, Some(svg_id)) {
            RasterizationResult::Image(image) => return image,
            RasterizationResult::InvalidSvgParameters => panic!("The picture was refused"),
            RasterizationResult::PendingRasterization => {},
        }
        handle_pending_key_requests(cache, key_receiver);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn test_part_of_inline_svg_is_rasterized_only_where_it_has_something() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/part.svg").unwrap();
    let image_id = load_svg_source(&cache, &key_receiver, &url, SVG_PART.into());
    let image = wait_for_raster(
        &cache,
        &key_receiver,
        image_id,
        DeviceIntSize::new(256, 256),
        Uuid::from_u128(1),
    );
    // Twice the rectangle, and one pixel more on each side.
    assert_eq!((image.metadata.width, image.metadata.height), (66, 130));
    let pixel = |x: usize, y: usize| image.pixels.load()[(y * 66 + x) * 4 + 3];
    assert_eq!(
        (pixel(0, 0), pixel(1, 1), pixel(64, 128), pixel(65, 129)),
        (0, 255, 255, 0)
    );
}

#[test]
fn test_inline_svg_pictures_of_a_page_have_a_bound() {
    let (cache, key_receiver) = create_test_image_cache();
    let url = ServoUrl::parse("http://example.com/image.svg").unwrap();
    let image_id = load_svg(&cache, &key_receiver, &url);
    let (first, second) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let size = |width| DeviceIntSize::new(width, 10);
    cache.set_max_inline_svg_area(1500);

    wait_for_raster(&cache, &key_receiver, image_id, size(100), first);
    // There is no room beside what the first one shows.
    assert!(matches!(
        cache.rasterize_vector_image(image_id, size(90), Some(second)),
        RasterizationResult::InvalidSvgParameters
    ));
    // The same picture takes no more room.
    wait_for_raster(&cache, &key_receiver, image_id, size(100), second);
    // While one of them shows it, it stays.
    assert!(matches!(
        cache.rasterize_vector_image(image_id, size(90), Some(second)),
        RasterizationResult::InvalidSvgParameters
    ));
    // Nobody shows the old size any more, so it makes room for the new one.
    wait_for_raster(&cache, &key_receiver, image_id, size(90), first);
    wait_for_raster(&cache, &key_receiver, image_id, size(91), first);
}

#[test]
fn test_evicted_inline_svg_picture_gives_its_room_back() {
    let (cache, key_receiver) = create_test_image_cache();
    let old_url = ServoUrl::parse("http://example.com/old.svg").unwrap();
    let new_url = ServoUrl::parse("http://example.com/new.svg").unwrap();
    let size = DeviceIntSize::new(100, 10);
    let svg_id = Uuid::from_u128(1);
    cache.set_max_inline_svg_area(1000);

    let old_id = load_svg(&cache, &key_receiver, &old_url);
    wait_for_raster(&cache, &key_receiver, old_id, size, svg_id);
    let new_id = load_svg(&cache, &key_receiver, &new_url);
    assert!(matches!(
        cache.rasterize_vector_image(new_id, size, Some(svg_id)),
        RasterizationResult::InvalidSvgParameters
    ));
    assert!(cache.evict_inline_svg_picture(&old_url, &mock_origin(), &svg_id));
    wait_for_raster(&cache, &key_receiver, new_id, size, svg_id);
}

/// What painting is told.
enum Told {
    Image {
        width: i32,
        pixels: Vec<u8>,
        is_new: bool,
    },
    Frame,
}

/// A decoder whose pictures the source names: `width frames`. A pixel's red is its column.
struct NamedSizeCodec;

impl ImageCodec for NamedSizeCodec {
    fn decode_image(&self, buffer: &[u8]) -> Option<DecodedRasterImage> {
        let mut words = std::str::from_utf8(buffer).ok()?.split(' ');
        let width: u32 = words.next()?.parse().ok()?;
        let count: usize = words.next()?.parse().ok()?;
        let frame: Vec<u8> = (0..width * width)
            .flat_map(|pixel| [(pixel % width) as u8, 0, 0, 255])
            .collect();
        let frames = (0..count)
            .map(|n| ImageFrame {
                delay: (count > 1).then_some(Duration::from_millis(100)),
                byte_range: n * frame.len()..(n + 1) * frame.len(),
                width,
                height: width,
            })
            .collect();
        Some(DecodedRasterImage {
            metadata: ImageMetadata {
                width,
                height: width,
            },
            format: PixelFormat::RGBA8,
            bytes: frame.repeat(count),
            frames,
            is_opaque: true,
            loop_count: None,
        })
    }
}

struct Pictures {
    cache: Arc<dyn ImageCache>,
    keys: Receiver<u32>,
    told: Receiver<Told>,
    next_key: std::cell::Cell<u32>,
}

impl Pictures {
    fn new() -> Self {
        let (key_sender, keys) = unbounded();
        let (sender, told) = unbounded();
        let paint_api =
            CrossProcessPaintApi::dummy_with_callback(Some(Box::new(
                move |message| match message {
                    PaintMessage::GenerateImageKeysForPipeline(_, _, waiting) => {
                        let _ = key_sender.send(waiting);
                    },
                    PaintMessage::UpdateImages(_, updates) => {
                        for update in updates {
                            let (descriptor, data, is_new) = match update {
                                ImageUpdate::AddImage(_, descriptor, data, _) => {
                                    (descriptor, data, true)
                                },
                                ImageUpdate::UpdateImage(_, descriptor, data, _) => {
                                    (descriptor, data, false)
                                },
                                _ => continue,
                            };
                            let SerializableImageData::Raw(memory) = data else {
                                continue;
                            };
                            let _ = sender.send(Told::Image {
                                width: descriptor.size.width,
                                pixels: memory.to_vec(),
                                is_new,
                            });
                        }
                    },
                    PaintMessage::GenerateFrame(_) => {
                        let _ = sender.send(Told::Frame);
                    },
                    _ => {},
                },
            )));
        let factory =
            ImageCacheFactoryImpl::new(Arc::new(NamedSizeCodec), ResourceBytes::from_vec(vec![]));
        let cache = factory.create(
            TEST_WEBVIEW_ID,
            TEST_PIPELINE_ID,
            &paint_api,
            Arc::new(DummyFontResolver::new()),
        );
        Pictures {
            cache,
            keys,
            told,
            next_key: Default::default(),
        }
    }

    fn load(&self, name: &str, source: &str) -> Arc<RasterImage> {
        let url = ServoUrl::parse(&format!("http://example.com/{name}")).unwrap();
        let origin = mock_origin();
        let ImageCacheResult::ReadyForRequest(id) =
            self.cache
                .get_cached_image_status(url.clone(), &origin, None)
        else {
            panic!("Expected ReadyForRequest");
        };
        for response in [
            FetchResponseMsg::ProcessResponse(create_request_id(), Ok(create_test_metadata(None))),
            FetchResponseMsg::ProcessResponseChunk(
                create_request_id(),
                source.as_bytes().to_vec().into(),
            ),
            FetchResponseMsg::ProcessResponseEOF(create_request_id(), Ok(()), create_timing()),
        ] {
            self.cache.notify_pending_response(id, response);
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            while let Ok(waiting) = self.keys.try_recv() {
                let first = self.next_key.get();
                let count = image_keys_in_a_batch(waiting, 10) as u32;
                self.next_key.set(first + count);
                let keys = (first..first + count)
                    .map(|i| ImageKey::new(webrender_api::IdNamespace(42), i));
                self.cache
                    .dispatch_fill_key_cache_with_batch_of_keys(keys.collect());
            }
            if let Some(image) = self.cache.get_image(url.clone(), origin.clone(), None) {
                return image.as_raster_image().expect("a raster image");
            }
            assert!(Instant::now() < deadline, "the picture was not loaded");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The next change of an image that painting has.
    fn update(&self) -> (i32, Vec<u8>) {
        loop {
            match self.told.recv_timeout(Duration::from_secs(30)) {
                Ok(Told::Image {
                    width,
                    pixels,
                    is_new: false,
                }) => return (width, pixels),
                Ok(_) => {},
                Err(error) => panic!("painting was told of no change: {error}"),
            }
        }
    }

    fn wait_for_released(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.cache.number_of_released_pictures() != count {
            assert!(Instant::now() < deadline, "not {count} pictures given back");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn hide_for_long(&self) {
        let hidden_since = self.cache.set_hidden(true);
        self.cache.release_pictures(hidden_since);
    }
}

#[test]
fn test_pictures_of_a_hidden_page_are_given_back_and_restored() {
    let pictures = Pictures::new();
    let image = pictures.load("large", "256 1");
    let decoded = image.pixels.load();

    pictures.hide_for_long();
    let (width, preview) = pictures.update();
    assert_eq!((width, preview.len()), (32, 32 * 32 * 4));
    // The mean of the columns 0 to 7, and of 8 to 15.
    assert_eq!(&preview[..8], &[3, 0, 0, 255, 11, 0, 0, 255]);
    assert!(!image.pixels.is_held());
    assert_eq!((image.metadata.width, image.metadata.height), (256, 256));
    // A screenshot of a hidden page changes nothing.
    assert!(!pictures.cache.restore_pictures_now());
    assert_eq!(pictures.cache.number_of_released_pictures(), 1);

    pictures.cache.set_hidden(false);
    let (width, restored) = pictures.update();
    assert_eq!(width, 256);
    assert!(restored == *decoded);
    assert_eq!(pictures.cache.number_of_released_pictures(), 0);
    assert!(matches!(
        pictures.told.recv_timeout(Duration::from_secs(30)),
        Ok(Told::Frame)
    ));
}

#[test]
fn test_pixels_read_while_given_back_are_as_before() {
    let pictures = Pictures::new();
    let image = pictures.load("large", "256 1");
    let decoded = image.pixels.load();
    pictures.hide_for_long();
    pictures.wait_for_released(1);

    assert!(image.as_snapshot().as_raw_bytes() == decoded.as_slice());
}

#[test]
fn test_pictures_are_whole_at_once_for_a_screenshot() {
    let pictures = Pictures::new();
    pictures.load("large", "256 1");
    pictures.hide_for_long();
    pictures.wait_for_released(1);
    pictures.update();

    pictures.cache.set_hidden(false);
    assert!(pictures.cache.restore_pictures_now());
    assert_eq!(pictures.cache.number_of_released_pictures(), 0);
    assert_eq!(pictures.update().0, 256);
    assert!(!pictures.cache.restore_pictures_now());
}

#[test]
fn test_a_screenshot_is_told_of_pictures_that_came_back_before_it() {
    let pictures = Pictures::new();
    pictures.load("large", "256 1");
    pictures.hide_for_long();
    pictures.wait_for_released(1);

    pictures.cache.set_hidden(false);
    pictures.wait_for_released(0);
    assert!(pictures.cache.restore_pictures_now());
}

#[test]
fn test_page_shown_again_in_time_keeps_its_pictures() {
    let pictures = Pictures::new();
    let image = pictures.load("large", "256 1");
    let hidden_since = pictures.cache.set_hidden(true);
    pictures.cache.set_hidden(false);
    pictures.cache.release_pictures(hidden_since);
    // Nothing says when work that does nothing is done.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(pictures.cache.number_of_released_pictures(), 0);
    assert!(image.pixels.is_held());
}

#[test]
fn test_small_and_animated_pictures_stay() {
    let pictures = Pictures::new();
    let small = pictures.load("small", "64 1");
    let animated = pictures.load("animated", "256 2");
    let large = pictures.load("large", "256 1");
    pictures.hide_for_long();
    pictures.wait_for_released(1);
    // The pictures are taken one after another: give the others their time.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(pictures.cache.number_of_released_pictures(), 1);
    assert!(small.pixels.is_held());
    assert!(animated.pixels.is_held());
    assert!(!large.pixels.is_held());
}

#[test]
fn test_picture_that_arrives_on_a_hidden_page_is_given_back() {
    let pictures = Pictures::new();
    pictures.load("first", "256 1");
    pictures.hide_for_long();
    pictures.wait_for_released(1);

    let second = pictures.load("second", "256 1");
    pictures.wait_for_released(2);
    assert!(!second.pixels.is_held());
}
