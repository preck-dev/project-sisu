#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""call_share.py SYMBOLS OUT.json...: how much of the script thread's samples are the steps of a script's call and return
outside the machine's loop (own time of those functions), and how much the loop itself."""

import collections
import gzip
import json
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).parent
sys.path[:0] = [str(HERE.parent / "replay"), str(HERE.parent / "pages")]
import by_kind  # noqa: E402

STEP = re.compile(
    r"handle_call$|handle_return|function::function_call|Vm>::push_frame|check_runtime_limits|ClosedEnvironments as core::clone|"
    r"drop_glue::<boa_engine::vm::call_frame::CallFrame>|Stack>::(get_this|set_this)|call_without_frame|OperatorBody|"
    r"Context>::(bare_|handle_return)|Vec<boa_engine::value::JsValue>>::truncate|JsObject>::__call__|drop_call"
)
symbols = by_kind.Symbols(sys.argv[1])
for out in sys.argv[2:]:
    taken = json.load(gzip.open(out + ".prof.gz", "rt"))
    tid = by_kind.main_thread(taken["samples"])
    steps, total, loop = collections.Counter(), 0, 0
    for sample in taken["samples"]:
        if sample[1] != tid or not sample[4]:
            continue
        total += 1
        module, address = sample[4][0]
        name = symbols.name(address) if "servoshell" in module else "lib"
        if STEP.search(name):
            steps[re.sub(r"\[[0-9a-f]+\]", "", name)[-70:]] += 1
        elif by_kind.BOA_RUN.search(name):
            loop += 1
    print(
        f"{out}: {total} samples, the loop itself {100 * loop / total:.1f} %, steps of a call {100 * sum(steps.values()) / total:.1f} %"
    )
    for name, number in steps.most_common(12):
        print(f"   {100 * number / total:5.1f} %  {name}")
