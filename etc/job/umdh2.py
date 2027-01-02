# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Grown malloc of a umdh diff by group, and who asks for the LifoAlloc chunks."""

import collections
import re
import sys

stacks = []
cur = None
for line in open(sys.argv[1], errors="replace"):
    m = re.match(r"\s*\+\s+([0-9a-f]+) \(\s*[0-9a-f]+ -\s*[0-9a-f]+\)\s+[0-9a-f]+ allocs", line)
    if m:
        cur = [int(m.group(1), 16), []]
        stacks.append(cur)
    elif re.match(r"\s*-\s+[0-9a-f]+ \(", line):
        cur = None
    elif cur and "!" in line:
        cur[1].append(line.strip().split("+")[0].replace("preck_shell!", ""))

# First match wins, looked for in the whole stack.
GROUPS = [
    ("script engine", r"js::|JS::|JS[A-Z]\w*::|^js_|mozjs|NewStringDeflated|json_stringify"),
    ("painting (WebRender, Direct3D)", r"webrender|D3D|d3d|libGLES|libEGL|tiny_skia"),
    ("pictures", r"image::|pixels::|image_cache|png::|zune|jpeg|webp"),
    ("fonts", r"fonts?(_traits)?::|harfbuzz|hb_|dwrite|DWrite|skrifa"),
    ("style and selectors", r"style::|selectors::|cssparser"),
    ("layout", r"layout(_api)?::|taffy"),
    ("network and HTTP cache", r"net::|net_traits|hyper|rustls|h2::|aws_lc|crypt32"),
    ("DOM and other script bindings", r"script::|script_bindings|html5ever|markup5ever|xml5ever"),
]
total = sum(size for size, _ in stacks)
groups = collections.Counter()
lifo = collections.Counter()
plumbing = re.compile(r"LifoAlloc|^ntdll|^ucrtbase|malloc|realloc|calloc|js_arena|operator new|mozilla::|^moz_|alloc::")
for size, frames in stacks:
    text = "\n".join(frames)
    for name, pattern in GROUPS:
        if re.search(pattern, text, re.M):
            groups[name] += size
            break
    else:
        groups["other"] += size
    if "LifoAlloc" in text:
        own = [f for f in frames if not plumbing.search(f)]
        lifo[" <- ".join(x[:80] for x in own[:3])] += size
print("total %.0f MB, %d stacks" % (total / 1048576, len(stacks)))
for name, size in groups.most_common():
    print("%7.0f MB %4.1f %%  %s" % (size / 1048576, 100 * size / total, name))
print("LifoAlloc: %.0f MB" % (sum(lifo.values()) / 1048576))
for key, size in lifo.most_common(12):
    print("%7.1f %s" % (size / 1048576, key))
