/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// `D::Location`: https://html.spec.whatwg.org/multipage/#location
// The members that another origin reaches, and no more. Each records what it was called with.
[Exposed=Window]
interface Location {
  [CrossOriginWritable] attribute DOMString href;
  [CrossOriginCallable] undefined replace(DOMString url);
};
