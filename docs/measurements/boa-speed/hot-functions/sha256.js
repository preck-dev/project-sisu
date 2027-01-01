// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// SHA-256 in the form of a common open library: the state in properties, one array used again for the words.
// After js-sha256 (https://github.com/emn178/js-sha256), which has this licence:
//
// Copyright (c) 2014-2026 Chen, Yi-Cyuan
//
// MIT License
//
// Permission is hereby granted, free of charge, to any person obtaining
// a copy of this software and associated documentation files (the
// "Software"), to deal in the Software without restriction, including
// without limitation the rights to use, copy, modify, merge, publish,
// distribute, sublicense, and/or sell copies of the Software, and to
// permit persons to whom the Software is furnished to do so, subject to
// the following conditions:
//
// The above copyright notice and this permission notice shall be
// included in all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
// MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
// LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
// WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

var print = typeof print === "function" ? print : console.log;
var K = [], SHIFT = [24, 16, 8, 0], END = [-2147483648, 8388608, 32768, 128], words = [];
(function () {
    var n = 2, i = 0;
    while (i < 64) {
        var prime = true;
        for (var f = 2; f * f <= n; f++) if (n % f === 0) { prime = false; break; }
        if (prime) { var c = Math.pow(n, 1 / 3); K[i++] = Math.floor((c - Math.floor(c)) * 4294967296); }
        n++;
    }
})();
function Sha() {
    words[0] = words[16] = words[1] = words[2] = words[3] = words[4] = words[5] = words[6] = words[7] = words[8] = words[9] = words[10] = words[11] = words[12] = words[13] = words[14] = words[15] = 0;
    this.blocks = words;
    this.h0 = 1779033703; this.h1 = 3144134277; this.h2 = 1013904242; this.h3 = 2773480762;
    this.h4 = 1359893119; this.h5 = 2600822924; this.h6 = 528734635; this.h7 = 1541459225;
    this.block = this.start = this.bytes = this.hBytes = 0;
    this.finalized = this.hashed = false;
    this.first = true;
}
Sha.prototype.update = function (text) {
    if (!this.finalized && "string" == typeof text) {
        for (var code, r, u = 0, length = text.length, w = this.blocks; u < length;) {
            for (this.hashed && (this.hashed = false, w[0] = this.block, w[16] = w[1] = w[2] = w[3] = w[4] = w[5] = w[6] = w[7] = w[8] = w[9] = w[10] = w[11] = w[12] = w[13] = w[14] = w[15] = 0), r = this.start; u < length && r < 64; ++u)
                (code = text.charCodeAt(u)) < 128 ? w[r >> 2] |= code << SHIFT[3 & r++] : code < 2048 ? (w[r >> 2] |= (192 | code >> 6) << SHIFT[3 & r++], w[r >> 2] |= (128 | 63 & code) << SHIFT[3 & r++]) : code < 55296 || code >= 57344 ? (w[r >> 2] |= (224 | code >> 12) << SHIFT[3 & r++], w[r >> 2] |= (128 | code >> 6 & 63) << SHIFT[3 & r++], w[r >> 2] |= (128 | 63 & code) << SHIFT[3 & r++]) : (code = 65536 + ((1023 & code) << 10 | 1023 & text.charCodeAt(++u)), w[r >> 2] |= (240 | code >> 18) << SHIFT[3 & r++], w[r >> 2] |= (128 | code >> 12 & 63) << SHIFT[3 & r++], w[r >> 2] |= (128 | code >> 6 & 63) << SHIFT[3 & r++], w[r >> 2] |= (128 | 63 & code) << SHIFT[3 & r++]);
            this.lastByteIndex = r;
            this.bytes += r - this.start;
            r >= 64 ? (this.block = w[16], this.start = r - 64, this.hash(), this.hashed = true) : this.start = r;
        }
        return this.bytes > 4294967295 && (this.hBytes += this.bytes / 4294967296 << 0, this.bytes = this.bytes % 4294967296), this;
    }
};
Sha.prototype.finalize = function () {
    if (!this.finalized) {
        this.finalized = true;
        var w = this.blocks, last = this.lastByteIndex;
        w[16] = this.block;
        w[last >> 2] |= END[3 & last];
        this.block = w[16];
        last >= 56 && (this.hashed || this.hash(), w[0] = this.block, w[16] = w[1] = w[2] = w[3] = w[4] = w[5] = w[6] = w[7] = w[8] = w[9] = w[10] = w[11] = w[12] = w[13] = w[14] = w[15] = 0);
        w[14] = this.hBytes << 3 | this.bytes >>> 29;
        w[15] = this.bytes << 3;
        this.hash();
    }
};
Sha.prototype.hash = function () {
    var n, t, r, c, i, w, s, G, D, o = this.h0, M = this.h1, z = this.h2, e = this.h3, A = this.h4, f = this.h5, L = this.h6, a = this.h7, Q = this.blocks;
    for (n = 16; n < 64; ++n) t = ((i = Q[n - 15]) >>> 7 | i << 25) ^ (i >>> 18 | i << 14) ^ i >>> 3, r = ((i = Q[n - 2]) >>> 17 | i << 15) ^ (i >>> 19 | i << 13) ^ i >>> 10, Q[n] = Q[n - 16] + t + Q[n - 7] + r << 0;
    for (D = M & z, n = 0; n < 64; n += 4) {
        this.first ? (w = 704751109, a = (i = Q[0] - 210244248) - 1521486534 << 0, e = i + 143694565 << 0, this.first = false) : (t = (o >>> 2 | o << 30) ^ (o >>> 13 | o << 19) ^ (o >>> 22 | o << 10), c = (w = o & M) ^ o & z ^ D, a = e + (i = a + (r = (A >>> 6 | A << 26) ^ (A >>> 11 | A << 21) ^ (A >>> 25 | A << 7)) + (A & f ^ ~A & L) + K[n] + Q[n]) << 0, e = i + (t + c) << 0);
        t = (e >>> 2 | e << 30) ^ (e >>> 13 | e << 19) ^ (e >>> 22 | e << 10), c = (s = e & o) ^ e & M ^ w, L = z + (i = L + (r = (a >>> 6 | a << 26) ^ (a >>> 11 | a << 21) ^ (a >>> 25 | a << 7)) + (a & A ^ ~a & f) + K[n + 1] + Q[n + 1]) << 0;
        t = ((z = i + (t + c) << 0) >>> 2 | z << 30) ^ (z >>> 13 | z << 19) ^ (z >>> 22 | z << 10), c = (G = z & e) ^ z & o ^ s, f = M + (i = f + (r = (L >>> 6 | L << 26) ^ (L >>> 11 | L << 21) ^ (L >>> 25 | L << 7)) + (L & a ^ ~L & A) + K[n + 2] + Q[n + 2]) << 0;
        t = ((M = i + (t + c) << 0) >>> 2 | M << 30) ^ (M >>> 13 | M << 19) ^ (M >>> 22 | M << 10), c = (D = M & z) ^ M & e ^ G, A = o + (i = A + (r = (f >>> 6 | f << 26) ^ (f >>> 11 | f << 21) ^ (f >>> 25 | f << 7)) + (f & L ^ ~f & a) + K[n + 3] + Q[n + 3]) << 0, o = i + (t + c) << 0;
    }
    this.h0 = this.h0 + o << 0, this.h1 = this.h1 + M << 0, this.h2 = this.h2 + z << 0, this.h3 = this.h3 + e << 0, this.h4 = this.h4 + A << 0, this.h5 = this.h5 + f << 0, this.h6 = this.h6 + L << 0, this.h7 = this.h7 + a << 0;
};
function sha(text) {
    var s = new Sha();
    s.update(text).finalize();
    return [s.h0, s.h1, s.h2, s.h3, s.h4, s.h5, s.h6, s.h7].map(function (h) { return ("0000000" + (h >>> 0).toString(16)).slice(-8); }).join("");
}
