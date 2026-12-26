# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Processor time, peak memory and collections of scripts on several builds, in turns (issue #1942).

measure.py ROUNDS OUT.tsv KERNELS.js NAME=PROGRAM[@MIB]...    the table goes to stdout, every run to OUT.tsv
"""

import os
import re
import statistics
import subprocess
import sys
import tempfile

rounds, out, kernels = int(sys.argv[1]), sys.argv[2], sys.argv[3]
builds = {}
for word in sys.argv[4:]:
    name, program = word.split("=", 1)
    program, _, mib = program.partition("@")
    builds[name] = (program, mib)


def loop(count, body, before=""):
    return f"(function () {{ var sum = 0; {before} for (var k = 0; k < {count}; k++) {{ {body} }} console.log(sum); }})();"


SMALL = "var o = { a: k, b: { c: k } }; sum = (sum + o.b.c) % 1000003;"
SCRIPTS = {
    # What a page does: little lives, or much lives and little dies with it.
    "garbage": loop(3000000, SMALL),
    "held": loop(3000000, SMALL, "var held = []; for (var i = 0; i < 300000; i++) held.push({ id: i, next: { up: held[i >> 1] } });"),
    # A large tree whose nodes, all of them old, get new children again and again.
    "tree": loop(1500000, "var n = nodes[(k * 7919) % nodes.length]; n.child = { v: k, up: n }; sum = (sum + n.child.v) % 1000003;",
                 "var nodes = []; for (var i = 0; i < 200000; i++) nodes.push({ i: i, child: null });"),
    # The worst for young collections: everything lives for a while and then dies.
    "queue": loop(2000000, "ring[k % 100000] = { v: k, w: [k] }; sum = (sum + ring[(k * 31) % (k < 100000 ? k + 1 : 100000)].v) % 1000003;",
                  "var ring = [];"),
    "closures": loop(1500000, "var f = (function (n) { return function () { return n; }; })(k); sum = (sum + f()) % 1000003;"),
    "weak": loop(1000000, "var key = { i: k }; map.set(key, { back: key }); if (k % 10 === 0) keys[(k / 10) % 5000] = key; sum = (sum + map.get(key).back.i) % 1000003;",
                 "var map = new WeakMap(), keys = [];"),
    # Memory outside the heap.
    "buffers 1 MiB": loop(3000, "var a = new Uint8Array(1 << 20); a[5] = 1; sum += a[5];"),
    "buffers 4 KiB": loop(400000, "var a = new Uint8Array(4096); a[5] = 1; sum += a[5];"),
    "kept buffers": loop(1500000, "var o = { a: k }; sum = (sum + o.a) % 1000003; if (k % 1000 === 0) kept[(k / 1000) % 100] = new Uint8Array(1 << 18);",
                         "var kept = [];"),
    "strings": loop(1000000, "var o = { s: x + k }; sum = (sum + o.s.charCodeAt(150)) % 1000003;", "var x = 'x'.repeat(200);"),
    "named properties": loop(4000, "var o = {}; for (var j = 0; j < 1000; j++) o[names[j]] = j; sum = (sum + o.p7) % 1000003;",
                             "var names = []; for (var j = 0; j < 1000; j++) names.push('p' + j);"),
    "small arrays": loop(1500000, "var o = { l: [k, k + 1, k + 2] }; sum = (sum + o.l[1]) % 1000003;"),
}

work = tempfile.mkdtemp()
files = {}
for name, text in SCRIPTS.items():
    files[name] = os.path.join(work, name.replace(" ", "-") + ".js")
    with open(files[name], "w", encoding="utf-8") as file:
        file.write(text)
files["kernels"] = os.path.join(work, "kernels.js")
with open(kernels, encoding="utf-8") as source, open(files["kernels"], "w", encoding="utf-8") as file:
    file.write("var print = function (s) { console.log(s); };\n" + source.read())


def run(program, mib, script):
    environment = {**os.environ, "BOA_YOUNG": mib} if mib else dict(os.environ)
    errors = tempfile.TemporaryFile()
    said = tempfile.TemporaryFile()
    process = subprocess.Popen([program, script], stdout=said, stderr=errors, env=environment)
    _, status, used = os.wait4(process.pid, 0)
    process.returncode = status
    errors.seek(0)
    said.seek(0)
    text = errors.read().decode(errors="replace")
    # The kernels print their times, so only their checksums can be the same.
    answer = re.sub(r" [\d.]+ ms", "", said.read().decode(errors="replace"))
    if status:
        sys.exit(f"{program} {script}: status {status}\n{text[-2000:]}")
    runs = [(kind, int(micros)) for kind, micros in re.findall(r"^GC (\w+) (\d+) \d+$", text, re.M)]
    promoted = [(int(new), int(lived)) for new, lived in re.findall(r"^GCY (\d+) (\d+)$", text, re.M)]
    return {
        "seconds": used.ru_utime + used.ru_stime,
        "peak": used.ru_maxrss / 1024,
        "full": sum(kind == "full" for kind, _ in runs),
        "young": sum(kind == "young" for kind, _ in runs),
        "inside": sum(micros for _, micros in runs) / 1e6,
        "longest": max([micros for _, micros in runs], default=0) / 1e3,
        "new": sum(new for new, _ in promoted) / (1 << 20),
        "lived": sum(lived for _, lived in promoted) / (1 << 20),
        "answer": answer,
    }


FIELDS = ["seconds", "peak", "full", "young", "inside", "longest", "new", "lived"]
print("| Script | Build | Processor time, s: median (least to most) | of it in collections, s | full, young | longest, ms | peak, MiB | survived of new, MiB |")
print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |", flush=True)
wrong = False
with open(out, "w", encoding="utf-8") as table:
    print("script", "build", "round", *FIELDS, sep="\t", file=table)
    for script, path in files.items():
        results = {name: [] for name in builds}
        for number in range(rounds):
            for name, (program, mib) in builds.items():
                result = run(program, mib, path)
                results[name].append(result)
                print(script, name, number, *(f"{result[field]:.4f}" for field in FIELDS), sep="\t", file=table, flush=True)
        answers = {result["answer"] for each in results.values() for result in each}
        if script != "kernels" and len(answers) != 1:
            print(f"{script}: different answers {answers}")
            wrong = True
        for name, each in results.items():
            middle = {field: statistics.median(result[field] for result in each) for field in FIELDS}
            seconds = [result["seconds"] for result in each]
            print(f"| {script} | {name} | {middle['seconds']:.2f} ({min(seconds):.2f} to {max(seconds):.2f}) | {middle['inside']:.2f} | "
                  f"{middle['full']:.0f}, {middle['young']:.0f} | {max(result['longest'] for result in each):.0f} | {middle['peak']:.0f} | "
                  f"{middle['lived']:.0f} of {middle['new']:.0f} |", flush=True)
sys.exit(wrong)
