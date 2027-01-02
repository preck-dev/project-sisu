#!/usr/bin/env bash

# Copyright (c) Preck.Dev

# Issue #2883: the Web Platform Tests with backdrop-filter, drawn with llvmpipe, with the blurred
# backdrop at full and at half size from one build. BENCH_FULL, which this job adds, takes full size.
# A job by hand, not for dev.
set -o errexit
set -o nounset
set -o pipefail

git log -1 --format=%H > "${JOB_RESULTS}/commit.txt"

sed -i 's/reduced_backdrop_blur: is_software(&webrender_gl.get_string(RENDERER)),/reduced_backdrop_blur: { let reduce = is_software(\&webrender_gl.get_string(RENDERER)) \&\& std::env::var_os("BENCH_FULL").is_none(); eprintln!("BENCH reduced={reduce}"); reduce },/' components/paint/painter.rs
grep -q 'BENCH_FULL' components/paint/painter.rs

./mach build --release
mapfile -t paths < <(
  echo tests/wpt/tests/css/filter-effects
  git grep -l "backdrop-filter" -- tests/wpt/tests/css ':!tests/wpt/tests/css/filter-effects' |
    grep -v -e '-ref\b' -e '/reference' -e '/support' -e '-expected' -e '\.css$' -e '\.js$'
)

run() { # name, then the paths
  local name="$1" status=0
  shift
  if [[ "${name}" == full* ]]; then export BENCH_FULL=1; else unset BENCH_FULL; fi
  timeout -k 30 3600 ./mach test-wpt --release --binary-arg=--pref=layout_css_backdrop_filter_enabled \
    --log-raw "${JOB_RESULTS}/wpt-${name}.log" "$@" > "${JOB_RESULTS}/wpt-${name}.out" 2>&1 || status=$?
  echo "wpt ${name}: exit ${status}, BENCH reduced=true $(grep -c 'BENCH reduced=true' "${JOB_RESULTS}/wpt-${name}.log" || true), reduced=false $(grep -c 'BENCH reduced=false' "${JOB_RESULTS}/wpt-${name}.log" || true)" >> "${JOB_RESULTS}/summary.md"
}

cat > "${JOB_RESULTS}/compare.py" <<'EOF'
import json, sys
folder, a, b = sys.argv[1:4]
def read(side):
    results = {}
    for line in open(f"{folder}/wpt-{side}.log"):
        event = json.loads(line)
        if event.get("action") == "test_status":
            results[(event["test"], event["subtest"])] = event["status"]
        elif event.get("action") == "test_end":
            results[(event["test"], "")] = event["status"]
    return results
x, y = read(a), read(b)
changed = [k for k in sorted(set(x) | set(y)) if x.get(k) != y.get(k)]
tests = sum(1 for k in x if not k[1])
with open(f"{folder}/summary.md", "a") as out:
    print(f"{a} against {b}: {tests} tests, {len(x)} and {len(y)} results, {len(changed)} changed", file=out)
    for key in changed:
        print(f"- {key[0]} {key[1]}: {x.get(key)} -> {y.get(key)}", file=out)
with open(f"{folder}/changed.txt", "w") as out:
    for test in sorted({k[0] for k in changed}):
        print("tests/wpt/tests" + test.split("?")[0], file=out)
EOF

run full "${paths[@]}"
run half "${paths[@]}"
python3 "${JOB_RESULTS}/compare.py" "${JOB_RESULTS}" full half
# What changed is run once more on each side, to tell a changed result from one that comes and goes.
if [[ -s "${JOB_RESULTS}/changed.txt" ]]; then
  mapfile -t again < "${JOB_RESULTS}/changed.txt"
  run full-again "${again[@]}"
  run half-again "${again[@]}"
  python3 "${JOB_RESULTS}/compare.py" "${JOB_RESULTS}" full-again half-again
fi
