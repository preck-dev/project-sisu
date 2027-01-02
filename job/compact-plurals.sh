#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Boa fork, topic compact-plurals: the compact data made anew, a probe before and after, tests, Clippy, Test262.
set -u
unset CARGO_TARGET_DIR RUSTFLAGS
export RUSTUP_TOOLCHAIN=1.99.1 CARGO_INCREMENTAL=0
BASE=ccd1da0427c6fc61f964b4441b9894734db2508c
HEAD_=73cea56ab97e1b50716d6d446b0aabddd1d0129f
T262=48221d7c1f7745dc13e420a2e850a248c0b2afb4
R=$(realpath "$JOB_RESULTS")
W=$(mktemp -d)
F=annex-b,float16,intl_bundled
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

git clone -q https://github.com/Preckster/boa base && git -C base checkout -q "$BASE" || exit 1
git clone -q https://github.com/Preckster/boa head && git -C head fetch -q origin topic/compact-plurals &&
    git -C head checkout -q "$HEAD_" || exit 1

probe() { # side
    cargo build -q --locked --release -p boa_cli > "$R/build-$1.log" 2>&1
    echo "build $1: $?"
    timeout 900 ./target/release/boa "$R/probe.js" > "$R/$1.txt" 2>&1
    echo "probe $1: $? $(wc -l < "$R/$1.txt")"
}

echo "== base: the tool makes the committed file again"
cd "$W/base" || exit 1
probe base
cargo run -q --locked --release --bin gen-icu4x-data icu_experimental_compactdecimal > "$R/datagen-base.log" 2>&1
echo "datagen base: $?"
git status --short

echo "== head: the file made anew"
cd "$W/head" || exit 1
cargo run -q --locked --release --bin gen-icu4x-data icu_experimental_compactdecimal > "$R/datagen-head.log" 2>&1
echo "datagen head: $?"
git status --short
sha256sum "$data" "$W/base/$data"
ls -l "$data" "$W/base/$data"
cp "$data" "$R/"
grep -c 'Removed' "$R/datagen-head.log"
grep -E 'Removed .*/(ar|nl|vec)/' "$R/datagen-head.log"
probe head

echo "== format"
: > rustfmt.toml
cargo fmt --all
rm rustfmt.toml
git status --short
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

echo "== mutant: the old data (wants a failure of nf_compact_keeps_the_name_of_the_size)"
cp "$W/base/$data" "$data"
git -C "$W/base" show "HEAD:$data" > "$data"
cargo test --locked -p boa_engine --features $F --lib -- number_format 2>&1 |
    grep -E 'FAILED|^test result|^error|left:|right:|nf_compact' | head -12
cp "$R/$(basename $data)" "$data"

echo "== test262 intl402/NumberFormat"
for side in base head; do
    cd "$W/$side" || exit 1
    git checkout -q -- core/icu_provider/data
    [ $side = head ] && cp "$R/$(basename $data)" "$data"
    cargo build -q --locked --release -p boa_tester > "$R/tester-$side.log" 2>&1
    echo "tester build $side: $?"
    ./target/release/boa_tester run -O -s test/intl402/NumberFormat --test262-commit $T262 -o "$R/t262-$side" > "$R/t262-$side.log" 2>&1
    echo "tester $side: $?"
    tail -12 "$R/t262-$side.log"
done
before=$(find "$R/t262-base" -name latest.json | head -1)
after=$(find "$R/t262-head" -name latest.json | head -1)
"$W/head/target/release/boa_tester" compare "$before" "$after" | tee "$R/t262-compare.txt" | tail -30
echo "=== done"
