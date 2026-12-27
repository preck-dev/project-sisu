/* Copyright (c) Preck.Dev

   This Source Code Form is subject to the terms of the Mozilla Public
   License, v. 2.0. If a copy of the MPL was not distributed with this
   file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// The service worker of service-worker.html (issue #1307): it loads a system font by its name,
// which asks the font service on the manager's channel. The font does not have to exist.
new FontFace("smoke", "local(DejaVu Sans)").load().catch(function () {});
