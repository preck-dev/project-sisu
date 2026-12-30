#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What a browser needs of an engine's process, asked of v8-blood and of V8 itself: limits.py PROGRAM...

`no new machine code` starts the program with the kernel's own ban (PR_SET_MDWE): memory cannot become executable after
it was mapped. That is the part of our lockdown that a program notices first.
"""

import ctypes
import os
import subprocess
import sys
import time

BAN = 65  # PR_SET_MDWE, with PR_MDWE_REFUSE_EXEC_GAIN
CASES = [
    ("a small script", [], "print(1 + 1)", False),
    ("a small script, --jitless", ["--jitless"], "print(1 + 1)", False),
    ("no new machine code", [], "print(1 + 1)", True),
    ("no new machine code, --jitless", ["--jitless"], "print(1 + 1)", True),
    ("no new machine code, --jitless, with a collection", ["--jitless", "--expose-gc"], "let a=[];for(let i=0;i<1e6;i++)a.push({i});gc();print(a.length,/a+b/.test('aab'))", True),
    ("a worker in an endless loop is ended", [], "const w=new Worker('for(;;);',{type:'string'});const t=performance.now();while(performance.now()-t<300);w.terminateAndWait?w.terminateAndWait():w.terminate();print('ended')", False),
    ("a heap over its limit of 64 MB", ["--max-heap-size=64"], "const a=[];try{for(;;)a.push(new Array(1000).fill(1.5))}catch(e){print('caught '+e)}", False),
    ("array buffers without end", [], "const a=[];try{for(let i=0;i<4000;i++)a.push(new ArrayBuffer(1<<30));print('made '+a.length)}catch(e){print('caught '+e+' after '+a.length)}", False),
    ("a text of 2^30", [], "try{print('x'.repeat(2**30).length)}catch(e){print('caught '+e)}", False),
    ("endless recursion", [], "function f(){return f()+1}try{f()}catch(e){print('caught '+e)}", False),
    ("Intl", [], "print(typeof Intl, (1234.5).toLocaleString('de-DE'))", False),
    ("WebAssembly", [], "print(typeof WebAssembly)", False),
]  # fmt: skip


def main() -> None:
    os.makedirs("out-limits", exist_ok=True)
    print("program\tcase\texit\tseconds\toutput")
    for program in sys.argv[1:]:
        for number, (name, flags, text, banned) in enumerate(CASES):
            path = f"out-limits/{number}.js"
            with open(path, "w", encoding="utf-8") as handle:
                handle.write(text + "\n")

            def ban() -> None:
                libc = ctypes.CDLL(None, use_errno=True)
                if libc.prctl(BAN, 1, 0, 0, 0) != 0:
                    raise OSError(ctypes.get_errno(), "prctl")

            start = time.monotonic()
            try:
                done = subprocess.run([program, *flags, path], capture_output=True, text=True, errors="replace", timeout=60,
                                      preexec_fn=ban if banned else None)  # fmt: skip
                code, output = str(done.returncode), (done.stdout + done.stderr).strip()
            except subprocess.TimeoutExpired:
                code, output = "killed after 60 s", ""
            output = " / ".join(output.splitlines()[:3])[:240]
            print(f"{program}\t{name}\t{code}\t{time.monotonic() - start:.2f}\t{output}", flush=True)


if __name__ == "__main__":
    main()
