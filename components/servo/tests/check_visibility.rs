// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Element.checkVisibility` (issue #2789).

use std::rc::Rc;

use http_body_util::combinators::BoxBody;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Request as HyperRequest, Response as HyperResponse};
use net::test_util::{make_body, make_server};
use servo::{JSValue, WebViewBuilder};

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

const PAGE: &str = r#"<!DOCTYPE html>
<div id=plain>text</div>
<div id=none style="display:none"><p id=in_none>text</p></div>
<div id=contents style="display:contents"><p id=in_contents>text</p></div>
<div id=hidden style="visibility:hidden">text<p id=shown_again style="visibility:visible">a</p></div>
<div id=clear style="opacity:0"><p id=in_clear>text</p></div>
<div id=host style="opacity:0"><span id=slotted>text</span></div>
<div id=bare_host><span id=unslotted>text</span></div>
<details><summary>more</summary><p id=closed>text</p></details>
<svg width=20 height=20><g id=group><rect id=rect width=5 height=5 /></g>
<g style="display:none"><rect id=rect_none width=5 height=5 /></g></svg>
<script>
host.attachShadow({mode: 'open'}).innerHTML = '<slot></slot>';
bare_host.attachShadow({mode: 'open'});
</script>"#;

/// Gives each answer that is not the one of the standard.
const CHECK: &str = r#"(() => {
    const wrong = [];
    const expect = (answer, element, options) => {
        if (element.checkVisibility(options) !== answer)
            wrong.push(`${element.id || element.tagName} ${JSON.stringify(options) || ''}`);
    };
    const get = (id) => document.getElementById(id);
    for (const id of ['plain', 'in_contents', 'hidden', 'shown_again', 'clear', 'in_clear',
                      'slotted', 'group', 'rect'])
        expect(true, get(id));
    for (const id of ['none', 'in_none', 'contents', 'unslotted', 'closed', 'rect_none'])
        expect(false, get(id));
    for (const option of ['visibilityProperty', 'checkVisibilityCSS']) {
        expect(false, get('hidden'), {[option]: true});
        expect(true, get('shown_again'), {[option]: true});
        expect(true, get('clear'), {[option]: true});
    }
    for (const option of ['opacityProperty', 'checkOpacity']) {
        for (const id of ['clear', 'in_clear', 'slotted'])
            expect(false, get(id), {[option]: true});
        expect(true, get('hidden'), {[option]: true});
    }
    expect(true, get('plain'), {contentVisibilityAuto: true});
    expect(false, document.createElement('div'));
    // A change of style is seen at once.
    get('plain').style.display = 'none';
    expect(false, get('plain'));
    get('none').style.display = 'block';
    expect(true, get('in_none'));
    return wrong.join('; ');
})()"#;

#[test]
fn test_check_visibility() {
    // The engine comes first: it starts the network's runtime itself.
    let servo_test = ServoTest::new();
    let (_server, url) = make_server(
        |_: HyperRequest<Incoming>, response: &mut HyperResponse<BoxBody<Bytes, hyper::Error>>| {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
            *response.body_mut() = make_body(PAGE.as_bytes().to_vec());
        },
    );
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .url(url.url().into_url())
        .build();

    assert_eq!(
        evaluate_javascript(&servo_test, webview, CHECK),
        Ok(JSValue::String(String::new()))
    );
}
