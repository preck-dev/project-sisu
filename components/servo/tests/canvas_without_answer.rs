/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A script whose canvas or WebGL thread takes and answers nothing (issue #2327): each read-back
//! gives an empty result or the error that the standard names, and the page goes on.
//! `ServoTestUtils.cutOffDrawingThreads()` refuses every send from then on.
use std::rc::Rc;

use servo::{JSValue, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

const PAGE: &str = "data:text/html,<canvas id=c width=4 height=4></canvas>";

/// Runs `script` in a page of its own and returns the string that it gives.
fn run(script: &str) -> String {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.dom_servo_helpers_enabled = true;
        preferences.dom_offscreen_canvas_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .delegate(delegate)
        .url(Url::parse(PAGE).expect("an address"))
        .build();
    match evaluate_javascript(&servo_test, webview, script) {
        Ok(JSValue::String(said)) => said,
        other => panic!("the script did not give a string: {other:?}"),
    }
}

#[test]
fn a_2d_read_back_without_an_answer_is_empty() {
    let said = run(r#"
(() => {
  const context = c.getContext('2d');
  context.fillStyle = 'red';
  context.fillRect(0, 0, 4, 4);
  const offscreen = new OffscreenCanvas(4, 4).getContext('2d');
  const pixel = () => context.getImageData(0, 0, 1, 1).data.join();
  const before = pixel();
  ServoTestUtils.cutOffDrawingThreads();
  context.fillRect(0, 0, 4, 4);
  context.drawImage(offscreen.canvas, 0, 0);
  offscreen.drawImage(c, 0, 0);
  const other = document.createElement('canvas');
  other.getContext('2d').drawImage(c, 0, 0);
  const after = pixel();
  const url = c.toDataURL();
  c.width = 8;
  context.fillRect(0, 0, 4, 4);
  return [before, after, url, pixel(), 'the page goes on'].join(';');
})()
"#);
    assert_eq!(said, "255,0,0,255;0,0,0,0;data:,;0,0,0,0;the page goes on");
}

#[test]
fn a_webgl_read_back_without_an_answer_loses_the_context() {
    let said = run(r#"
(() => {
  const gl = c.getContext('webgl');
  gl.clearColor(0, 1, 0, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);
  const read = () => {
    const pixel = new Uint8Array([7, 7, 7, 7]);
    gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
    return pixel.join();
  };
  const before = read();
  const program = gl.createProgram();
  ServoTestUtils.cutOffDrawingThreads();
  gl.deleteProgram(program);
  gl.clear(gl.COLOR_BUFFER_BIT);
  const after = read();
  const url = c.toDataURL();
  const other = document.createElement('canvas').getContext('webgl');
  return [before, after, gl.isContextLost(), url, other === null, 'the page goes on'].join(';');
})()
"#);
    assert_eq!(
        said,
        "0,255,0,255;7,7,7,7;true;data:,;true;the page goes on"
    );
}

#[test]
fn a_webgl_resize_that_cannot_be_sent_loses_the_context() {
    let said = run(r#"
(() => {
  const gl = c.getContext('webgl');
  ServoTestUtils.cutOffDrawingThreads();
  c.width = 8;
  return [gl.isContextLost(), 'the page goes on'].join(';');
})()
"#);
    assert_eq!(said, "true;the page goes on");
}

#[test]
fn a_webgl_object_command_that_cannot_be_sent_loses_the_context() {
    let said = run(r#"
(() => {
  const gl = c.getContext('webgl');
  const program = gl.createProgram();
  ServoTestUtils.cutOffDrawingThreads();
  gl.validateProgram(program);
  return [gl.isContextLost(), 'the page goes on'].join(';');
})()
"#);
    assert_eq!(said, "true;the page goes on");
}

#[test]
fn a_refused_delete_is_left_to_the_next_command_of_the_context() {
    // A framebuffer is deleted through what the context's objects share, which cannot lose the
    // context: the context's own next command does.
    let said = run(r#"
(() => {
  const gl = c.getContext('webgl');
  const framebuffer = gl.createFramebuffer();
  ServoTestUtils.cutOffDrawingThreads();
  gl.deleteFramebuffer(framebuffer);
  const before = gl.isContextLost();
  gl.clearColor(0, 0, 0, 0);
  return [before, gl.isContextLost(), 'the page goes on'].join(';');
})()
"#);
    assert_eq!(said, "false;true;the page goes on");
}
