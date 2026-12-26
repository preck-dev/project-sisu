# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Mutants of the young collections in the Boa fork (issue #1942)."""

LIB = "core/gc/src/lib.rs"
HEADER = "core/gc/src/internals/gc_header.rs"
TESTS = [["-p", "boa_gc"]]
CHECKS = """        #[cfg(debug_assertions)]
        check::nothing_reachable_is_dead(gc);
"""
MUTANTS = [
    ("without the check of what is reachable (should survive)", LIB, CHECKS, ""),
    ("handles to old nodes are counted", HEADER, "        if self.is_marked() {\n            return;", "        if false {\n            return;"),
    ("a full collection leaves the marks", HEADER, "        self.non_root_count.set(0);\n", "        self.reset_non_root_count();\n"),
    ("a full collection leaves the counts", HEADER, "        self.non_root_count.set(0);\n",
     "        self.non_root_count.set(self.non_root_count.get() & !MARK_MASK);\n"),
    ("no list of ephemerons whose key came late", LIB, "if unsafe { eph.as_ref() }.header().is_marked() {", "if false {"),
    ("the late ones are not looked at without new ephemerons", LIB, "weaks.is_empty() && late.is_empty()", "weaks.is_empty()"),
    ("one node too few is old", LIB, "strongs: gc.strongs.len(),", "strongs: gc.strongs.len().saturating_sub(1),"),
    ("one node too many is old", LIB, "strongs: gc.strongs.len(),", "strongs: gc.strongs.len() + 1,"),
    ("one ephemeron too few is old", LIB, "weaks: gc.weaks.len(),", "weaks: gc.weaks.len().saturating_sub(1),"),
    ("ephemerons with a dead key are not emptied", LIB, "            node.finalize_and_clear();\n", "            let _ = node;\n"),
    ("the new bytes are not counted from the start again", LIB, "        gc.runtime.new_bytes = 0;\n        external_memory",
     "        external_memory"),
    ("memory outside the heap is forgotten", LIB, "outside_old.saturating_add(share)", "outside_old.saturating_add(share * 0)"),
    ("no bound for memory outside the heap", LIB, "if gc.runtime.outside_reported.saturating_add(outside) > MOST_OUTSIDE {", "if false {"),
    ("new weak maps are not looked at", LIB, "retain_from(&mut gc.weak_maps, old.weak_maps,", "retain_from(&mut gc.weak_maps, usize::MAX,"),
    ("young collections also with the growth rule off", LIB, "control::young()\n            && control::growth()",
     "control::young()\n            && true"),
    ("a full collection covers new nodes only", LIB, "        Self::make_all_new(gc);\n", ""),
    ("the outside bytes stay after a full collection", LIB, "        gc.runtime.outside_old = 0;\n        gc.runtime.outside_reported = 0;\n        gc.runtime.young_rests", "        gc.runtime.outside_reported = 0;\n        gc.runtime.young_rests"),
    ("the reports are not counted from the start again", LIB, "        gc.runtime.outside_reported = 0;\n", ""),
    ("young collections never rest", LIB, "survived > new - new / 4 && control::young() > 0", "false"),
    ("young collections rest for good", LIB, "        gc.runtime.young_rests = false;\n", ""),
    ("large blocks count by their share", LIB, "            .min(outside);", "            .min(0);"),
]
