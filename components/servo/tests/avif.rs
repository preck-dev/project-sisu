// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Pictures in AVIF are shown, and a `<source>` with them is taken, in a build that may decode
//! AV1 in the process of a page. In any other build neither is
//! (`docs/design/media-rust.md`, "The gate").

use std::fmt::Write;
use std::rc::Rc;

use servo::{JSValue, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

/// 64 by 48 pixels, red above left.
const AVIF: &[u8] = include_bytes!("../../media/decoders/av1/testdata/still.avif");

#[test]
fn test_avif_is_shown_only_where_av1_may_be_decoded() {
    let mut avif = "data:image/avif,".to_owned();
    for byte in AVIF {
        write!(avif, "%{byte:02x}").expect("A string takes everything");
    }
    let page = format!(
        "<!DOCTYPE html><img src='{avif}'><picture><source type='image/avif' srcset='{avif}'>\
         <img src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='10' \
         height='10'/>\"></picture>"
    );
    let url = format!("data:text/html,{}", page.replace('%', "%25"));
    let url = Url::parse(&url).expect("A URL");

    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let read = "(() => { const [alone, chosen] = document.images; \
        const context = document.createElement('canvas').getContext('2d'); \
        if (alone.naturalWidth) context.drawImage(alone, 0, 0); \
        const [red, green, blue, alpha] = context.getImageData(8, 8, 1, 1).data; \
        const isRed = red > 245 && green < 10 && blue < 10 && alpha == 255; \
        return `${alone.complete} ${alone.naturalWidth} ${isRed} ${chosen.naturalWidth}`; })()";
    let expected = if cfg!(feature = "media-video-in-page-process") {
        "true 64 true 64"
    } else {
        "true 0 false 10"
    };
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), read),
        Ok(JSValue::String(expected.into()))
    );
}
