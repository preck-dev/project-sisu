#!/usr/bin/env bash
# Boa fork, topic using: the disposable stacks. Format, Clippy, tests, 3 mutants, Test262 -O.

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
head=175c4a2071c3933c67a179628cc416d512c14741
commit=48221d7c1f7745dc13e420a2e850a248c0b2afb4
rustup toolchain install 1.99.1 --profile minimal --component clippy,rustfmt
dir=$(mktemp -d "$RUNNER_TEMP/clone.XXXXXX")
trap 'rm -rf "$dir"' EXIT
git clone -q https://github.com/Preckster/boa "$dir/boa" && cd "$dir/boa" || exit 1
git checkout -q "$head" || exit 1

: > rustfmt.toml
cargo fmt --all
rm rustfmt.toml
git diff > "$out/fmt.patch"
echo "== fmt"
git diff --stat
echo "== clippy"
cargo clippy -q --locked -p boa_engine -p boa_string --features boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled --all-targets -- -D warnings > "$out/clippy.log" 2>&1
echo "clippy exit $?"
head -60 "$out/clippy.log"
echo "== tests"
cargo test --locked -p boa_engine --features $features,intl_bundled > "$out/tests.log" 2>&1
echo "tests exit $?"
grep -E 'FAILED|panicked|^error' -A8 "$out/tests.log" | head -80
grep -E '^test result' "$out/tests.log" | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'

f=core/engine/src/builtins/disposable_stack.rs
cp $f "$dir/stack.rs"
mutant() {
    echo "== mutant: $1 (wants a failure)"
    sed -i "$2" $f
    cmp -s $f "$dir/stack.rs" && echo "MUTANT NOT APPLIED"
    cargo test --locked -p boa_engine --features $features --lib -- disposable_stack 2>&1 |
        grep -E '^test |^test result|^error' | head -12
    cp "$dir/stack.rs" $f
}
mutant "errors are not joined" 's/Ok(JsError::from_opaque(joined.into()))/let _ = joined; Ok(JsError::from_opaque(JsValue::undefined()))/'
mutant "use(null) owes no await" 's/let owed = disposal.needs_await \&\& !disposal.has_awaited;/let owed = false;/'
mutant "dispose in the order of use" 's/resources.iter().rev()/resources.iter()/'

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
echo "== errors of the newly run tests that fail"
for t in \
language/statements/await-using/await-using-allows-null-initializer \
language/statements/await-using/await-using-allows-undefined-initializer \
language/statements/await-using/block-local-closure-get-before-initialization \
language/statements/await-using/block-local-use-before-initialization-in-declaration-statement \
language/statements/await-using/block-local-use-before-initialization-in-prior-statement \
language/statements/await-using/fn-name-arrow \
language/statements/await-using/fn-name-class \
language/statements/await-using/fn-name-cover \
language/statements/await-using/fn-name-fn \
language/statements/await-using/fn-name-gen \
language/statements/await-using/function-local-closure-get-before-initialization \
language/statements/await-using/function-local-use-before-initialization-in-declaration-statement \
language/statements/await-using/function-local-use-before-initialization-in-prior-statement \
language/statements/await-using/global-closure-get-before-initialization \
language/statements/await-using/global-use-before-initialization-in-declaration-statement \
language/statements/await-using/global-use-before-initialization-in-prior-statement \
language/statements/await-using/initializer-Symbol.asyncDispose-called-at-end-of-asyncfunctionbody \
language/statements/await-using/initializer-Symbol.asyncDispose-called-at-end-of-asyncgeneratorbody \
language/statements/await-using/initializer-Symbol.asyncDispose-called-if-subsequent-initializer-throws \
language/statements/await-using/initializer-Symbol.asyncDispose-disposed-at-end-of-imported-module \
language/statements/await-using/initializer-Symbol.asyncDispose-disposed-at-end-of-module \
language/statements/await-using/initializer-Symbol.dispose-called-at-end-of-asyncfunctionbody \
language/statements/await-using/initializer-Symbol.dispose-called-at-end-of-asyncgeneratorbody \
language/statements/await-using/initializer-Symbol.dispose-called-if-subsequent-initializer-throws \
language/statements/await-using/initializer-Symbol.dispose-disposed-at-end-of-imported-module \
language/statements/await-using/initializer-Symbol.dispose-disposed-at-end-of-module \
language/statements/await-using/syntax/await-using \
language/statements/await-using/syntax/await-using-allowed-at-top-level-of-module \
language/statements/await-using/syntax/await-using-allows-bindingidentifier \
language/statements/await-using/syntax/await-using-allows-multiple-bindings \
language/statements/await-using/throws-error-as-is-if-only-one-error-during-disposal \
language/statements/await-using/throws-if-initializer-Symbol.asyncDispose-property-is-null \
language/statements/await-using/throws-if-initializer-Symbol.asyncDispose-property-is-undefined \
language/statements/await-using/throws-if-initializer-Symbol.asyncDispose-property-not-callable \
language/statements/await-using/throws-if-initializer-Symbol.dispose-property-is-null \
language/statements/await-using/throws-if-initializer-Symbol.dispose-property-is-undefined \
language/statements/await-using/throws-if-initializer-Symbol.dispose-property-not-callable \
language/statements/await-using/throws-if-initializer-missing-both-Symbol.asyncDispose-and-Symbol.dispose \
language/statements/await-using/throws-if-initializer-not-object \
language/statements/using/function-local-closure-get-before-initialization \
language/statements/using/function-local-use-before-initialization-in-declaration-statement \
language/statements/using/function-local-use-before-initialization-in-prior-statement \
language/statements/using/initializer-disposed-at-end-of-asyncfunctionbody \
language/statements/using/initializer-disposed-at-end-of-asyncgeneratorbody \
language/statements/using/initializer-disposed-at-end-of-functionbody \
language/statements/using/initializer-disposed-at-end-of-generatorbody \
language/statements/using/initializer-disposed-at-end-of-imported-module \
language/statements/using/initializer-disposed-at-end-of-module \
language/statements/using/initializer-disposed-if-subsequent-initializer-throws \
language/statements/using/static-init-await-binding-valid \
language/statements/using/syntax/using \
language/statements/using/syntax/using-allowed-at-top-level-of-module \
language/statements/using/throws-error-as-is-if-only-one-error-during-disposal \
language/statements/using/throws-if-initializer-Symbol.dispose-property-is-null \
language/statements/using/throws-if-initializer-Symbol.dispose-property-is-undefined \
language/statements/using/throws-if-initializer-Symbol.dispose-property-not-callable \
language/statements/using/throws-if-initializer-missing-Symbol.dispose \
language/statements/using/throws-if-initializer-not-object \
staging/explicit-resource-management/async-disposal-from-sync-method-returning-a-promise \
staging/explicit-resource-management/await-using-dispose-method-throws \
staging/explicit-resource-management/await-using-dispose-method-throws-after-await \
staging/explicit-resource-management/await-using-in-async-function-call-with-await \
staging/explicit-resource-management/await-using-in-async-function-call-without-await \
staging/explicit-resource-management/await-using-in-async-generator-body \
staging/explicit-resource-management/await-using-in-top-level-module \
staging/explicit-resource-management/await-using-mixed-async-throws \
staging/explicit-resource-management/await-using-mixed-sync-throws \
staging/explicit-resource-management/await-using-mixed-throws-suppressed-error \
staging/explicit-resource-management/await-using-mixed-throws-suppressed-error-from-sync-and-async-disposals \
staging/explicit-resource-management/await-using-throws-from-symbol-dispose \
staging/explicit-resource-management/await-using-throws-suppressed-error-from-disposals \
staging/explicit-resource-management/await-using-throws-suppressed-error-from-try-and-disposal \
staging/explicit-resource-management/await-using-throws-suppressed-error-of-undefined \
staging/explicit-resource-management/await-using-user-code-throws-after \
staging/explicit-resource-management/await-using-user-code-throws-before \
staging/explicit-resource-management/await-using-with-no-async-dispose-method \
staging/explicit-resource-management/call-dispose-methods \
staging/explicit-resource-management/exception-handling \
staging/explicit-resource-management/using-with-null-or-undefined \
; do
    echo "=== $t"
    ./target/release/boa_tester run -O -vv --test262-commit $commit --suite "test/$t.js" 2>&1 | grep -iE "error|fail|result" | head -6
done > "$out/errors.log" 2>&1
echo done
