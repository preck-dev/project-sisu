#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Boa fork, topic compact-plurals: the compact data made anew, a probe, tests, Clippy, Test262.
set -u
unset CARGO_TARGET_DIR RUSTFLAGS
export RUSTUP_TOOLCHAIN=1.99.1 CARGO_INCREMENTAL=0
HEAD_=230248ad5c0143881ed1b5b419c29a8099e2e9af
T262=48221d7c1f7745dc13e420a2e850a248c0b2afb4
R=$(realpath "$JOB_RESULTS")
W=$(mktemp -d)
data=core/icu_provider/data/icu_experimental_compactdecimal.postcard
rustup toolchain install 1.99.1 --profile minimal -c clippy -c rustfmt > "$R/rustup.log" 2>&1

cd "$W" || exit 1
curl -sfL -o cldr.tgz https://registry.npmjs.org/cldr-numbers-full/-/cldr-numbers-full-48.2.0.tgz || exit 1
tar xzf cldr.tgz
{
    printf 'const locales = ['
    for d in package/main/*/; do printf '"%s",' "$(basename "$d")"; done
    printf '];\n'
    cat <<'JS'
const values = [];
for (let p = 3; p <= 14; p++) for (const m of [1, 2, 3, 11, 100]) values.push(m * 10 ** p);
const lines = [];
for (const locale of locales) {
    for (const compactDisplay of ['short', 'long']) {
        let line;
        try {
            const nf = new Intl.NumberFormat(locale, { notation: 'compact', compactDisplay });
            line = nf.resolvedOptions().locale + '\t' + values.map((v) => nf.format(v)).join('|');
        } catch (e) {
            line = 'THROW ' + e;
        }
        lines.push(locale + '\t' + compactDisplay + '\t' + line);
    }
}
console.log(lines.join('\n'));
JS
} > "$R/probe.js"

git clone -q https://github.com/Preckster/boa head && cd head && git checkout -q "$HEAD_" || exit 1

echo "== the file made anew"
cargo run -q --locked --release --bin gen-icu4x-data icu_experimental_compactdecimal > "$R/datagen-head.log" 2>&1
echo "datagen: $?"
git status --short
sha256sum "$data"
ls -l "$data"
cp "$data" "$R/"
grep -c 'Removed' "$R/datagen-head.log"
grep -E 'Removed .*/(ar|nl|vec)/' "$R/datagen-head.log"

echo "== probe"
cargo build -q --locked --release -p boa_cli > "$R/build-head.log" 2>&1
echo "build: $?"
timeout 900 ./target/release/boa "$R/probe.js" > "$R/head.txt" 2>&1
echo "probe: $? $(wc -l < "$R/head.txt")"

echo "== format"
: > rustfmt.toml
cargo fmt --all
rm rustfmt.toml
git diff -- '*.rs' > "$R/fmt.diff"
wc -l "$R/fmt.diff"

echo "== clippy"
cargo clippy -q --locked -p boa_engine -p gen-icu4x-data -p boa_icu_provider --features boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled --all-targets -- -D warnings > "$R/clippy.log" 2>&1
echo "clippy: $?"
grep -A8 -E '^(error|warning)' "$R/clippy.log" | head -40

echo "== tests, new data"
cargo test --locked -p boa_engine -p boa_icu_provider --features boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled --no-fail-fast > "$R/tests.log" 2>&1
echo "tests: $?"
grep -E '^error|FAILED|panicked|left:|right:' -A3 "$R/tests.log" | head -40
grep -E '^test result' "$R/tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'

echo "== test262 intl402/NumberFormat"
cargo build -q --locked --release -p boa_tester > "$R/tester-head.log" 2>&1
echo "tester build: $?"
./target/release/boa_tester run -O -s test/intl402/NumberFormat --test262-commit $T262 -o "$R/t262-head" > "$R/t262-head.log" 2>&1
echo "tester: $?"
tail -12 "$R/t262-head.log"
echo "=== done"
