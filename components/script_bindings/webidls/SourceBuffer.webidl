/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://w3c.github.io/media-source/#sourcebuffer
// The members come with the reading of the segments (issue #2699).

[Exposed=Window, Pref="dom_mediasource_enabled"]
interface SourceBuffer : EventTarget {
};
