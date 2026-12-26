#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# The fork's topic fold-parentheses merged into its base: tests, format, Clippy (issue #2019). Not for merging.
set -o errexit
set -o nounset
set -o pipefail
unset RUSTFLAGS
export RUSTC_WRAPPER="" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
R="${JOB_RESULTS}"
status=0
git clone -q https://github.com/Preckster/boa /tmp/boa-merge
cd /tmp/boa-merge
git config user.name job
git config user.email job@example.org
base="840367e494dbd0c5d5f764b13871f5eae90b8cb1"
head="f8b3d260b00055f3964d7352dbf6391097609a54"
features="boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum"
git checkout -q "${base}"
git merge -q --no-edit "${head}"
echo "tree $(git rev-parse 'HEAD^{tree}')"
test "$(git rev-parse 'HEAD^{tree}')" = 60594072a411a0deee06a0ea39baeb5d416bfed5

cargo fmt --all --check > "${R}/fmt.diff" 2>&1 && echo "format clean" || { echo "format failed"; status=1; }

cargo test --no-fail-fast -p boa_engine --features "${features}" > "${R}/tests.log" 2>&1 && echo "tests passed" || { echo "tests failed"; status=1; }
grep -a -E 'Running|^test result|FAILED|panicked|^error|folded_parentheses' "${R}/tests.log" || true

cargo clippy -p boa_engine --all-targets --features "${features}" -- --deny warnings > "${R}/clippy.log" 2>&1 && echo "clippy clean" || { echo "clippy failed"; status=1; }
grep -a -E -A6 '^(error|warning)' "${R}/clippy.log" | head -40 || true
exit "${status}"
