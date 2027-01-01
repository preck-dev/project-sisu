<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->


# The HTTP cache in memory

The network keeps answers in memory so that a page that is loaded again does not fetch them
again (`components/net/http_cache.rs`). There is one such cache for ordinary browsing and one
for private browsing.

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
the cache, as it can with the limit of addresses. A cache kept apart by site (issue #2391)
keeps this one limit for all its parts together, so that keeping it apart gives no site a new
way to learn about another from what it pushes out.

These limits are about the bodies only. The pictures that are decoded from them are kept by the
page that shows them, and the text of its scripts by the script engine.
