/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `copyTexImage2D`, `copyTexSubImage2D` and `readPixels` of what holds no pixels: a rectangle that
//! is not wholly in the framebuffer, and images that nothing was drawn to. And copies of an image
//! into itself (#1142). A program of its own, because it chooses Mesa's renderer for the whole
//! process.
use std::rc::Rc;

use servo::{JSValue, WebViewBuilder};
use servo_config::prefs::Preferences;
use url::Url;

use crate::common::{ServoTest, WebViewDelegateImpl, evaluate_javascript};

/// Says "ok", or what is wrong. The framebuffer that is read is white all over.
const COPIES: &str = r#"
(() => {
  const problems = [];

  // Whether the texture that is bound, `size` texels wide and high, is white in the rectangle
  // and has `outside` in every channel elsewhere.
  function check(gl, what, size, [left, bottom, right, top], outside, mayBeEmpty) {
    const texture = gl.getParameter(gl.TEXTURE_BINDING_2D);
    const framebuffer = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
    checkRead(gl, what, size, [left, bottom, right, top], outside, mayBeEmpty);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  }

  // The same for the framebuffer that is bound. With `mayBeEmpty` 0 is right in the rectangle too.
  function checkRead(gl, what, size, [left, bottom, right, top], outside, mayBeEmpty = false) {
    const texels = new Uint8Array(size * size * 4).fill(0x77);
    gl.readPixels(0, 0, size, size, gl.RGBA, gl.UNSIGNED_BYTE, texels);
    let wrongInside = 0, wrongOutside = 0, notZero = 0;
    for (let i = 0; i < texels.length; i++) {
      const x = (i >> 2) % size, y = Math.floor((i >> 2) / size);
      const inside = x >= left && x < right && y >= bottom && y < top;
      if (texels[i] === (inside ? 255 : outside)) continue;
      if (inside && mayBeEmpty && texels[i] === 0) continue;
      if (inside) wrongInside++; else wrongOutside++;
      notZero += texels[i] !== 0;
    }
    const error = gl.getError();
    if (wrongInside || wrongOutside || error) {
      problems.push(`${what}: ${wrongInside} bytes are wrong inside and ${wrongOutside} outside, ` +
                    `${notZero} of them not 0, error ${error}`);
    }
  }

  // A texture of `size` by `size` texels, bound, with `value` in every byte.
  function filled(gl, size, value) {
    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, size, size, 0, gl.RGBA, gl.UNSIGNED_BYTE,
                  new Uint8Array(size * size * 4).fill(value));
    return texture;
  }

  for (const kind of ["webgl", "webgl2"]) {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 64;
    const gl = canvas.getContext(kind);
    if (!gl) {
      problems.push(`no ${kind}`);
      continue;
    }
    gl.clearColor(1, 1, 1, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);

    // The memory that the next textures and renderbuffers get has been used.
    const dirty = () => {
      const used = [];
      for (let i = 0; i < 16; i++) used.push(filled(gl, 256, 0xAB));
      gl.finish();
      used.forEach(texture => gl.deleteTexture(texture));
    };
    dirty();

    const image = (x, y, size) => {
      gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
      gl.copyTexImage2D(gl.TEXTURE_2D, 0, gl.RGBA, x, y, size, size, 0);
    };
    image(-10, -20, 256);
    check(gl, `${kind}, over all edges`, 256, [10, 20, 74, 84], 0);
    image(40, 50, 256);
    check(gl, `${kind}, over the far edges`, 256, [0, 0, 24, 14], 0);
    for (const far of [-1000, 1000, -2147483648, 2147483647]) {
      image(far, 0, 256);
      check(gl, `${kind}, beside it at ${far}`, 256, [0, 0, 0, 0], 0);
    }
    image(8, 8, 32);
    check(gl, `${kind}, inside`, 32, [0, 0, 32, 32], 0);

    filled(gl, 256, 0x55);
    gl.copyTexSubImage2D(gl.TEXTURE_2D, 0, 5, 6, -10, -20, 100, 100);
    check(gl, `${kind}, a part over all edges`, 256, [15, 26, 79, 90], 0x55);
    filled(gl, 256, 0x55);
    gl.copyTexSubImage2D(gl.TEXTURE_2D, 0, 5, 6, 64, 0, 100, 100);
    check(gl, `${kind}, a part beside it`, 256, [0, 0, 0, 0], 0x55);

    // A framebuffer of the page's own is smaller than the canvas. WebGL 2 can read one and draw
    // to the other.
    const small = filled(gl, 16, 255);
    const target = kind === "webgl2" ? gl.READ_FRAMEBUFFER : gl.FRAMEBUFFER;
    gl.bindFramebuffer(target, gl.createFramebuffer());
    gl.framebufferTexture2D(target, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, small, 0);
    image(-4, -4, 256);
    check(gl, `${kind}, a framebuffer of the page`, 256, [4, 4, 20, 20], 0);

    const nothing = [0, 0, 0, 0], corner = [0, 0, 16, 16], all = [0, 0, 256, 256];
    const attach = (where, texture, side = gl.TEXTURE_2D) =>
      gl.framebufferTexture2D(where, gl.COLOR_ATTACHMENT0, side, texture, 0);
    const framebuffer = (where, texture, side) => {
      const made = gl.createFramebuffer();
      gl.bindFramebuffer(where, made);
      if (texture) attach(where, texture, side);
      return made;
    };

    // Each side of a cube map has a size of its own. On Windows the texels of a cube map whose
    // sides differ do not arrive in the copy, so inside they may be 0 there. Outside they have to
    // be 0 everywhere.
    const cubeMap = sizeOf => {
      const made = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_CUBE_MAP, made);
      for (let side = 0; side < 6; side++) {
        const size = sizeOf(side);
        gl.texImage2D(gl.TEXTURE_CUBE_MAP_POSITIVE_X + side, 0, gl.RGBA, size, size, 0, gl.RGBA,
                      gl.UNSIGNED_BYTE, new Uint8Array(size * size * 4).fill(255));
      }
      return made;
    };
    const cube = cubeMap(side => side ? 16 : 256), evenCube = cubeMap(() => 16);
    for (const [name, source, mayBeEmpty] of [
      ["a cube map with sides of two sizes", cube, onWindows],
      ["a cube map with sides of one size", evenCube, false],
    ]) {
      for (const side of ["NEGATIVE_X", "POSITIVE_Y"]) {
        framebuffer(target, source, gl[`TEXTURE_CUBE_MAP_${side}`]);
        dirty();
        image(0, 0, 256);
        check(gl, `${kind}, the side ${side} of ${name}`, 256, corner, 0, mayBeEmpty);
      }
    }

    // A cube map is no 2D texture, so the framebuffer keeps the one that it has.
    framebuffer(target, small);
    attach(target, cube);
    if (gl.getError() !== gl.INVALID_OPERATION) problems.push(`${kind}: a cube map as 2D`);
    dirty();
    image(0, 0, 256);
    check(gl, `${kind}, after a cube map was refused`, 256, corner, 0);

    // The texture of two framebuffers gets smaller.
    const shared = filled(gl, 256, 255);
    const first = framebuffer(target, shared);
    framebuffer(target, shared);
    if (kind === "webgl2") gl.bindFramebuffer(target, first);
    gl.bindTexture(gl.TEXTURE_2D, shared);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 16, 16, 0, gl.RGBA, gl.UNSIGNED_BYTE,
                  new Uint8Array(16 * 16 * 4).fill(255));
    if (kind === "webgl") gl.bindFramebuffer(target, first);
    dirty();
    image(0, 0, 256);
    check(gl, `${kind}, a texture that got smaller`, 256, corner, 0);

    // A renderbuffer with new storage is empty, whatever was drawn to the old one, and whichever
    // of its framebuffers is bound then.
    const format = kind === "webgl2" ? gl.RGBA8 : gl.RGBA4;
    const renderbuffer = size => {
      const made = gl.createRenderbuffer();
      gl.bindRenderbuffer(gl.RENDERBUFFER, made);
      gl.renderbufferStorage(gl.RENDERBUFFER, format, size, size);
      return made;
    };
    const attachBuffer = (where, buffer) =>
      gl.framebufferRenderbuffer(where, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, buffer);
    for (const bound of ["the canvas", "another"]) {
      for (const how of ["read", "copied"]) {
        const buffer = renderbuffer(128);
        const [drawn, other] = [0, 1].map(() => {
          const made = framebuffer(gl.FRAMEBUFFER);
          attachBuffer(gl.FRAMEBUFFER, buffer);
          gl.clear(gl.COLOR_BUFFER_BIT);
          return made;
        });
        gl.bindFramebuffer(gl.FRAMEBUFFER, bound === "another" ? other : null);
        dirty();
        gl.renderbufferStorage(gl.RENDERBUFFER, format, 256, 256);
        gl.bindFramebuffer(gl.FRAMEBUFFER, drawn);
        const what = `${kind}, a renderbuffer with new storage, ${bound} bound, ${how}`;
        if (how === "read") {
          checkRead(gl, what, 256, nothing, 0);
        } else {
          image(0, 0, 256);
          check(gl, what, 256, nothing, 0);
        }
      }
    }

    // An image is not copied into itself, and stays as it is. The other levels and sides of its
    // texture are other images.
    const gives = (what, expected, copy) => {
      copy();
      const error = gl.getError();
      if (error !== expected) problems.push(`${kind}, ${what}: error ${error}`);
    };
    const into = (side, level, x, y, size, format = gl.RGBA) =>
      gl.copyTexImage2D(side, level, format, x, y, size, size, 0);
    const partInto = side => gl.copyTexSubImage2D(side, 0, 0, 0, 8, 8, 16, 16);
    for (const where of new Set([target, gl.FRAMEBUFFER])) {
      const own = filled(gl, 256, 0x55);
      framebuffer(where, own);
      for (const [how, copy] of [
        ["of the same size", () => into(gl.TEXTURE_2D, 0, 0, 0, 256)],
        ["of a smaller size", () => into(gl.TEXTURE_2D, 0, 0, 0, 128)],
        ["over the edges", () => into(gl.TEXTURE_2D, 0, -8, -8, 256)],
        ["in another format", () => into(gl.TEXTURE_2D, 0, 0, 0, 256, gl.RGB)],
        ["in part", () => partInto(gl.TEXTURE_2D)],
      ]) {
        const what = `an image into itself, ${how}, bound to ${where}`;
        gives(what, gl.INVALID_OPERATION, copy);
        checkRead(gl, `${kind}, ${what}`, 256, nothing, 0x55);
      }
      gives("another level", gl.NO_ERROR, () => into(gl.TEXTURE_2D, 1, 0, 0, 128));
      checkRead(gl, `${kind}, after a copy into another level`, 256, nothing, 0x55);
    }
    framebuffer(target, evenCube, gl.TEXTURE_CUBE_MAP_POSITIVE_X);
    gl.bindTexture(gl.TEXTURE_CUBE_MAP, evenCube);
    for (const [name, expected] of [
      ["POSITIVE_X", gl.INVALID_OPERATION],
      ["NEGATIVE_X", gl.NO_ERROR],
    ]) {
      const side = gl[`TEXTURE_CUBE_MAP_${name}`];
      gives(`+X into a part of ${name}`, expected, () =>
        gl.copyTexSubImage2D(side, 0, 0, 0, 8, 8, 8, 8));
      gives(`+X into ${name}`, expected, () => into(side, 0, 0, 0, 16));
    }
    checkRead(gl, `${kind}, a side after copies from it`, 16, corner, 0);

    // A framebuffer that was not bound keeps a texture that is deleted. A new texture is another
    // image, also when GL gives it the name of the deleted one.
    const gone = filled(gl, 256, 255);
    const holder = framebuffer(target, gone);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.deleteTexture(gone);
    gl.bindFramebuffer(target, holder);
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
    gives("a deleted texture into a new one", gl.NO_ERROR, () => into(gl.TEXTURE_2D, 0, 0, 0, 256));
    check(gl, `${kind}, a copy of a deleted texture`, 256, all, 0);

    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    if (kind === "webgl") continue;

    // The image that is read is the one that the page chose with `readBuffer`.
    const unread = filled(gl, 256, 255), chosen = filled(gl, 256, 255);
    framebuffer(gl.READ_FRAMEBUFFER, unread);
    gl.framebufferTexture2D(
      gl.READ_FRAMEBUFFER, gl.COLOR_ATTACHMENT1, gl.TEXTURE_2D, chosen, 0);
    gl.readBuffer(gl.COLOR_ATTACHMENT1);
    gives("the chosen image", gl.INVALID_OPERATION, () => partInto(gl.TEXTURE_2D));
    gl.bindTexture(gl.TEXTURE_2D, unread);
    gives("the image that is not chosen", gl.NO_ERROR, () => partInto(gl.TEXTURE_2D));
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);

    // What is read is the framebuffer for reading, not the one for drawing.
    for (const how of ["read", "copied", "copied in part"]) {
      dirty();
      const buffer = renderbuffer(256);
      framebuffer(gl.READ_FRAMEBUFFER);
      attachBuffer(gl.READ_FRAMEBUFFER, buffer);
      const what = `a renderbuffer that nothing was drawn to, ${how}`;
      if (how === "read") {
        checkRead(gl, what, 256, nothing, 0);
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
        continue;
      }
      if (how === "copied") {
        image(0, 0, 256);
      } else {
        filled(gl, 256, 0x55);
        gl.copyTexSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 0, 0, 256, 256);
      }
      check(gl, what, 256, nothing, 0);
    }

    // Alpha cannot come from an image without it, whatever is bound for drawing.
    const opaque = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, opaque);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB, 16, 16, 0, gl.RGB, gl.UNSIGNED_BYTE, null);
    framebuffer(gl.READ_FRAMEBUFFER, opaque);
    image(0, 0, 16);
    if (gl.getError() !== gl.INVALID_OPERATION) problems.push("alpha from an image without it");
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);

    // A framebuffer whose images differ in size is not complete, so clearing it does nothing, and
    // the renderbuffer is still one that nothing was drawn to.
    dirty();
    const buffer = renderbuffer(256);
    const other = filled(gl, 256, 255);
    const mixed = framebuffer(gl.FRAMEBUFFER);
    attachBuffer(gl.FRAMEBUFFER, buffer);
    const attachOther = texture => gl.framebufferTexture2D(
      gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT1, gl.TEXTURE_2D, texture, 0);
    attachOther(other);
    framebuffer(gl.FRAMEBUFFER, other);
    gl.bindFramebuffer(gl.FRAMEBUFFER, mixed);
    gl.bindTexture(gl.TEXTURE_2D, other);
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, 16, 16);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (gl.getError() !== gl.INVALID_FRAMEBUFFER_OPERATION) problems.push("images of two sizes");
    attachOther(null);
    checkRead(gl, "after images of two sizes", 256, nothing, 0);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);

    // An image goes to the framebuffer at the target that the page names.
    const large = filled(gl, 256, 255);
    framebuffer(gl.FRAMEBUFFER, small);
    framebuffer(gl.DRAW_FRAMEBUFFER, small);
    attach(gl.READ_FRAMEBUFFER, large);
    dirty();
    image(0, 0, 256);
    check(gl, "an image for the framebuffer that is read", 256, all, 0);

    // A deleted framebuffer is bound nowhere, so the canvas is read.
    const deleted = framebuffer(gl.FRAMEBUFFER, large);
    gl.deleteFramebuffer(deleted);
    dirty();
    image(0, 0, 256);
    check(gl, "after a framebuffer was deleted", 256, [0, 0, 64, 64], 0);

    // Both framebuffers stay bound when the canvas gets a size.
    framebuffer(gl.READ_FRAMEBUFFER, large);
    framebuffer(gl.DRAW_FRAMEBUFFER, small);
    canvas.width = 64;
    dirty();
    image(0, 0, 256);
    check(gl, "after the canvas got a size", 256, all, 0);
  }
  return problems.join("; ") || "ok";
})()
"#;

/// Says "ok", or what is wrong: attachments that were never drawn to, blits from outside of the
/// framebuffer that is read, and which image is attached (#1158).
const ATTACHMENTS: &str = r#"
(() => {
  const problems = [];
  const context = kind => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 16;
    return canvas.getContext(kind, {antialias: false});
  };
  const buffer = (gl, format, size) => {
    const made = gl.createRenderbuffer();
    gl.bindRenderbuffer(gl.RENDERBUFFER, made);
    gl.renderbufferStorage(gl.RENDERBUFFER, format, size, size);
    return made;
  };
  const framebuffer = gl => {
    const made = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, made);
    return made;
  };
  const texture = (gl, size, value) => {
    const made = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, made);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, size, size, 0, gl.RGBA, gl.UNSIGNED_BYTE,
                  new Uint8Array(size * size * 4).fill(value));
    return made;
  };
  const attach = (gl, point, texture) =>
    gl.framebufferTexture2D(gl.FRAMEBUFFER, point, gl.TEXTURE_2D, texture, 0);
  const attachBuffer = (gl, point, buffer) =>
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, point, gl.RENDERBUFFER, buffer);
  const noError = (gl, what, expected = 0) => {
    const error = gl.getError();
    if (error !== expected) problems.push(`${what}: error ${error}`);
  };

  // Draws white all over with `drawArrays(gl.TRIANGLES, 0, 3)`, in the middle of the depth.
  const prepareToDraw = gl => {
    const program = gl.createProgram();
    for (const [kind, source] of [
      [gl.VERTEX_SHADER, `attribute vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }`],
      [gl.FRAGMENT_SHADER, `void main() { gl_FragColor = vec4(1.0); }`],
    ]) {
      const shader = gl.createShader(kind);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.bindAttribLocation(program, 0, "p");
    gl.linkProgram(program);
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  };

  // GL may give the name of a deleted object to a new one. A framebuffer that was not bound keeps
  // the deleted one, and nothing attaches the new one in its place.
  {
    const gl = context("webgl");
    prepareToDraw(gl);
    const type = point => gl.getFramebufferAttachmentParameter(
      gl.FRAMEBUFFER, point, gl.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE);
    // One of several new ones gets the name. Whatever is drawn is behind their depth.
    const newBuffers = format => {
      gl.clearDepth(0);
      for (let i = 0; i < 8; i++) {
        framebuffer(gl);
        attach(gl, gl.COLOR_ATTACHMENT0, texture(gl, 16, 0));
        attachBuffer(gl, format === gl.DEPTH_STENCIL ? gl.DEPTH_STENCIL_ATTACHMENT
                                                     : gl.DEPTH_ATTACHMENT, buffer(gl, format, 16));
        gl.clear(gl.DEPTH_BUFFER_BIT);
      }
      gl.clearDepth(1);
    };
    const drawsWhite = what => {
      const status = gl.checkFramebufferStatus(gl.FRAMEBUFFER);
      if (status !== gl.FRAMEBUFFER_COMPLETE) problems.push(`${what}: status ${status}`);
      gl.enable(gl.DEPTH_TEST);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      gl.disable(gl.DEPTH_TEST);
      const pixels = new Uint8Array(16 * 16 * 4);
      gl.readPixels(0, 0, 16, 16, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      const count = pixels.reduce((count, value) => count + (value !== 255), 0);
      if (count) problems.push(`${what}: ${count} bytes are not drawn`);
      noError(gl, what);
    };

    for (const [what, format, held, emptied] of [
      ["a deleted depth", gl.DEPTH_COMPONENT16, "DEPTH_ATTACHMENT", "DEPTH_STENCIL_ATTACHMENT"],
      ["a deleted depth and stencil", gl.DEPTH_STENCIL, "DEPTH_STENCIL_ATTACHMENT",
       "DEPTH_ATTACHMENT"],
    ]) {
      const holder = framebuffer(gl);
      attach(gl, gl.COLOR_ATTACHMENT0, texture(gl, 16, 0));
      const old = buffer(gl, format, 16);
      attachBuffer(gl, gl[held], old);
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.deleteRenderbuffer(old);
      newBuffers(format);
      gl.bindFramebuffer(gl.FRAMEBUFFER, holder);
      noError(gl, `${what}, before`);
      attachBuffer(gl, gl[emptied], null);
      for (const point of [gl.DEPTH_ATTACHMENT, gl.STENCIL_ATTACHMENT]) {
        if (type(point) !== gl.NONE) problems.push(`${what}: ${type(point)} is at ${point}`);
      }
      drawsWhite(what);
      attachBuffer(gl, gl[held], old);
      noError(gl, `${what}, attached by the page`, gl.INVALID_OPERATION);
      drawsWhite(`${what}, attached by the page`);
    }

    // It is taken out when another one is deleted, and no longer counts for the status: its size
    // was another one than that of the rest.
    {
      const holder = framebuffer(gl);
      attach(gl, gl.COLOR_ATTACHMENT0, texture(gl, 16, 0));
      const old = buffer(gl, gl.DEPTH_COMPONENT16, 8);
      attachBuffer(gl, gl.DEPTH_ATTACHMENT, old);
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.deleteRenderbuffer(old);
      gl.bindFramebuffer(gl.FRAMEBUFFER, holder);
      const other = buffer(gl, gl.DEPTH_STENCIL, 16);
      attachBuffer(gl, gl.DEPTH_STENCIL_ATTACHMENT, other);
      gl.deleteRenderbuffer(other);
      drawsWhite("after the other one was deleted");
    }

    // The same with a texture.
    const holder = framebuffer(gl);
    const old = texture(gl, 16, 255);
    attach(gl, gl.DEPTH_ATTACHMENT, old);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.deleteTexture(old);
    for (let i = 0; i < 8; i++) texture(gl, 16, 255);
    gl.bindFramebuffer(gl.FRAMEBUFFER, holder);
    attachBuffer(gl, gl.DEPTH_STENCIL_ATTACHMENT, null);
    if (type(gl.DEPTH_ATTACHMENT) !== gl.NONE) problems.push("a deleted texture is attached again");
    noError(gl, "a deleted texture");
    attach(gl, gl.COLOR_ATTACHMENT0, old);
    noError(gl, "a deleted texture, attached by the page", gl.INVALID_OPERATION);

    // Deleting a framebuffer once more leaves the bound one alone that has its name now.
    const deleted = framebuffer(gl);
    gl.deleteFramebuffer(deleted);
    for (let i = 0; i < 8; i++) {
      const bound = framebuffer(gl);
      gl.deleteFramebuffer(deleted);
      if (gl.getParameter(gl.FRAMEBUFFER_BINDING) !== bound) {
        problems.push(`framebuffer ${i} is not bound any more`);
      }
    }
    noError(gl, "a framebuffer that is deleted twice");
  }

  // WebGL 1: a side of a cube map is at the point for depth. What comes and goes at the point for
  // depth and stencil takes it out of GL's framebuffer, and it is put back.
  {
    const gl = context("webgl");
    const cube = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_CUBE_MAP, cube);
    for (let side = 0; side < 6; side++) {
      gl.texImage2D(gl.TEXTURE_CUBE_MAP_POSITIVE_X + side, 0, gl.RGBA, 16, 16, 0, gl.RGBA,
                    gl.UNSIGNED_BYTE, null);
    }
    framebuffer(gl);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.TEXTURE_CUBE_MAP_NEGATIVE_Y,
                            cube, 0);
    const face = () => gl.getFramebufferAttachmentParameter(
      gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.FRAMEBUFFER_ATTACHMENT_TEXTURE_CUBE_MAP_FACE);
    if (face() !== gl.TEXTURE_CUBE_MAP_NEGATIVE_Y) problems.push(`the control: side ${face()}`);
    attachBuffer(gl, gl.DEPTH_STENCIL_ATTACHMENT, buffer(gl, gl.DEPTH_STENCIL, 16));
    attachBuffer(gl, gl.DEPTH_STENCIL_ATTACHMENT, null);
    if (face() !== gl.TEXTURE_CUBE_MAP_NEGATIVE_Y) problems.push(`attached again: side ${face()}`);
    noError(gl, "a side of a cube map");
  }

  const gl = context("webgl2");
  const [first, second] = [gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1];
  const size = 256;

  // The memory that the next renderbuffers get has been used.
  const dirty = () => {
    const used = [];
    for (let i = 0; i < 16; i++) used.push(texture(gl, size, 0xAB));
    gl.finish();
    used.forEach(texture => gl.deleteTexture(texture));
  };
  const wrong = (expected, integers = false) => {
    const pixels = new (integers ? Uint32Array : Uint8Array)(size * size * 4).fill(0x77);
    gl.readPixels(0, 0, size, size, integers ? gl.RGBA_INTEGER : gl.RGBA,
                  integers ? gl.UNSIGNED_INT : gl.UNSIGNED_BYTE, pixels);
    return pixels.reduce((count, value) => count + (value !== expected), 0);
  };
  const reads = (what, expected, integers) => {
    const count = wrong(expected, integers);
    if (count) problems.push(`${what}: ${count} values are wrong`);
    noError(gl, what);
  };

  // What was never drawn to is read as zeros, whatever the page has set.
  for (const [what, format, point, set] of [
    ["not drawn to", gl.RGBA8, first, () => gl.drawBuffers([gl.NONE])],
    ["the second one", gl.RGBA8, second, () => gl.readBuffer(second)],
    ["nothing is drawn", gl.RGBA8, first, () => gl.enable(gl.RASTERIZER_DISCARD)],
    ["integers", gl.RGBA8UI, first, () => {}],
    ["integers, the second one", gl.RGBA8UI, second, () => gl.readBuffer(second)],
  ]) {
    for (const target of ["FRAMEBUFFER", "READ_FRAMEBUFFER"]) {
      dirty();
      const image = buffer(gl, format, size);
      const made = framebuffer(gl);
      attachBuffer(gl, point, image);
      set();
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.bindFramebuffer(gl[target], made);
      reads(`${what}, bound to ${target}`, 0, format === gl.RGBA8UI);
      gl.disable(gl.RASTERIZER_DISCARD);
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    }
  }

  // Only that is cleared: the image beside it keeps its pixels.
  dirty();
  framebuffer(gl);
  attach(gl, first, texture(gl, size, 255));
  attachBuffer(gl, second, buffer(gl, gl.RGBA8, size));
  gl.drawBuffers([first, second]);
  reads("the image beside it", 255);
  gl.readBuffer(second);
  reads("the image that is cleared", 0);

  // GL finds a framebuffer with two numbers of samples incomplete and clears nothing. The
  // renderbuffer is still one that nothing was drawn to.
  const samples = gl.getInternalformatParameter(gl.RENDERBUFFER, gl.RGBA8, gl.SAMPLES);
  if (samples && samples.length) {
    const many = gl.createRenderbuffer();
    gl.bindRenderbuffer(gl.RENDERBUFFER, many);
    gl.renderbufferStorageMultisample(gl.RENDERBUFFER, samples[0], gl.RGBA8, size, size);
    dirty();
    framebuffer(gl);
    attachBuffer(gl, second, buffer(gl, gl.RGBA8, size));
    attachBuffer(gl, first, many);
    gl.readBuffer(second);
    wrong(0);
    noError(gl, "two numbers of samples", gl.INVALID_FRAMEBUFFER_OPERATION);
    attachBuffer(gl, first, null);
    reads("after two numbers of samples", 0);
  }

  // A renderbuffer that is there for its depth only is not cleared for its stencil. That is done
  // when it is there for both: then the stencil is 0 everywhere, and each pixel is drawn.
  {
    prepareToDraw(gl);
    dirty();
    const both = buffer(gl, gl.DEPTH24_STENCIL8, size);
    framebuffer(gl);
    attach(gl, first, texture(gl, size, 0));
    attachBuffer(gl, gl.DEPTH_ATTACHMENT, both);
    gl.clear(gl.COLOR_BUFFER_BIT);
    attachBuffer(gl, gl.DEPTH_STENCIL_ATTACHMENT, both);
    gl.enable(gl.STENCIL_TEST);
    gl.stencilFunc(gl.EQUAL, 0, 0xFF);
    gl.viewport(0, 0, size, size);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.disable(gl.STENCIL_TEST);
    reads("where the stencil is 0", 255);
  }

  // A blit leaves the pixels as they are whose source lies outside.
  const blit = (what, sourceSize, [sx0, sy0, sx1, sy1], [dx0, dy0, dx1, dy1]) => {
    const drawn = framebuffer(gl);
    attach(gl, first, texture(gl, 16, 0x55));
    // Whether a pixel is in the destination and its center comes from inside the source.
    const inside = (at, start, end, first, last) => {
      const source = first + (at + 0.5 - start) * (last - first) / (end - start);
      return at >= Math.min(start, end) && at < Math.max(start, end) &&
             source >= 0 && source < sourceSize;
    };
    // Without an argument it reads the framebuffer that is bound for reading.
    return read => {
      if (read !== undefined) gl.bindFramebuffer(gl.READ_FRAMEBUFFER, read);
      gl.blitFramebuffer(sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1, gl.COLOR_BUFFER_BIT, gl.NEAREST);
      noError(gl, what);
      gl.bindFramebuffer(gl.FRAMEBUFFER, drawn);
      const pixels = new Uint8Array(16 * 16 * 4);
      gl.readPixels(0, 0, 16, 16, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      let count = 0;
      for (let i = 0; i < pixels.length; i++) {
        const x = (i >> 2) % 16, y = i >> 6;
        const written = inside(x, dx0, dx1, sx0, sx1) && inside(y, dy0, dy1, sy0, sy1);
        count += pixels[i] !== (written ? 255 : 0x55);
      }
      if (count) problems.push(`a blit, ${what}: ${count} bytes are wrong`);
    };
  };
  const white = framebuffer(gl);
  attach(gl, first, texture(gl, 4, 255));
  for (const [what, source, destination] of [
    ["inside", [0, 0, 4, 4], [2, 2, 14, 14]],
    ["over all edges", [-2, -2, 6, 6], [4, 4, 12, 12]],
    ["larger", [-2, -2, 6, 6], [0, 0, 16, 16]],
    ["mirrored", [6, -2, -2, 6], [0, 16, 16, 0]],
    ["beside it", [8, 8, 12, 12], [0, 0, 4, 4]],
    // The center of the one pixel comes from just behind the last texel.
    ["smaller", [0, 0, 8, 8], [3, 3, 4, 4]],
  ]) {
    blit(what, 4, source, destination)(white);
  }

  // From the canvas, which is white.
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  gl.clearColor(1, 1, 1, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);
  blit("from the canvas", 16, [0, 0, 32, 32], [3, 3, 4, 4])(null);

  // The framebuffer that is read got smaller while it was bound: its texture tells only the last
  // one that it was attached to.
  {
    const shrinks = texture(gl, 8, 255);
    const read = framebuffer(gl);
    attach(gl, first, shrinks);
    framebuffer(gl);
    attach(gl, first, shrinks);
    const run = blit("from a smaller texture", 4, [0, 0, 8, 8], [3, 3, 4, 4]);
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, read);
    gl.bindTexture(gl.TEXTURE_2D, shrinks);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 4, 4, 0, gl.RGBA, gl.UNSIGNED_BYTE,
                  new Uint8Array(4 * 4 * 4).fill(255));
    // It is not bound again, because the browser looks at its size then.
    run();
  }

  // A framebuffer that was not bound keeps a renderbuffer that is deleted. A new one is another
  // image, also when GL gives it the name of the deleted one.
  {
    const holder = framebuffer(gl);
    const old = buffer(gl, gl.DEPTH24_STENCIL8, 16);
    attachBuffer(gl, gl.DEPTH_ATTACHMENT, old);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.deleteRenderbuffer(old);
    const other = buffer(gl, gl.DEPTH24_STENCIL8, 16);
    gl.deleteRenderbuffer(old);
    if (gl.getParameter(gl.RENDERBUFFER_BINDING) !== other) problems.push("the other is not bound");
    gl.bindFramebuffer(gl.FRAMEBUFFER, holder);
    attachBuffer(gl, gl.STENCIL_ATTACHMENT, other);
    const status = gl.checkFramebufferStatus(gl.FRAMEBUFFER);
    if (status !== gl.FRAMEBUFFER_UNSUPPORTED) problems.push(`two images: status ${status}`);
    noError(gl, "two images");
    gl.getFramebufferAttachmentParameter(
      gl.FRAMEBUFFER, gl.DEPTH_STENCIL_ATTACHMENT, gl.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE);
    noError(gl, "two images as one", gl.INVALID_OPERATION);
    gl.deleteRenderbuffer(other);
    // The object is what the browser knows; the type would be asked of GL.
    const attached = point => gl.getFramebufferAttachmentParameter(
      gl.FRAMEBUFFER, point, gl.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME);
    if (attached(gl.DEPTH_ATTACHMENT) !== old) problems.push("the deleted one is gone");
    if (attached(gl.STENCIL_ATTACHMENT) !== null) problems.push("the other is still there");
    noError(gl, "after the other was deleted");

    // The same with textures.
    const texturesHolder = framebuffer(gl);
    const oldTexture = texture(gl, 16, 255);
    attach(gl, first, oldTexture);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.deleteTexture(oldTexture);
    const otherTexture = texture(gl, 16, 255);
    gl.bindFramebuffer(gl.FRAMEBUFFER, texturesHolder);
    attach(gl, second, otherTexture);
    gl.deleteTexture(otherTexture);
    if (attached(first) !== oldTexture) problems.push("the deleted texture is gone");
    if (attached(second) !== null) problems.push("the other texture is still there");
    noError(gl, "after the other texture was deleted");

    const layers = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, layers);
    gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.RGBA8, 16, 16, 2);
    gl.deleteTexture(layers);
    gl.framebufferTextureLayer(gl.FRAMEBUFFER, second, layers, 0, 1);
    noError(gl, "a layer of a deleted texture", gl.INVALID_OPERATION);
  }
  return problems.join("; ") || "ok";
})()
"#;

/// WebGL gives 0 for what a copy has no pixels for, and leaves the texels of an older texture as
/// they are. Mesa's `llvmpipe` clears the memory of each new texture, so that a page would see
/// zeros without our doing; `softpipe` does not.
#[test]
fn test_what_a_page_reads_where_nothing_was_drawn() {
    // SAFETY: this is the only test of the program, and no other thread has been started yet that
    // reads the environment.
    unsafe {
        std::env::set_var("GALLIUM_DRIVER", "softpipe");
        // Mesa gives the name of a deleted object to a new one, as other drivers do.
        std::env::set_var("reuse_gl_names", "true");
    }

    let servo_test = ServoTest::new_with_builder(|builder| {
        let mut preferences = Preferences::default();
        preferences.network_proxy_mode = "none".into();
        preferences.dom_webgl2_enabled = true;
        builder.preferences(preferences)
    });
    let delegate = Rc::new(WebViewDelegateImpl::default());
    let webview = WebViewBuilder::new(servo_test.servo(), servo_test.rendering_context.clone())
        .url(Url::parse("data:text/html,<!DOCTYPE html>").unwrap())
        .delegate(delegate.clone())
        .build();
    let script = format!("const onWindows = {};\n{COPIES}", cfg!(windows));
    for script in [script.as_str(), ATTACHMENTS] {
        assert_eq!(
            evaluate_javascript(&servo_test, webview.clone(), script),
            Ok(JSValue::String("ok".into())),
        );
    }
}
