// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A `ResizeObserver` on the `<foreignObject>` of an inline SVG, and one on the HTML in it, hear
//! of a new `width` or `height`, whether an attribute or a style sets it (issue #2410).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use servo::{JSValue, WebViewBuilder};
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript,
    show_webview_and_wait_for_rendering_to_be_ready,
};

tests![test_resize_observers_hear_of_a_new_size_of_a_foreign_object];

/// One SVG after the other: each change is made in a frame after the first notifications, and
/// nothing but the observers asks for a size, so no query lays the page out for them. The sizes
/// that both observers heard of last are told for the first change that is still missing after a
/// while.
const PAGE: &str = "<style>.wide { width: 200px }</style><body><script>\
  const changes = [\
    ['width attribute', f => f.setAttribute('width', '200'), '200x20'],\
    ['height attribute', f => f.setAttribute('height', '200'), '100x200'],\
    ['width style', f => f.style.width = '200px', '200x20'],\
    ['height style', f => f.style.height = '200px', '100x200'],\
    ['width of a style sheet', f => f.classList.add('wide'), '200x20'],\
    ['percentage', f => f.style.width = '40%25', '200x20'],\
  ];\
  async function run([name, change, expected]) {\
    document.body.innerHTML = `<svg width='500' height='300'>\
      <foreignObject width='100' height='20'><p style='margin:0; height:100%25'>text</p>\
      </foreignObject></svg>`;\
    const object = document.querySelector('foreignObject');\
    const heard = [];\
    let changed = false;\
    await new Promise(resolve => {\
      const timeout = setTimeout(resolve, 5000);\
      [object, object.firstElementChild].forEach((element, i) => {\
        new ResizeObserver(([entry]) => {\
          heard[i] = `${entry.contentRect.width}x${entry.contentRect.height}`;\
          if (!changed && heard[0] && heard[1]) {\
            changed = true;\
            requestAnimationFrame(() => change(object));\
          }\
          if (heard[0] === expected && heard[1] === expected) {\
            clearTimeout(timeout);\
            resolve();\
          }\
        }).observe(element);\
      });\
    });\
    return heard.join() === `${expected},${expected}` ? '' : `${name}: ${heard.join()}; `;\
  }\
  (async () => {\
    let missed = '';\
    for (const change of changes) if ((missed = await run(change))) break;\
    window.missed = missed;\
  })();\
</script>";

fn test_resize_observers_hear_of_a_new_size_of_a_foreign_object() {
    let servo_test = ServoTest::new();
    // The page stops at the first change that it misses, after 5 seconds, so that a failure says
    // which one before the test runner ends the test.
    servo_test.set_deadline(Duration::from_secs(15));
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let url = Url::parse(&format!("data:text/html,<!DOCTYPE html>{PAGE}")).unwrap();
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate.clone())
        .url(url)
        .build();
    show_webview_and_wait_for_rendering_to_be_ready(&servo_test, &webview, &delegate);

    let missed = RefCell::new(None);
    servo_test.spin_for(
        || "the page to have made its changes".to_owned(),
        || {
            let answer = evaluate_javascript(&servo_test, webview.clone(), "window.missed ?? null");
            if let Ok(JSValue::String(answer)) = answer {
                *missed.borrow_mut() = Some(answer);
            }
            missed.borrow().is_none()
        },
    );
    assert_eq!(missed.borrow().as_deref(), Some(""));
}
