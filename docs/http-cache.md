<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->


# The HTTP cache in memory

The network keeps answers in memory so that a page that is loaded again does not fetch them
again (`components/net/http_cache.rs`). There is one such cache for ordinary browsing and one
for private browsing.

## Kept apart by site

An answer is found only by a request of the same site below the same site in the address field
(`CacheKey`, issue #2738, [the design](design/kept-apart.md)). So a page cannot learn by time what
another site has loaded: the same picture in the pages of two sites is fetched and kept twice. A
request that changes something at a server (`POST`, say) has the answers at its address asked for
again in its own part only. There is no setting for it.

On disk (off by default, `network_http_disk_cache_enabled`) the key is the two sites and the
address. What a page without a site of its own loads (a sandboxed frame, a `data:` page) is not
written to disk, and neither is what the browser itself asks for. The file of a version before
begins empty.

## Limits

Each of the two has both:

- at most 5,000 addresses (the preference `network_http_cache_size`);
- at most a thirty-second of the computer's memory in bodies, no less than 64 MiB and no more
  than 512 MiB. A computer with 8 GiB gets 256 MiB. Where the memory cannot be read it is
  256 MiB.

A whole answer of status 200 with text in it (`text/*`, JavaScript, JSON, XML) that came with
`Content-Encoding` or `Transfer-Encoding` gzip, deflate, Brotli or zstd is kept in those bytes,
if they are fewer, and unpacked each time it is used (issue #2576). The limit of bytes counts
what is kept. Over six recorded visits of large sites this kept 25 MiB in place of 87 MiB of
text. All else is kept unpacked, and so is what the disk cache holds or gives back.

Above the limit of bytes, the addresses used longest ago leave first, until the bodies take no
more than seven eighths of it. A body that is still arriving or that is being read stays, so
the cache can be above the limit for a while. An
address whose bodies take more than an eighth of the limit does not stay, so that one large
answer does not push out the rest. A body that broke off is not kept: nobody is answered with
it. An answer that has left is fetched again when it is next needed.

The limit is for the whole cache, not for each site. A page can notice that an answer has left
the cache, as it can with the limit of addresses. All the parts of the cache together have this
one limit, so that keeping them apart gives no site a new way to learn about another from what
it pushes out.

These limits are about the bodies only. The pictures that are decoded from them are kept by the
page that shows them, and the text of its scripts by the script engine.
