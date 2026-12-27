# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

import json

from wptserve.utils import isomorphic_decode


def main(request, response):
    """An empty script that keeps the `Referer` it was asked for with; with `read`, what was kept, or null."""
    key = request.GET.first(b"key")
    if b"read" in request.GET:
        return [(b"Content-Type", b"application/json")], json.dumps(request.server.stash.take(key))

    request.server.stash.put(key, {"referrer": isomorphic_decode(request.headers.get(b"Referer", b""))})
    return [(b"Content-Type", b"text/javascript"), (b"Cache-Control", b"no-store")], ""
