// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Loops over the pixels of a picture (issue #561), beside the six kernels of
// docs/design/boa-swap/probe/bench/kernels.js and printed in the same way. They are in a file of their own, so
// that the total of the six stays what the plan's gate was measured with.
//
//   check      compares every byte with a color, as `checkCanvasRectColor` of the WebGL conformance tests does
//   grey       reads three bytes and writes three (Uint8ClampedArray, what a canvas gives)
//   blur       a mean of neighbours (Float32Array), with the edges left out
//   histogram  counts in a Uint32Array
(function () {
  "use strict";

  function picture(size, Kind) {
    var data = new Kind(size * size * 4), seed = 12345;
    for (var i = 0; i < data.length; i++) {
      seed = (seed * 1103 + 12345) & 0xffff;
      data[i] = seed >> 8;
    }
    return data;
  }

  function check(size) {
    var buf = new Uint8Array(size * size * 4).fill(127), color = [127, 128, 127, 126], errorRange = [1, 1, 1, 1];
    for (var i = 0; i < size * size; ++i) {
      var offset = i * 4;
      for (var j = 0; j < color.length; ++j) {
        if (Math.abs(buf[offset + j] - color[j]) > errorRange[j]) return "differs at " + i;
      }
    }
    return i;
  }

  function grey(size) {
    var data = picture(size, Uint8ClampedArray), sum = 0;
    for (var i = 0; i < data.length; i += 4) {
      var light = 0.3 * data[i] + 0.59 * data[i + 1] + 0.11 * data[i + 2];
      data[i] = light;
      data[i + 1] = light;
      data[i + 2] = light;
    }
    for (var k = 0; k < data.length; k += 97) sum += data[k];
    return sum;
  }

  function blur(size) {
    var from = new Float32Array(size * size), to = new Float32Array(size * size), sum = 0;
    for (var i = 0; i < from.length; i++) from[i] = i % 251;
    for (var y = 1; y < size - 1; y++) {
      for (var x = 1; x < size - 1; x++) {
        var at = y * size + x;
        to[at] = (from[at - 1] + from[at + 1] + from[at - size] + from[at + size]) * 0.25;
      }
    }
    for (var k = 0; k < to.length; k += 97) sum += to[k];
    return Math.round(sum);
  }

  function histogram(size) {
    var data = picture(size, Uint8Array), counts = new Uint32Array(256), sum = 0;
    for (var i = 0; i < data.length; i++) counts[data[i]]++;
    for (var k = 0; k < 256; k++) sum = (sum * 31 + counts[k]) % 1000003;
    return sum;
  }

  var kernels = [
    ["check(512)", function () { return check(512); }],
    ["grey(512)", function () { return grey(512); }],
    ["blur(512)", function () { return blur(512); }],
    ["histogram(512)", function () { return histogram(512); }]
  ];

  var total = 0;
  for (var k = 0; k < kernels.length; k++) {
    var t0 = Date.now();
    var result = kernels[k][1]();
    var ms = Date.now() - t0;
    total += ms;
    print("BENCH " + kernels[k][0] + " " + ms + " ms checksum " + result);
  }
  print("BENCH total " + total + " ms");
})();
