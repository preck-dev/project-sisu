/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://drafts.csswg.org/css-counter-styles-3/#the-csscounterstylerule-interface
// The descriptors, and a setter for the name, are not here yet.
[Exposed=Window]
interface CSSCounterStyleRule : CSSRule {
  readonly attribute DOMString name;
};

partial interface CSSRule {
  const unsigned short COUNTER_STYLE_RULE = 11;
};
