#!/usr/bin/env bash
# Copyright (c) Preck.Dev
# Boa (fork), topic switch-table: tests, Clippy, format, Test262 before and after, mutants.
set -u
out="$JOB_RESULTS"
git clone -q https://github.com/Preckster/boa "$HOME/boa" && cd "$HOME/boa" || exit 1
git checkout -q topic/switch-table && git log -1 --oneline
git worktree add -q ../boa-base origin/preck-0.22 || exit 1
features=annex-b,float16,xsum
status=0
cargo fmt --check >"$out/fmt.diff" 2>&1 || { status=1; echo "fmt FAILED"; head -60 "$out/fmt.diff"; }
cargo clippy -p boa_engine --all-targets -- --deny warnings >"$out/clippy.log" 2>&1 || { status=1; echo "clippy FAILED"; grep -E -A14 "^(warning|error)" "$out/clippy.log" | head -80; }
cargo test -p boa_engine --features $features >"$out/test.log" 2>&1 || { status=1; echo "test FAILED"; }
grep -E "test result|FAILED|panicked|^error" "$out/test.log" | head -30
cargo test -p insta-bytecode >"$out/insta.log" 2>&1 || { status=1; echo "insta FAILED"; tail -30 "$out/insta.log"; }

suite=test/language/statements/switch
cargo run --release --bin boa_tester -- run -s $suite -vv >"$out/test262-after.log" 2>&1 || { status=1; echo "test262 after did not run"; }
ln -s "$HOME/boa/test262" ../boa-base/test262
(cd ../boa-base && cargo run --release --bin boa_tester -- run -s $suite -vv >"$out/test262-before.log" 2>&1) || { status=1; echo "test262 before did not run"; }
for side in before after; do
    echo "== Test262 $side"; tr '\r' '\n' <"$out/test262-$side.log" | grep -iE "fail|passed tests|total tests" | tail -20
done

# Each mutant takes one rule out; a test of switch_table has to fail.
mutant() {
    local name="$1" file="$2" script="$3"
    sed -i "$script" "$file"
    if git diff --quiet -- "$file"; then echo "mutant $name: NOT APPLIED"; status=1; return; fi
    if cargo test -p boa_engine --features $features --lib switch_table >"$out/mutant-$name.log" 2>&1; then
        echo "mutant $name: SURVIVED"; status=1
    else
        echo "mutant $name: $(grep -E "^test result|^error|FAILED" "$out/mutant-$name.log" | head -5)"
    fi
    git checkout -q -- "$file"
}
compiler=core/engine/src/bytecompiler/statement/switch.rs
vm=core/engine/src/vm/opcode/control_flow/jump.rs
mutant last-case-wins $compiler 's/entries\[slot\]\.get_or_insert(index);/entries[slot] = Some(index);/'
mutant fraction-matches $vm 's/\.filter(|number| number\.trunc() == \*number)/.filter(|number| !number.is_nan())/'
mutant doubles-never-match $vm 's/\.filter(|number| number\.trunc() == \*number)/.filter(|_| false)/'
mutant out-of-range-takes-last $vm 's/\.map_or(count, |entry| entry\.min(count));/.map_or(count, |entry| entry.min(count.saturating_sub(1)));/'
exit $status
