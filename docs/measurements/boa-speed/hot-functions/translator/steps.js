// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// A small interpreter of our own in the manner of the group at position 14: its program is an array of bytes, its state
// an object whose property names come out of a list of texts, and its steps are functions in a list.
// `form` 0: as there. 1: the names written out. 2: besides, registers of their own for whole numbers only.
var print = typeof print === "function" ? print : console.log;
var NAMES = ["at", "slots"], CODE = [];
function byteListed(s) { return CODE[s[NAMES[0]]++]; }
function wordListed(s) { return CODE[s[NAMES[0]]++] | CODE[s[NAMES[0]]++] << 8; }
function getListed(s, n) { return s[NAMES[1]][n]; }
function setListed(s, n, v) { s[NAMES[1]][n] = v; }
function wordNamed(s) { return CODE[s.at++] | CODE[s.at++] << 8; }
function getNamed(s, n) { return s.slots[n]; }
function setNamed(s, n, v) { s.slots[n] = v; }
var LISTED = [
    function (s) { var a = wordListed(s), b = wordListed(s), to = wordListed(s); setListed(s, to, getListed(s, a) + getListed(s, b) | 0); },
    function (s) { var a = wordListed(s), b = wordListed(s); setListed(s, 3, getListed(s, a) < getListed(s, b)); },
    function (s) { var to = wordListed(s); if (getListed(s, 3)) s[NAMES[0]] = to; },
];
function runListed(s) {
    while (s[NAMES[0]] < CODE.length) LISTED[wordListed(s)](s);
    return getListed(s, 0);
}
function runNamed(s) {
    while (s.at < CODE.length) {
        var op = wordNamed(s), a, b, to;
        if (op === 0) { a = wordNamed(s); b = wordNamed(s); to = wordNamed(s); setNamed(s, to, getNamed(s, a) + getNamed(s, b) | 0); }
        else if (op === 1) { a = wordNamed(s); b = wordNamed(s); setNamed(s, 3, getNamed(s, a) < getNamed(s, b) ? 1 : 0); }
        else { to = wordNamed(s); if (getNamed(s, 3)) s.at = to; }
    }
    return getNamed(s, 0);
}
// slots: 0 sum, 1 counter, 2 one, 3 condition, 4 limit. sum += counter; counter += one; counter < limit; if so, again.
[0, 0, 1, 0, 0, 1, 2, 1, 1, 1, 4, 2, 0].forEach(function (word) { CODE.push(word & 255, word >> 8); });
(function () {
    var form = typeof FORM === "number" ? FORM : 0, all = 0;
    for (var i = 0; i < 300; i++) {
        var state = { at: 0, slots: form < 2 ? [0, 0, 1, 0, 300, "a text", null] : [0, 0, 1, 0, 300] };
        all = all + (form === 0 ? runListed(state) : runNamed(state)) | 0;
    }
    print(all);
})();
