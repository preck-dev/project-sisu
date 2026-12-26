# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""The browser's part of the trial (issue #1942): on Boa a shared owner of style data reports what it holds only
while it is the sole owner, as `Rc` and `Arc` do in `boa_gc`, so that no handle can be found twice."""

import sys

PATH = "components/script_bindings/trace.rs"
OLD = """unsafe impl<T: JSTraceable> CustomTraceable for ServoArc<T> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        mark(&**this);
    });
"""
NEW = """unsafe impl<T: JSTraceable> CustomTraceable for ServoArc<T> {
    js::custom_trace!(this, mark, mark_custom: CustomTraceable, {
        if cfg!(feature = "spidermonkey") || this.is_unique() {
            mark(&**this);
        }
    });
"""
with open(PATH, encoding="utf-8") as file:
    text = file.read()
if text.count(OLD) != 1:
    sys.exit(f"{PATH}: found {text.count(OLD)} times")
with open(PATH, "w", encoding="utf-8") as file:
    file.write(text.replace(OLD, NEW))
