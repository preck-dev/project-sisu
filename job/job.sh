# Copyright (c) Preck.Dev
set -u
f=components/script/dom/globalscope/globalscope.rs
t() {
    echo "=== unit test: $1"
    cargo test --locked -p script_tests --no-default-features --features boa,gc-stress -- glue::a_port_that_is_gone glue::an_object_is_transferred
    echo "=== $1: status $?"
}
git apply job/before.diff && t "before (expected: fails)"; git checkout -q $f
git apply job/post_only.diff && t "only the post mutant (expected: fails)"; git checkout -q $f
t "with the change (expected: passes)"
echo "=== build"
./mach build --release --locked --media-stack dummy || exit 1
echo "=== 100 rounds"
./mach test-wpt --release --repeat 100 --log-raw "$JOB_RESULTS/wpt.raw" workers/shared-worker-identity.window.js
echo "=== wpt status $?"
echo "=== crashes: $(grep -c '"status": *"CRASH"' "$JOB_RESULTS/wpt.raw")"
echo "=== unknown port: $(grep -c 'unknown port' "$JOB_RESULTS/wpt.raw")"
echo "=== test ends: $(grep -c '"action": *"test_end"' "$JOB_RESULTS/wpt.raw")"
