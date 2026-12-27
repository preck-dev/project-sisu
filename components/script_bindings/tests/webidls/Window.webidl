/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// The global of the test build. It replaces `codegen/tests/webidls/Window.webidl`, which is a global of no parent,
// because the crate's own code asks of `D::Window` that it is a `GlobalScope` (`downcast`, `reflect_dom_object`)
// and has a `Document` (`callback.rs`). Everything else of the generator's file is kept.
// https://html.spec.whatwg.org/multipage/#the-window-object
[Global=Window, Exposed=Window]
interface Window : GlobalScope {
  [CrossOriginReadable] readonly attribute Window window;
  readonly attribute Document document;
  // Records the window that it was called on, for the tests of what another origin may call.
  [CrossOriginCallable] undefined postMessage(DOMString message);
};
