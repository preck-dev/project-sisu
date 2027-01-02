#!/usr/bin/env bash
# Boa fork, topic intl-digits: rustfmt as a patch, then Clippy and tests of the formatted tree.

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

set -u
unset CARGO_TARGET_DIR
export RUSTUP_TOOLCHAIN=1.99.1
out=$JOB_RESULTS
features=annex-b,float16
head=cdfd7df0a7daca7336c5a49818af4d75ede6672a
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
dir=$(mktemp -d "$RUNNER_TEMP/clone.XXXXXX")
trap 'rm -rf "$dir"' EXIT
git clone -q https://github.com/Preckster/boa "$dir/boa" && cd "$dir/boa" || exit 1
git checkout -q "$head" || exit 1

: > rustfmt.toml
cargo fmt --all
rm rustfmt.toml
git diff > "$out/fmt.patch"
git diff --stat
echo "== clippy"
cargo clippy -q --locked -p boa_engine -p boa_icu_provider -p gen-icu4x-data --features boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled --all-targets -- -D warnings > "$out/clippy.log" 2>&1
echo "clippy exit $?"
tail -20 "$out/clippy.log"
echo "== tests"
cargo test --locked -p boa_engine --features $features,intl_bundled > "$out/tests.log" 2>&1
echo "tests exit $?"
grep -E 'FAILED|panicked|^error' -A5 "$out/tests.log" | head -40
grep -E '^test result' "$out/tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'
echo "== nested empty loops (regress of the tree, 2 s and 3 GB for each)"
mkdir -p vendor/regress/examples
cat > vendor/regress/examples/nested.rs <<'RS'
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let re = regress::Regex::new(&a[1]).unwrap();
    match re.find(&a[2]) {
        None => println!("null"),
        Some(m) => {
            let g: Vec<String> = m
                .groups()
                .map(|r| r.map_or("-".into(), |r| format!("'{}'", &a[2][r])))
                .collect();
            println!("{}", g.join(" "));
        }
    }
}
RS
if cargo build -q --release -p regress --example nested; then
    bin=$(find target/release/examples -maxdepth 1 -name nested -type f)
    for p in '(?:(a?)+)*b' '(?:(a*)*)*b' '(?:(a?)+)b' '(?:(a?)*)*b' '(a*)*b' '(?:(a*)+)+b' '(?:a?)+' '((a?)*)*'; do
        for t in a aaa aaaaaaa aaaaaaaaaaaaaaa aaab; do
            s=$( (ulimit -v 3000000; timeout 2 "$bin" "$p" "$t") 2>&1 )
            rc=$?
            echo "$p $t rc=$rc $(echo "$s" | head -c 200 | tr '\n' ' ')"
        done
    done | tee "$out/nested.txt"
fi
echo done
