/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! WebGL integration tests.
mod common;

use std::cell::Cell;
use std::rc::Rc;

use servo::{JSValue, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{
    ServoTest, WebViewDelegateImpl, evaluate_javascript, wait_for_webview_scene_to_be_up_to_date,
};

/// Builds many VAOs. Every other one is made the way three.js does it, with the
/// attribute and index buffers created before the VAO that points at them; the
/// rest create the VAO first. The GC finalizes objects in an order the test
/// cannot control, so mixing both makes it likelier that some buffer is
/// finalized before the VAO that still points at it. Half of the VAOs become
/// garbage straight away and are collected by `TestUtils.gc()`. The other half
/// stay reachable until the script thread shuts down and runs its final GC.
const CREATE_SCENES: &str = r#"
(() => {
  function vaoApi(gl) {
    if (gl instanceof WebGL2RenderingContext) {
      return {
        create: () => gl.createVertexArray(),
        bind: vao => gl.bindVertexArray(vao),
      };
    }
    const ext = gl.getExtension("OES_vertex_array_object");
    return ext && {
      create: () => ext.createVertexArrayOES(),
      bind: vao => ext.bindVertexArrayOES(vao),
    };
  }

  function newBuffer(gl, target, bytes) {
    const buffer = gl.createBuffer();
    gl.bindBuffer(target, buffer);
    gl.bufferData(target, new Uint8Array(bytes), gl.STATIC_DRAW);
    return buffer;
  }

  function populate(gl, api, count) {
    const meshes = [];
    for (let i = 0; i < count; i++) {
      const vaoFirst = i % 2 == 1;
      const earlyVao = vaoFirst ? api.create() : null;
      const positions = newBuffer(gl, gl.ARRAY_BUFFER, 36);
      const normals = newBuffer(gl, gl.ARRAY_BUFFER, 36);
      gl.bindBuffer(gl.ARRAY_BUFFER, null);

      const vao = earlyVao || api.create();
      api.bind(vao);
      gl.bindBuffer(gl.ARRAY_BUFFER, positions);
      gl.enableVertexAttribArray(0);
      gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
      gl.bindBuffer(gl.ARRAY_BUFFER, normals);
      gl.enableVertexAttribArray(1);
      gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 0, 0);
      // Bound while the VAO is bound, so the VAO holds the index buffer.
      newBuffer(gl, gl.ELEMENT_ARRAY_BUFFER, 12);
      api.bind(null);
      gl.bindBuffer(gl.ARRAY_BUFFER, null);

      meshes.push(vao);
    }
    return meshes;
  }

  // Reports "ok" or the reason each context type could not be used.
  const status = {};
  window.liveScenes = [];
  for (const type of ["webgl2", "webgl"]) {
    const canvas = document.createElement("canvas");
    let creationError = "no webglcontextcreationerror event";
    canvas.addEventListener("webglcontextcreationerror", event => {
      creationError = `webglcontextcreationerror: ${event.statusMessage}`;
    });
    const gl = canvas.getContext(type);
    if (!gl) {
      status[type] = `getContext returned null (${creationError})`;
      continue;
    }
    const api = vaoApi(gl);
    if (!api) {
      status[type] = "OES_vertex_array_object is not supported";
      continue;
    }
    populate(gl, api, 64);
    window.liveScenes.push({ gl, meshes: populate(gl, api, 64) });
    status[type] = "ok";
  }
  TestUtils.gc();
  return status;
})()
"#;

/// A WebGL 2 context `gl`, and what the draws below need. Each check pushes what is not as it
/// should be onto `wrong`.
const DRAW_HELPERS: &str = r##"
  const gl = document.createElement("canvas").getContext("webgl2", { antialias: false });
  const wrong = [];
  const names = { 0: "no error", 0x500: "INVALID_ENUM", 0x501: "INVALID_VALUE", 0x502: "INVALID_OPERATION" };
  function program(vertex, fragment) {
    const program = gl.createProgram();
    for (const [type, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
      const shader = gl.createShader(type);
      gl.shaderSource(shader, "#version 300 es\nprecision mediump float;\n" + source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) wrong.push("a program is not linked");
    gl.useProgram(program);
    return program;
  }
  const white = "out vec4 c; void main() { c = vec4(1.0); }";
  function buffer(target, data) {
    const buffer = gl.createBuffer();
    gl.bindBuffer(target, buffer);
    gl.bufferData(target, data, gl.STATIC_DRAW);
    return buffer;
  }
  function expect(what, error, call) {
    call();
    const got = gl.getError();
    if (got != error) wrong.push(`${what}: ${names[got]}, not ${names[error]}`);
    if (gl.getError() != 0) wrong.push(`${what}: a second error`);
  }
  // The draw covers the middle of the canvas, or gives INVALID_OPERATION and draws nothing.
  function draws(what, isDrawn, draw) {
    gl.clear(gl.COLOR_BUFFER_BIT);
    expect(what, isDrawn ? gl.NO_ERROR : gl.INVALID_OPERATION, draw);
    const pixel = new Uint8Array(4);
    gl.readPixels(gl.drawingBufferWidth / 2, gl.drawingBufferHeight / 2, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
    if ((pixel[3] != 0) != isDrawn) wrong.push(`${what}: ${isDrawn ? "nothing" : "something"} is drawn`);
  }
  const corners = new Float32Array([-1, -1, 3, -1, -1, 3]);
  const elements = (count, offset = 0) => () => gl.drawElements(gl.TRIANGLES, count, gl.UNSIGNED_SHORT, offset);
"##;

/// Run `script` after [`DRAW_HELPERS`]; nothing may be `wrong`.
fn assert_draws(script: &str) {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_webgl2_enabled = true;
        builder.preferences(preferences)
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html>").unwrap())
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    let script = format!("(() => {{ {DRAW_HELPERS} {script}; return wrong.join('\\n'); }})()");
    assert_eq!(
        evaluate_javascript(&servo_test, webview, script),
        Ok(JSValue::String(String::new())),
    );
}

/// A page is told nothing of the graphics driver: `VENDOR`, `RENDERER` and `VERSION` are fixed,
/// and `WEBGL_debug_renderer_info` gives a coarse name (issue #1735). The tests draw in software,
/// which has one name.
#[test]
fn test_a_page_is_not_told_the_graphics_driver() {
    assert_draws(
        r#"
  const software = navigator.platform.startsWith("Linux") || navigator.platform.startsWith("Win");
  for (const [type, version] of [["webgl", "WebGL 1.0"], ["webgl2", "WebGL 2.0"]]) {
    const context = document.createElement("canvas").getContext(type);
    const check = (what, name, expected) => {
      const got = context.getParameter(name);
      if (got !== expected) wrong.push(`${type} ${what}: ${got}, not ${expected}`);
    };
    check("VENDOR", context.VENDOR, "Mozilla/Servo");
    check("RENDERER", context.RENDERER, "Mozilla/Servo");
    check("VERSION", context.VERSION, version);
    const names = context.getExtension("WEBGL_debug_renderer_info");
    if (software) {
      check("UNMASKED_VENDOR_WEBGL", names.UNMASKED_VENDOR_WEBGL, "Software");
      check("UNMASKED_RENDERER_WEBGL", names.UNMASKED_RENDERER_WEBGL, "Software Renderer");
    }
    if (context.getError() !== context.NO_ERROR) wrong.push(`${type}: a GL error`);
  }
"#,
    );
}

/// A page is told our own words for a link that fails, and nothing of the driver's log (issue
/// #1757). The logs of shaders are the translator's.
#[test]
fn test_a_page_is_not_told_the_link_log_of_the_driver() {
    assert_draws(
        r##"
  for (const type of ["webgl", "webgl2"]) {
    const context = document.createElement("canvas").getContext(type);
    const shader = (kind, source) => {
      const made = context.createShader(kind);
      context.shaderSource(made, source);
      context.compileShader(made);
      return made;
    };
    const check = (what, program, expected) => {
      const got = context.getProgramInfoLog(program);
      if (got !== expected) wrong.push(`${type} ${what}: ${JSON.stringify(got)}`);
    };
    const linked = (what, vertex, fragment, expected) => {
      const program = context.createProgram();
      context.attachShader(program, shader(context.VERTEX_SHADER, vertex));
      context.attachShader(program, shader(context.FRAGMENT_SHADER, fragment));
      check(`${what}, before the link`, program, "");
      context.linkProgram(program);
      const ok = context.getProgramParameter(program, context.LINK_STATUS);
      if (ok !== (expected === "")) wrong.push(`${type} ${what}: linked is ${ok}`);
      check(what, program, expected);
      context.validateProgram(program);
      check(`${what}, validated`, program, expected);
    };
    const vertex = "varying highp vec2 v; void main() { v = vec2(0.0); gl_Position = vec4(v, 0.0, 1.0); }";
    linked("a program that links", vertex,
      "varying highp vec2 v; void main() { gl_FragColor = vec4(v, 0.0, 1.0); }", "");
    // Each shader is valid alone, so only the driver refuses the two together.
    linked("varyings that differ", vertex,
      "varying highp vec3 v; void main() { gl_FragColor = vec4(v, 1.0); }",
      "The program could not be linked");
    linked("a shader that does not compile", vertex, "void main() { nothing; }",
      "One or more shaders failed to compile");

    const log = context.getShaderInfoLog(shader(context.FRAGMENT_SHADER, "void main() { nothing; }"));
    if (!log.startsWith("ERROR: 0:1:")) wrong.push(`${type} the log of a shader: ${log}`);
    if (context.getError() !== context.NO_ERROR) wrong.push(`${type}: a GL error`);
  }
"##,
    );
}

/// `bindBufferBase` and `bindBufferRange` give the errors of the specification.
#[test]
fn test_indexed_buffers_are_bound_as_the_specification_says() {
    assert_draws(
        r#"
  const data = buffer(gl.UNIFORM_BUFFER, 1024);
  const align = gl.getParameter(gl.UNIFORM_BUFFER_OFFSET_ALIGNMENT);
  const uniform = (offset, size, b = data, index = 0) =>
    () => gl.bindBufferRange(gl.UNIFORM_BUFFER, index, b, offset, size);
  const feedback = (offset, size) =>
    () => gl.bindBufferRange(gl.TRANSFORM_FEEDBACK_BUFFER, 0, data, offset, size);
  const base = (target, index, b = data) => () => gl.bindBufferBase(target, index, b);
  const bindings = gl.getParameter(gl.MAX_UNIFORM_BUFFER_BINDINGS);
  expect("a range", gl.NO_ERROR, uniform(align, 1));
  expect("a range beyond the buffer", gl.NO_ERROR, uniform(align, 4096));
  expect("size 0", gl.INVALID_VALUE, uniform(0, 0));
  expect("size -1", gl.INVALID_VALUE, uniform(0, -1));
  expect("size 0 of no buffer", gl.NO_ERROR, uniform(0, 0, null));
  expect("offset 1", gl.INVALID_VALUE, uniform(1, 16));
  expect("a negative offset", gl.INVALID_VALUE, uniform(-align, 16));
  expect("the last binding", gl.NO_ERROR, uniform(0, 16, data, bindings - 1));
  expect("one binding too many", gl.INVALID_VALUE, uniform(0, 16, data, bindings));
  expect("one base too many", gl.INVALID_VALUE, base(gl.UNIFORM_BUFFER, bindings));
  expect("a target without indices", gl.INVALID_ENUM, base(gl.ARRAY_BUFFER, 0));
  expect("feedback", gl.NO_ERROR, feedback(4, 4));
  expect("feedback, offset 2", gl.INVALID_VALUE, feedback(2, 4));
  expect("feedback, size 2", gl.INVALID_VALUE, feedback(4, 2));
  const indices = buffer(gl.ELEMENT_ARRAY_BUFFER, 16);
  expect("a buffer of indices", gl.INVALID_OPERATION, base(gl.UNIFORM_BUFFER, 0, indices));

  const vertex = "out float o; void main() { o = 1.0; gl_Position = vec4(0.0); }";
  const p = program(vertex, white);
  gl.transformFeedbackVaryings(p, ["o"], gl.SEPARATE_ATTRIBS);
  gl.linkProgram(p);
  gl.useProgram(p);
  gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK, gl.createTransformFeedback());
  gl.bindBuffer(gl.UNIFORM_BUFFER, null);
  expect("feedback of its own", gl.NO_ERROR, base(gl.TRANSFORM_FEEDBACK_BUFFER, 0));
  expect("feedback begins", gl.NO_ERROR, () => gl.beginTransformFeedback(gl.POINTS));
  expect("while it is active", gl.INVALID_OPERATION, base(gl.TRANSFORM_FEEDBACK_BUFFER, 0));
  expect("a range while it is active", gl.INVALID_OPERATION, feedback(0, 4));
  expect("feedback ends", gl.NO_ERROR, () => gl.endTransformFeedback());
  expect("and after it", gl.NO_ERROR, base(gl.TRANSFORM_FEEDBACK_BUFFER, 0));
"#,
    );
}

/// A draw whose uniform buffer is missing or too short gives `INVALID_OPERATION` and draws
/// nothing, whichever draw it is.
#[test]
fn test_a_draw_needs_a_long_enough_buffer_for_each_uniform_block() {
    assert_draws(
        r#"
  const p = program(
    "layout(location = 0) in vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }",
    "uniform A { vec4 a; }; uniform B { vec4 b; }; out vec4 c; void main() { c = vec4(1.0) + a + b; }");
  buffer(gl.ARRAY_BUFFER, corners);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  buffer(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array([0, 1, 2]));
  const align = gl.getParameter(gl.UNIFORM_BUFFER_OFFSET_ALIGNMENT);
  const all = (what, isDrawn) => {
    draws(what + ", drawArrays", isDrawn, () => gl.drawArrays(gl.TRIANGLES, 0, 3));
    draws(what + ", drawArraysInstanced", isDrawn, () => gl.drawArraysInstanced(gl.TRIANGLES, 0, 3, 2));
    draws(what + ", drawElements", isDrawn, elements(3));
    draws(what + ", drawElementsInstanced", isDrawn,
      () => gl.drawElementsInstanced(gl.TRIANGLES, 3, gl.UNSIGNED_SHORT, 0, 2));
    draws(what + ", drawRangeElements", isDrawn,
      () => gl.drawRangeElements(gl.TRIANGLES, 0, 2, 3, gl.UNSIGNED_SHORT, 0));
  };
  all("no buffer", false);
  const data = gl.createBuffer();
  gl.bindBufferBase(gl.UNIFORM_BUFFER, 0, data);
  all("a buffer without data", false);
  gl.bufferData(gl.UNIFORM_BUFFER, 15, gl.STATIC_DRAW);
  all("15 bytes", false);
  gl.bufferData(gl.UNIFORM_BUFFER, 16, gl.STATIC_DRAW);
  all("16 bytes", true);
  gl.uniformBlockBinding(p, gl.getUniformBlockIndex(p, "B"), 7);
  all("another binding for B, which has no buffer", false);
  gl.bindBufferBase(gl.UNIFORM_BUFFER, 7, data);
  all("which has one", true);
  gl.bufferData(gl.UNIFORM_BUFFER, align + 16, gl.STATIC_DRAW);
  gl.bindBufferRange(gl.UNIFORM_BUFFER, 7, data, align, 16);
  all("a range at an offset", true);
  gl.bindBufferRange(gl.UNIFORM_BUFFER, 7, data, 0, 15);
  all("a range that is too short", false);
  gl.bindBufferRange(gl.UNIFORM_BUFFER, 7, data, align, 4096);
  all("a range that ends after the buffer", true);
  gl.bufferData(gl.UNIFORM_BUFFER, align + 15, gl.STATIC_DRAW);
  all("a buffer that was made shorter", false);
"#,
    );
}

/// A draw reads only vertices that are in the buffers, also for the values of its indices, the
/// columns of a matrix and the instances.
#[test]
fn test_a_draw_reads_only_vertices_that_are_in_the_buffer() {
    assert_draws(
        r#"
  // Not 0.0 times the matrix: a compiler then leaves it out, and the draw does not read it.
  program("layout(location = 0) in vec2 p; layout(location = 1) in mat2 m;" +
    "void main() { gl_Position = vec4(p + 0.001 * (m[0] + m[1]), 0.0, 1.0); }", white);
  buffer(gl.ARRAY_BUFFER, corners);
  for (const index of [0, 1, 2]) {
    gl.enableVertexAttribArray(index);
    gl.vertexAttribPointer(index, 2, gl.FLOAT, false, 0, 0);
  }
  const indices = buffer(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array([0, 1, 2, 0xFFFF, 0, 1, 2, 0, 1, 3]));
  const instanced = count => () => gl.drawElementsInstanced(gl.TRIANGLES, 3, gl.UNSIGNED_SHORT, 0, count);
  const arrays = count => () => gl.drawArraysInstanced(gl.TRIANGLES, 0, 3, count);
  draws("the control", true, elements(3));
  draws("a restart between two triangles", true, elements(7));
  draws("vertex 3", false, elements(3, 14));
  draws("the control, after a draw that was refused", true, elements(3));
  gl.bufferSubData(gl.ELEMENT_ARRAY_BUFFER, 4, new Uint16Array([3]));
  draws("vertex 3, written later", false, elements(3));
  gl.bufferSubData(gl.ELEMENT_ARRAY_BUFFER, 4, new Uint16Array([2]));
  draws("and vertex 2 again", true, elements(3));

  gl.vertexAttribPointer(2, 2, gl.FLOAT, false, 0, 4);
  draws("the second column is short, drawElements", false, elements(3));
  draws("the second column is short, drawArrays", false, () => gl.drawArrays(gl.TRIANGLES, 0, 3));
  gl.vertexAttribPointer(2, 2, gl.FLOAT, false, 0, 0);
  gl.vertexAttribDivisor(2, 1);
  draws("3 instances", true, instanced(3));
  draws("4 instances", false, instanced(4));
  draws("3 instances of drawArrays", true, arrays(3));
  draws("4 instances of drawArrays", false, arrays(4));
  gl.vertexAttribDivisor(2, 0);
  for (const index of [1, 2]) gl.disableVertexAttribArray(index);

  // An error of the script comes first, and the one of the draw is not lost.
  elements(3, 14)();
  gl.enable(0);
  if (gl.getError() != gl.INVALID_ENUM) wrong.push("the first error");
  if (gl.getError() != gl.INVALID_OPERATION) wrong.push("the second error");
  if (gl.getError() != gl.NO_ERROR) wrong.push("a third error");

  // Four numbers in 4 bytes: three vertices are 12 bytes and not 48.
  program("layout(location = 0) in vec4 p; void main() { gl_Position = vec4(p.xy, 0.0, 1.0); }", white);
  buffer(gl.ARRAY_BUFFER, new Int32Array([0x201 | 0x201 << 10, 0x1FF | 0x201 << 10, 0x1FF << 10]));
  gl.vertexAttribPointer(0, 4, gl.INT_2_10_10_10_REV, true, 0, 0);
  draws("packed vertices", true, () => gl.drawArrays(gl.TRIANGLES, 0, 3));
  draws("packed vertices with indices", true, elements(3));
  draws("one packed vertex too many", false, () => gl.drawArrays(gl.TRIANGLES, 1, 3));
"#,
    );
}

/// A draw that transform feedback has no room for gives `INVALID_OPERATION`, and draws and
/// writes nothing. Also with the object that is bound when the page has bound none.
#[test]
fn test_a_draw_writes_only_what_fits_into_the_buffers_of_transform_feedback() {
    assert_draws(
        r#"
  const p = program("layout(location = 0) in vec2 p; out vec2 o;" +
    "void main() { o = p; gl_Position = vec4(p, 0.0, 1.0); }", white);
  gl.transformFeedbackVaryings(p, ["o"], gl.INTERLEAVED_ATTRIBS);
  gl.linkProgram(p);
  gl.useProgram(p);
  buffer(gl.ARRAY_BUFFER, corners);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  buffer(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array([0, 1, 2]));
  const target = gl.TRANSFORM_FEEDBACK_BUFFER;
  const written = gl.createBuffer();
  gl.bindBufferBase(target, 0, written);
  const room = vertices => gl.bufferData(target, vertices * 8, gl.STATIC_DRAW);
  const begin = () => expect("begin", gl.NO_ERROR, () => gl.beginTransformFeedback(gl.TRIANGLES));
  const end = () => expect("end", gl.NO_ERROR, () => gl.endTransformFeedback());
  const arrays = () => gl.drawArrays(gl.TRIANGLES, 0, 3);
  const instanced = () => gl.drawArraysInstanced(gl.TRIANGLES, 0, 3, 2);
  const holds = (what, numbers) => {
    const got = new Float32Array(numbers.length);
    gl.getBufferSubData(target, 0, got);
    if (got.join() != numbers.join()) wrong.push(`${what}: ${got.join()}`);
  };

  room(2);
  begin();
  draws("two of three vertices fit", false, arrays);
  draws("instanced", false, instanced);
  end();
  holds("nothing is written", [0, 0, 0, 0]);

  room(3);
  begin();
  draws("the control", true, arrays);
  draws("it is full", false, arrays);
  draws("drawElements", false, elements(3));
  draws("drawElementsInstanced", false,
    () => gl.drawElementsInstanced(gl.TRIANGLES, 3, gl.UNSIGNED_SHORT, 0, 1));
  draws("drawRangeElements", false,
    () => gl.drawRangeElements(gl.TRIANGLES, 0, 2, 3, gl.UNSIGNED_SHORT, 0));
  expect("other primitives", gl.INVALID_OPERATION, () => gl.drawArrays(gl.POINTS, 0, 1));
  expect("pause", gl.NO_ERROR, () => gl.pauseTransformFeedback());
  draws("paused, drawElements", true, elements(3));
  draws("paused, drawArrays", true, arrays);
  expect("resume", gl.NO_ERROR, () => gl.resumeTransformFeedback());
  draws("resumed, it is still full", false, arrays);
  end();
  holds("the control has written", [-1, -1, 3, -1, -1, 3]);

  room(6);
  const other = gl.createTransformFeedback();
  gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK, other);
  gl.deleteTransformFeedback(gl.createTransformFeedback());
  if (gl.getParameter(gl.TRANSFORM_FEEDBACK_BINDING) != other)
    wrong.push("another object than the bound one is deleted");
  gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK, null);
  if (gl.getParameter(gl.TRANSFORM_FEEDBACK_BINDING) !== null) wrong.push("the default is null");
  begin();
  draws("twice", true, instanced);
  draws("a third time", false, arrays);
  expect("another program", gl.INVALID_OPERATION, () => gl.useProgram(null));
  if (gl.getParameter(gl.CURRENT_PROGRAM) != p) wrong.push("the program stays");
  end();

  // One buffer at two bindings of an object. The bindings of another object do not count.
  const second = gl.createBuffer();
  gl.bindBufferBase(target, 1, written);
  expect("twice the same buffer", gl.INVALID_OPERATION,
    () => gl.beginTransformFeedback(gl.TRIANGLES));
  gl.bindBufferRange(target, 1, second, 0, 8);
  begin();
  end();
  gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK, other);
  gl.bindBufferBase(target, 1, written);
  gl.bindBufferBase(target, 0, second);
  begin();
  end();
  gl.bindBufferBase(target, 1, second);
  expect("twice in the other object", gl.INVALID_OPERATION,
    () => gl.beginTransformFeedback(gl.TRIANGLES));
  gl.deleteBuffer(second);
  gl.bindBufferBase(target, 0, written);
  begin();
  end();

  // Another program while it is paused: it is not resumed, but it can be ended.
  const q = program("void main() { gl_Position = vec4(0.0); }", white);
  gl.useProgram(p);
  const pause = () => expect("pause", gl.NO_ERROR, () => gl.pauseTransformFeedback());
  const use = (what, program) => expect(what, gl.NO_ERROR, () => gl.useProgram(program));
  begin();
  pause();
  use("another program while it is paused", q);
  expect("resume with it", gl.INVALID_OPERATION, () => gl.resumeTransformFeedback());
  use("the first program again", p);
  if (gl.getParameter(gl.CURRENT_PROGRAM) != p) wrong.push("the first program is not back");
  expect("resume with the first", gl.NO_ERROR, () => gl.resumeTransformFeedback());
  draws("resumed with the first", true, instanced);
  draws("resumed, it is full", false, arrays);
  pause();
  use("another program again", q);
  end();
  use("the first program after the end", p);
  begin();
  draws("begun again", true, instanced);
  draws("begun again, it is full", false, arrays);
  end();
"#,
    );
}

/// A draw whose attributes have another base type than the program gives `INVALID_OPERATION` and
/// draws nothing, also if only the second column of a matrix has it.
#[test]
fn test_a_draw_needs_attributes_of_the_types_of_the_program() {
    assert_draws(
        r#"
  // Not 0.0 times the matrix: a compiler then leaves it out, and the draw does not read it.
  program("layout(location = 0) in vec2 p; layout(location = 1) in mat2 m;" +
    "void main() { gl_Position = vec4(p + 0.001 * (m[0] + m[1]), 0.0, 1.0); }", white);
  buffer(gl.ARRAY_BUFFER, corners);
  const floats = index => gl.vertexAttribPointer(index, 2, gl.FLOAT, false, 0, 0);
  for (const index of [0, 1, 2]) {
    gl.enableVertexAttribArray(index);
    floats(index);
  }
  buffer(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array([0, 1, 2]));
  const all = (what, isDrawn) => {
    draws(what + ", drawArrays", isDrawn, () => gl.drawArrays(gl.TRIANGLES, 0, 3));
    draws(what + ", drawArraysInstanced", isDrawn, () => gl.drawArraysInstanced(gl.TRIANGLES, 0, 3, 2));
    draws(what + ", drawElements", isDrawn, elements(3));
    draws(what + ", drawElementsInstanced", isDrawn,
      () => gl.drawElementsInstanced(gl.TRIANGLES, 3, gl.UNSIGNED_SHORT, 0, 2));
    draws(what + ", drawRangeElements", isDrawn,
      () => gl.drawRangeElements(gl.TRIANGLES, 0, 2, 3, gl.UNSIGNED_SHORT, 0));
  };
  all("floats", true);
  for (const index of [0, 1, 2]) {
    gl.vertexAttribIPointer(index, 2, gl.INT, 0, 0);
    all(`integers for attribute ${index}`, false);
    floats(index);
  }
  gl.disableVertexAttribArray(2);
  all("no array for the second column", true);
  gl.vertexAttribI4i(2, 0, 0, 0, 0);
  all("one integer for the second column", false);
  gl.vertexAttrib4f(2, 0, 0, 0, 0);
  all("one float for the second column", true);
"#,
    );
}

/// The translation of both shader languages is one that the WebGL thread takes, also where it
/// brings functions and directives of its own.
#[test]
fn test_shaders_of_both_languages_are_drawn() {
    assert_draws(
        r##"
  buffer(gl.ARRAY_BUFFER, corners);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  const triangle = () => gl.drawArrays(gl.TRIANGLES, 0, 3);
  const vertex = "layout(location = 0) in vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }";
  program(vertex, "precision highp float; uniform highp uint u; out vec4 c; void main() {" +
    "uint p = packHalf2x16(vec2(1.0)) + u;" +
    "c = vec4(unpackHalf2x16(p), unpackSnorm2x16(packSnorm2x16(vec2(1.0)) + u)) *" +
    "uintBitsToFloat(floatBitsToUint(1.0) + u); }");
  draws("GLSL ES 3.00", true, triangle);

  const old = gl.createProgram();
  gl.bindAttribLocation(old, 0, "p");
  for (const [type, source] of [
    [gl.VERTEX_SHADER, "#pragma STDGL invariant(all)\nattribute vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }"],
    [gl.FRAGMENT_SHADER, "void main() { gl_FragColor = vec4(1.0); }"],
  ]) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(old, shader);
  }
  gl.linkProgram(old);
  gl.useProgram(old);
  draws("GLSL ES 1.00", true, triangle);
"##,
    );
}

/// The page is told so, and goes on.
#[test]
fn test_a_shader_that_takes_too_much_work_to_translate_is_refused() {
    assert_draws(
        r##"
  let inputs = "";
  for (let i = 0; i < 9000; i++) inputs += `in highp float v${i}; `;
  const shader = gl.createShader(gl.FRAGMENT_SHADER);
  gl.shaderSource(shader, `#version 300 es\n${inputs} out highp vec4 color; void main() {
    highp float sum = 0.0; ${"sum += v8999; ".repeat(9000)} color = vec4(sum); }`);
  gl.compileShader(shader);
  if (gl.getShaderParameter(shader, gl.COMPILE_STATUS)) wrong.push("it is not refused");
  const log = gl.getShaderInfoLog(shader).trim();
  if (log != "ERROR: this shader takes too much work to translate") wrong.push(`the log: ${log}`);

  buffer(gl.ARRAY_BUFFER, corners);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  program("layout(location = 0) in vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }", white);
  draws("afterwards", true, () => gl.drawArrays(gl.TRIANGLES, 0, 3));
"##,
    );
}

/// GLSL ES 3.00 has `invariant` in the vertex shader only. Desktop GL before 4.20, whose shader
/// language the translation is in, links only if both shaders have it.
#[test]
fn test_varyings_are_linked_as_in_glsl_es() {
    assert_draws(
        r##"
  buffer(gl.ARRAY_BUFFER, corners);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  const main = "layout(location = 0) in vec2 p; void main() { v = vec4(1.0); gl_Position = vec4(p, 0.0, 1.0); }";
  for (const [vertex, fragment] of [
    ["invariant out vec4 v;", "in vec4 v;"],
    ["out vec4 v; invariant v;", "in vec4 v;"],
    ["\n#pragma STDGL invariant(all)\nout vec4 v;", "in vec4 v;"],
    ["centroid out vec4 v;", "centroid in vec4 v;"],
  ]) {
    program(vertex + main, fragment + "out vec4 c; void main() { c = v; }");
    draws(vertex, true, () => gl.drawArrays(gl.TRIANGLES, 0, 3));
  }
"##,
    );
}

/// The three extensions of WebGL 1 that add words to its shader language: they have to be enabled
/// in the WebGL thread too, which translates the shader itself.
#[test]
fn test_a_shader_with_an_extension_is_drawn() {
    assert_draws(
        r##"
  const old = document.createElement("canvas").getContext("webgl", { antialias: false });
  const vertex = "attribute vec2 p; varying vec2 v; void main() { v = p; gl_Position = vec4(p, 0.0, 1.0); }";
  old.bindBuffer(old.ARRAY_BUFFER, old.createBuffer());
  old.bufferData(old.ARRAY_BUFFER, corners, old.STATIC_DRAW);
  old.enableVertexAttribArray(0);
  old.vertexAttribPointer(0, 2, old.FLOAT, false, 0, 0);
  old.bindTexture(old.TEXTURE_2D, old.createTexture());
  old.texImage2D(old.TEXTURE_2D, 0, old.RGBA, 1, 1, 0, old.RGBA, old.UNSIGNED_BYTE, new Uint8Array([255, 255, 255, 255]));
  let drawn = 0;
  for (const [name, declared, main] of [
    ["OES_standard_derivatives", "", "gl_FragColor = vec4(fwidth(v.x) > 0.0 ? 1.0 : 0.0);"],
    ["EXT_shader_texture_lod", "uniform sampler2D s;", "gl_FragColor = texture2DLodEXT(s, vec2(0.5), 0.0);"],
    ["EXT_frag_depth", "", "gl_FragDepthEXT = 0.5; gl_FragColor = vec4(1.0);"],
  ]) {
    if (!old.getExtension(name)) continue;
    const program = old.createProgram();
    const fragment = `#extension GL_${name} : require\nprecision mediump float; varying vec2 v; ${declared} void main() { ${main} }`;
    for (const [type, source] of [[old.VERTEX_SHADER, vertex], [old.FRAGMENT_SHADER, fragment]]) {
      const shader = old.createShader(type);
      old.shaderSource(shader, source);
      old.compileShader(shader);
      if (!old.getShaderParameter(shader, old.COMPILE_STATUS)) wrong.push(`${name}: ${old.getShaderInfoLog(shader)}`);
      old.attachShader(program, shader);
    }
    old.bindAttribLocation(program, 0, "p");
    old.linkProgram(program);
    if (!old.getProgramParameter(program, old.LINK_STATUS)) wrong.push(`${name}: not linked`);
    old.useProgram(program);
    old.clear(old.COLOR_BUFFER_BIT);
    old.drawArrays(old.TRIANGLES, 0, 3);
    const pixel = new Uint8Array(4);
    old.readPixels(10, 10, 1, 1, old.RGBA, old.UNSIGNED_BYTE, pixel);
    if (pixel[3] != 255) wrong.push(`${name}: nothing is drawn`);
    drawn += 1;
  }
  // Desktop GL has all three.
  if (navigator.platform.startsWith("Linux") && drawn != 3) wrong.push(`${drawn} extensions`);
"##,
    );
}

/// After a link that failed, the program in use draws nothing.
#[test]
fn test_a_program_whose_link_failed_draws_nothing() {
    assert_draws(
        r#"
  const p = program("layout(location = 0) in vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }", white);
  buffer(gl.ARRAY_BUFFER, corners);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  buffer(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array([0, 1, 2]));
  const arrays = () => gl.drawArrays(gl.TRIANGLES, 0, 3);
  draws("the control", true, arrays);
  gl.detachShader(p, gl.getAttachedShaders(p)[0]);
  gl.linkProgram(p);
  draws("drawArrays", false, arrays);
  draws("drawElements", false, elements(3));
"#,
    );
}

/// A VAO and the buffers it points at can be finalized in the same GC, in any
/// order. This happens mid-page, and always at shutdown when the script
/// thread runs its final GC. With the default `hard_fail` option, a panic in
/// the script thread aborts this test process.
#[test]
fn test_vertex_array_objects_and_buffers_collected_together() {
    assert!(
        cfg!(feature = "webgl"),
        "Build this test with the `webgl` feature, or getContext() always returns null",
    );

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_webgl2_enabled = true;
        preferences.dom_testutils_enabled = true;
        builder.preferences(preferences)
    });

    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html>").unwrap())
        .delegate(delegate.clone())
        .build();

    let result = evaluate_javascript(&servo_test, webview.clone(), CREATE_SCENES);
    let Ok(JSValue::Object(status)) = &result else {
        panic!("Setting up the WebGL scenes failed: {result:?}");
    };
    eprintln!("WebGL setup: {status:?}");
    // three.js uses WebGL 2, so that is the case that must run. WebGL 1 shares
    // the same VertexArrayObject code and is only exercised when available.
    assert_eq!(
        status.get("webgl2"),
        Some(&JSValue::String("ok".into())),
        "WebGL 2 is needed to reproduce the three.js case",
    );

    // The page must still answer after the mid-page collection.
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), "true"),
        Ok(JSValue::Boolean(true)),
    );
    assert_eq!(
        delegate.crashes.get(),
        0,
        "The page should not have crashed"
    );

    // Same order as the reported embedder: the WebView goes first, then Servo,
    // whose shutdown runs the script thread's final GC.
    drop(webview);
    drop(servo_test);
}

/// Uses a WebGL 1 `OES_vertex_array_object` VAO from creation to deletion and
/// returns `{status: "ok" | "unsupported" | "failed", step, detail}`. Every step
/// checks `gl.getError()` as well as its own condition, but it is the
/// `createVertexArrayOES()` null check that catches
/// <https://github.com/servo/servo/issues/50104>: see the comment there.
const EXERCISE_WEBGL1_VAO: &str = r#"
(() => {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 4;
  const gl = canvas.getContext("webgl");
  if (!gl) {
    return { status: "failed", step: "getContext", detail: "getContext(\"webgl\") returned null" };
  }
  const ext = gl.getExtension("OES_vertex_array_object");
  if (!ext) {
    return { status: "unsupported" };
  }

  // Ends a step: fails it if GL reported an error or `condition` is false.
  let step;
  function expect(name, condition = true) {
    step = name;
    const error = gl.getError();
    if (error !== gl.NO_ERROR) {
      throw `GL error 0x${error.toString(16)}`;
    }
    if (!condition) {
      throw "check failed";
    }
  }

  function newBuffer(target, data) {
    const buffer = gl.createBuffer();
    gl.bindBuffer(target, buffer);
    gl.bufferData(target, data, gl.STATIC_DRAW);
    return buffer;
  }

  function vaoState() {
    return [
      gl.getParameter(ext.VERTEX_ARRAY_BINDING_OES),
      gl.getParameter(gl.ELEMENT_ARRAY_BUFFER_BINDING),
      gl.getVertexAttrib(0, gl.VERTEX_ATTRIB_ARRAY_ENABLED),
      gl.getVertexAttrib(0, gl.VERTEX_ATTRIB_ARRAY_BUFFER_BINDING),
    ];
  }
  const same = (a, b) => a.every((value, i) => value === b[i]);

  try {
    // Keep this null check: it is what catches servo/servo#50104. When the GL
    // call fails, the WebGL thread reads the GL error itself and only logs it,
    // so getError() still returns NO_ERROR and only the null VAO shows it.
    const vao = ext.createVertexArrayOES();
    expect("createVertexArrayOES() returns a VAO", vao !== null);
    ext.bindVertexArrayOES(vao);
    expect("bindVertexArrayOES", ext.isVertexArrayOES(vao));

    // A triangle that covers the whole canvas, recorded in the VAO.
    const positions = newBuffer(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]));
    const indices = newBuffer(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array([0, 1, 2]));
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    expect("record vertex state", same(vaoState(), [vao, indices, true, positions]));

    ext.bindVertexArrayOES(null);
    gl.bindBuffer(gl.ARRAY_BUFFER, null);
    expect("bind default VAO", same(vaoState(), [null, null, false, null]));
    ext.bindVertexArrayOES(vao);
    expect("rebind VAO", same(vaoState(), [vao, indices, true, positions]));

    const program = gl.createProgram();
    for (const [type, source] of [
      [gl.VERTEX_SHADER, "attribute vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }"],
      [gl.FRAGMENT_SHADER, "void main() { gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0); }"],
    ]) {
      const shader = gl.createShader(type);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.bindAttribLocation(program, 0, "p");
    gl.linkProgram(program);
    gl.useProgram(program);
    expect("link program", gl.getProgramParameter(program, gl.LINK_STATUS));

    gl.drawElements(gl.TRIANGLES, 3, gl.UNSIGNED_SHORT, 0);
    const pixel = new Uint8Array(4);
    gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
    expect(`draw (read back [${pixel}])`, pixel.join() === "0,255,0,255");

    ext.bindVertexArrayOES(null);
    ext.deleteVertexArrayOES(vao);
    expect("deleteVertexArrayOES", !ext.isVertexArrayOES(vao));
    return { status: "ok" };
  } catch (error) {
    return { status: "failed", step: String(step), detail: String(error) };
  }
})()
"#;

/// Draws what a canvas with `preserveDrawingBuffer` has to keep, and leaves state behind that a
/// copy of the drawing must not be cut or stopped by.
const DRAW_WHAT_IS_KEPT: &str = r#"
(() => {
  const canvas = document.querySelector("canvas");
  const gl = canvas.getContext("CONTEXT", { preserveDrawingBuffer: true, stencil: true });
  window.gl = gl;
  // The page's own renderbuffer stays bound while the first swap makes buffers of its own.
  gl.bindRenderbuffer(gl.RENDERBUFFER, gl.createRenderbuffer());
  gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA4, 7, 7);
  gl.clearColor(1, 0, 0, 1);
  gl.clearDepth(0);
  gl.clearStencil(1);
  gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT | gl.STENCIL_BUFFER_BIT);
  gl.enable(gl.SCISSOR_TEST);
  gl.scissor(0, 0, 1, 1);
  if (gl.drawBuffers) {
    gl.drawBuffers([gl.NONE]);
    gl.readBuffer(gl.NONE);
  }
  return gl.getError();
})()
"#;

/// After a swap of buffers: the colours, the depth and the stencil are those of before, and so is
/// the state. Then draws a green square in a corner, for the swap after this one.
const READ_WHAT_WAS_KEPT: &str = r#"
(() => {
  const gl = window.gl;
  const wrong = [];
  const pixel = new Uint8Array(4);
  const check = (what, x, y, colour) => {
    gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
    if (pixel.join() !== colour) wrong.push(`${what}: ${pixel.join()}, not ${colour}`);
  };
  if (!gl.isEnabled(gl.SCISSOR_TEST)) wrong.push("the scissor test is off");
  if (gl.drawBuffers) {
    if (gl.getParameter(gl.READ_BUFFER) !== gl.NONE) wrong.push("another read buffer");
    if (gl.getParameter(gl.DRAW_BUFFER0) !== gl.NONE) wrong.push("another draw buffer");
    // GL has that choice too, not only what the page is told: this clear draws nothing.
    gl.disable(gl.SCISSOR_TEST);
    gl.clearColor(0, 1, 1, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.drawBuffers([gl.BACK]);
    gl.readBuffer(gl.BACK);
  }
  const width = gl.getRenderbufferParameter(gl.RENDERBUFFER, gl.RENDERBUFFER_WIDTH);
  if (width !== 7) wrong.push("another renderbuffer");
  gl.disable(gl.SCISSOR_TEST);
  check("the colour", 50, 50, "255,0,0,255");

  const program = gl.createProgram();
  for (const [type, source] of [
    [gl.VERTEX_SHADER, "attribute vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }"],
    [gl.FRAGMENT_SHADER, "void main() { gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0); }"],
  ]) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  gl.useProgram(program);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  // Behind the depth of 0 that was cleared: nothing is drawn.
  gl.enable(gl.DEPTH_TEST);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
  check("the depth", 50, 50, "255,0,0,255");
  gl.disable(gl.DEPTH_TEST);
  // Where the stencil has the 1 that was cleared: everywhere.
  gl.enable(gl.STENCIL_TEST);
  gl.stencilFunc(gl.EQUAL, 1, 0xFF);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
  check("the stencil", 50, 50, "0,0,255,255");
  gl.disable(gl.STENCIL_TEST);

  gl.enable(gl.SCISSOR_TEST);
  gl.scissor(0, 0, 10, 10);
  gl.clearColor(0, 1, 0, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);
  if (gl.getError() !== gl.NO_ERROR) wrong.push("a GL error");
  return wrong.join("\n");
})()
"#;

/// Reads the middle of the drawing, then draws a white square over the green one, in the corner
/// that the scissor box still cuts out. The page does not choose a read or draw buffer again.
const DRAW_OVER_THE_CORNER: &str = r#"
(() => {
  const gl = window.gl;
  const pixel = new Uint8Array(4);
  gl.readPixels(50, 50, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
  gl.clearColor(1, 1, 1, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);
  return `${pixel.join()} ${gl.getError()}`;
})()
"#;

/// Sets the title to the colours of `toDataURL()`, in the middle and in the lower left corner.
const READ_THE_DATA_URL: &str = r#"
(() => {
  const image = new Image();
  image.onload = () => {
    const context = document.createElement("canvas").getContext("2d");
    context.drawImage(image, 0, 0);
    const colour = (x, y) => context.getImageData(x, y, 1, 1).data.join();
    document.title = colour(50, 50) + " " + colour(5, 95);
  };
  image.src = document.querySelector("canvas").toDataURL();
  return 0;
})()
"#;

/// The drawing of a canvas with `preserveDrawingBuffer` is there in the next frames, on the screen
/// and in `toDataURL()` (issue #1549).
fn assert_the_drawing_is_kept(context: &str) {
    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_webgl2_enabled = true;
        builder.preferences(preferences)
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(
            Url::parse(
                "data:text/html,<!DOCTYPE html><body style='margin: 0'>\
                 <canvas width=100 height=100></canvas>",
            )
            .unwrap(),
        )
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    // A picture of the page is taken after the canvas has swapped its buffers: what the page
    // shows in the middle of the canvas and in its lower left corner.
    let picture = || {
        let taken = Rc::new(Cell::new(None));
        webview.take_screenshot(None, {
            let taken = taken.clone();
            move |result| {
                let image = result.expect("A picture of the page should be taken");
                taken.set(Some(
                    [(50, 50), (5, 95)].map(|(x, y)| image.get_pixel(x, y).0),
                ));
            }
        });
        let waiting = taken.clone();
        servo_test.spin(move || waiting.get().is_none());
        taken.get().unwrap()
    };

    assert_eq!(
        evaluate_javascript(
            &servo_test,
            webview.clone(),
            DRAW_WHAT_IS_KEPT.replace("CONTEXT", context)
        ),
        Ok(JSValue::Number(0.0)),
    );
    assert_eq!(picture(), [RED, RED]);
    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), READ_WHAT_WAS_KEPT),
        Ok(JSValue::String(String::new())),
    );
    assert_eq!(picture(), [BLUE, GREEN]);
    // Several times, so that a surface that was drawn into before comes back.
    for _ in 0..4 {
        assert_eq!(
            evaluate_javascript(&servo_test, webview.clone(), DRAW_OVER_THE_CORNER),
            Ok(JSValue::String("0,0,255,255 0".into())),
        );
        assert_eq!(picture(), [BLUE, WHITE]);
    }

    assert_eq!(
        evaluate_javascript(&servo_test, webview.clone(), READ_THE_DATA_URL),
        Ok(JSValue::Number(0.0)),
    );
    let observed = webview.clone();
    servo_test.spin(move || observed.page_title().is_none_or(|title| title.is_empty()));
    assert_eq!(
        webview.page_title().as_deref(),
        Some("0,0,255,255 255,255,255,255"),
    );
}

#[test]
fn test_a_webgl_canvas_that_keeps_its_drawing() {
    assert_the_drawing_is_kept("webgl");
}

#[test]
fn test_a_webgl2_canvas_that_keeps_its_drawing() {
    assert_the_drawing_is_kept("webgl2");
}

/// Reads the middle of the canvas, then draws it red and chooses no draw buffer.
const DRAW_AND_CHOOSE_NO_BUFFER: &str = r#"
(() => {
  const gl = window.gl ??= document.querySelector("canvas").getContext("webgl2");
  const pixel = new Uint8Array(4);
  gl.readPixels(50, 50, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
  gl.drawBuffers([gl.BACK]);
  gl.clearColor(1, 0, 0, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);
  gl.drawBuffers([gl.NONE]);
  return `${pixel.join()} ${gl.getError()}`;
})()
"#;

/// A canvas without `preserveDrawingBuffer` is clear after each frame, also when the page's
/// `drawBuffers` is `NONE` and a surface that was drawn into before comes back (issue #1549).
#[test]
fn test_a_canvas_is_cleared_whatever_its_draw_buffers_are() {
    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_webgl2_enabled = true;
        builder.preferences(preferences)
    });
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(
            Url::parse("data:text/html,<!DOCTYPE html><canvas width=100 height=100></canvas>")
                .unwrap(),
        )
        .delegate(Rc::new(WebViewDelegateImpl::default()))
        .build();
    wait_for_webview_scene_to_be_up_to_date(&servo_test, &webview);

    for frame in 0..6 {
        assert_eq!(
            evaluate_javascript(&servo_test, webview.clone(), DRAW_AND_CHOOSE_NO_BUFFER),
            Ok(JSValue::String("0,0,0,0 0".into())),
            "frame {frame}",
        );
        // The picture is taken after the canvas has swapped its buffers.
        let taken = Rc::new(Cell::new(false));
        webview.take_screenshot(None, {
            let taken = taken.clone();
            move |result| {
                result.expect("A picture of the page should be taken");
                taken.set(true);
            }
        });
        servo_test.spin(move || !taken.get());
    }
}

/// Regression test for WebGL 1 `OES_vertex_array_object` on macOS Legacy GL 2.1
/// contexts, where core 3.x VAO entry points (`glGenVertexArrays`, etc.) fail
/// with `GL_INVALID_OPERATION` and the `*APPLE` entry points must be used
/// instead: <https://github.com/servo/servo/issues/50104>. Without that, the
/// page sees `createVertexArrayOES()` return null.
#[test]
fn test_webgl1_oes_vertex_array_object() {
    assert!(
        cfg!(feature = "webgl"),
        "Build this test with the `webgl` feature, or getContext() always returns null",
    );

    let servo_test = ServoTest::new();
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html>").unwrap())
        .delegate(delegate.clone())
        .build();

    let result = evaluate_javascript(&servo_test, webview.clone(), EXERCISE_WEBGL1_VAO);
    let Ok(JSValue::Object(report)) = &result else {
        panic!("Evaluating WebGL 1 OES_vertex_array_object test failed: {result:?}");
    };
    let field = |name: &str| match report.get(name) {
        Some(JSValue::String(value)) => value.as_str(),
        _ => "",
    };
    match field("status") {
        "ok" => {},
        "unsupported" => {
            assert!(
                !cfg!(target_os = "macos"),
                "OES_vertex_array_object must be supported on macOS",
            );
            eprintln!("Skipping: OES_vertex_array_object is not supported");
        },
        _ => panic!(
            "WebGL 1 OES_vertex_array_object failed at step `{}`: {}",
            field("step"),
            field("detail"),
        ),
    }

    assert_eq!(
        delegate.crashes.get(),
        0,
        "The page should not have crashed"
    );

    drop(webview);
    drop(servo_test);
}
