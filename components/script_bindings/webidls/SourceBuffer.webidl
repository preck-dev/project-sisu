/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://w3c.github.io/media-source/#sourcebuffer
// No append window, no `sequence` mode and no `changeType` yet (issue #2699).

[Exposed=Window, Pref="dom_mediasource_enabled"]
interface SourceBuffer : EventTarget {
  readonly attribute boolean updating;
  [Throws] readonly attribute TimeRanges buffered;
  [SetterThrows] attribute double timestampOffset;

  attribute EventHandler onupdatestart;
  attribute EventHandler onupdate;
  attribute EventHandler onupdateend;
  attribute EventHandler onerror;
  attribute EventHandler onabort;

  [Throws] undefined appendBuffer(BufferSource data);
  [Throws] undefined abort();
  [Throws] undefined remove(double start, unrestricted double end);
};
