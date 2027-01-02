#!/usr/bin/env bash
# Boa fork, topic intl-digits: makes the decimal data, then checks the topic.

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
commit=48221d7c1f7745dc13e420a2e850a248c0b2afb4
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
dir=$(mktemp -d "$RUNNER_TEMP/clone.XXXXXX")
trap 'rm -rf "$dir"' EXIT
git clone -q https://github.com/Preckster/boa "$dir/boa" && cd "$dir/boa" || exit 1
git checkout -q topic/intl-digits || exit 1
git rev-parse HEAD

: > rustfmt.toml
echo "== fmt"
cargo fmt --all --check > "$out/fmt.diff" 2>&1
echo "fmt exit $?"
head -40 "$out/fmt.diff"
rm rustfmt.toml

data=core/icu_provider/data
cp $data/icu_decimal.postcard "$dir/old.postcard"
echo "== data"
cargo run -q --locked --release -p gen-icu4x-data -- icu_decimal > "$out/gen.log" 2>&1
echo "gen exit $?"
grep -E '^error|panicked' -A5 "$out/gen.log" | head -30
git status --short
ls -l "$dir/old.postcard" $data/icu_decimal.postcard
cp $data/icu_decimal.postcard "$out/icu_decimal.postcard"

echo "== clippy"
cargo clippy -q --locked -p boa_engine -p boa_icu_provider -p gen-icu4x-data --features boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled --all-targets -- -D warnings > "$out/clippy.log" 2>&1
echo "clippy exit $?"
tail -30 "$out/clippy.log"

echo "== tests"
cargo test --locked -p boa_engine --features $features,intl_bundled > "$out/tests.log" 2>&1
echo "tests exit $?"
grep -E 'FAILED|panicked|^error' -A5 "$out/tests.log" | head -60
grep -E '^test result' "$out/tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'
cargo test --locked -p boa_icu_provider > "$out/provider.log" 2>&1
echo "provider tests exit $?"

echo "== probe"
cat > "$dir/probe.js" <<'JS'
for (const l of ['pa-PK', 'pa-Arab-PK', 'pa-Arab', 'uz-AF', 'uz-Arab-AF', 'uz-Arab'])
    console.log(l, new Intl.NumberFormat(l).resolvedOptions().numberingSystem, new Intl.NumberFormat(l).format(1234.5));
for (const calendar of ['ethioaa', 'iso8601', 'islamic', 'gregory']) {
    const f = new Intl.DateTimeFormat('en', { calendar, timeZone: 'UTC' });
    const l = new Intl.DateTimeFormat('en', { calendar, timeZone: 'UTC', dateStyle: 'long' });
    console.log(calendar, f.resolvedOptions().calendar, f.format(0), '|', l.format(0));
}
JS
cargo run -q --locked --release -p boa_cli -- "$dir/probe.js" > "$out/probe.log" 2>&1
echo "probe exit $?"
head -30 "$out/probe.log"

echo "== mutants (each wants a failure)"
mutant() {
    echo "-- $1"
    cargo test --locked -p boa_engine --features $features,intl_bundled --lib -- builtins::intl 2>&1 |
        grep -E 'FAILED|^test result|^error' | head -8
}
cp $data/icu_decimal.postcard "$dir/new.postcard"
cp "$dir/old.postcard" $data/icu_decimal.postcard
mutant "the data as before"
cp "$dir/new.postcard" $data/icu_decimal.postcard
f=core/engine/src/builtins/intl/date_time_format
sed -i 's/None | Some(HijriCalendarAlgorithm::Rgsa)$/Some(HijriCalendarAlgorithm::Rgsa)/' $f/mod.rs
git diff --stat -- $f/mod.rs | tail -1
mutant "islamic is not replaced"
git checkout -q -- $f/mod.rs
sed -i 's/CalendarAlgorithm::Iso8601 => true,/CalendarAlgorithm::Iso8601 => false,/' $f/options.rs
git diff --stat -- $f/options.rs | tail -1
mutant "iso8601 is refused"
git checkout -q -- $f/options.rs

echo "== test262"
runtime='boa_runtime = { version = "~0.22.0", path = "core/runtime"'
sed -i "s|^${runtime} }|${runtime}, default-features = false }|" Cargo.toml
if cargo build -q --locked --release -p boa_tester --no-default-features --features annex-b,boa_engine/xsum,boa_engine/intl_bundled > "$out/build.log" 2>&1; then
    ./target/release/boa_tester run -O --test262-commit $commit -o "$out/t262" > "$out/t262.log" 2>&1 || echo "tester $?"
    tail -5 "$out/t262.log"
    cp "$(find "$out/t262" -name latest.json)" "$out/after.json"
    rm -rf "$out/t262"
else
    echo "build failed"
    tail -20 "$out/build.log"
fi
echo done
