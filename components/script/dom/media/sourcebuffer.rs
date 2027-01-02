/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;

use crate::dom::eventtarget::EventTarget;

/// <https://w3c.github.io/media-source/#dom-sourcebuffer>
///
/// Nothing makes one yet: no type is supported, so `addSourceBuffer` always throws.
#[dom_struct]
#[allow(dead_code)]
pub(crate) struct SourceBuffer {
    eventtarget: EventTarget,
}
