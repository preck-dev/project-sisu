// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Waits until module-errors.html lets it fail. The query names the copy.
await new Promise((_, reject) => {
  window.letFail[new URL(import.meta.url).search] = reject;
});
