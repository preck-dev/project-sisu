# Copyright (c) Preck.Dev
# :has() (issue 2202), pull request 2226, the later siblings only for a sibling combinator in a
# list. Three parts: 1 format, engine tests and probe; 2 web platform tests; 3 times of pages with
# :has(), without the restyle of later siblings and with it as it is now.
set -x
export LIBGL_ALWAYS_SOFTWARE=1
R="$JOB_RESULTS"
S="$R/summary.txt"
: >"$S"

release() { ./mach build --release >"$R/build-$1.log" 2>&1; }

case "$JOB_PART" in
1)
    ./mach test-unit -p servo test_has_ >"$R/unit.log" 2>&1
    echo "unit exit $?" >>"$S"
    rustfmt --check components/layout/relative_selectors.rs components/servo/tests/has_selector.rs \
        components/script/dom/node/node.rs >"$R/fmt.txt" 2>&1
    echo "fmt exit $?" >>"$S"
    rustfmt --edition 2024 --check \
        "${CARGO_HOME:-$HOME/.cargo}"/git/checkouts/stylo-*/56813f3/style/invalidation/element/invalidation_map.rs \
        >"$R/fmt-stylo.txt" 2>&1
    echo "fmt-stylo exit $?" >>"$S"
    release head || exit 1
    ./target/release/servoshell --headless --exit "$PWD/etc/job/has2/probe.html" 2>&1 | grep PROBE | tee "$R/probe.txt"
    ;;
2)
    release head || exit 1
    ./mach test-wpt --release css/selectors --log-raw "$R/selectors.log" >"$R/selectors.txt" 2>&1
    echo "wpt selectors exit $?" >>"$S"
    ./mach test-wpt --release css/css-scoping shadow-dom --log-raw "$R/shadow.log" >"$R/shadow.txt" 2>&1
    echo "wpt scoping and shadow exit $?" >>"$S"
    ;;
3)
    release after || exit 1
    cp -r target/release /tmp/after
    sed -i '/invalidate_relative_selectors(no_gc, RelativeSelectorMutation::EarlierSiblings)/s/\.invalidate_relative_selectors(.*);/;/' components/script/dom/element/element.rs
    git diff --stat | tee -a "$S"
    release before || exit 1
    cp -r target/release /tmp/before
    nproc
    lscpu | grep "Model name"
    i=0
    while [ $i -lt 10 ]; do
        if [ $((i % 2)) = 0 ]; then order="before after"; else order="after before"; fi
        for page in rules rules-siblings long-list; do
            for r in $order; do
                line=$(timeout 900 "/tmp/$r/servoshell" --headless --exit "$PWD/etc/job/has2/$page.html" 2>&1 | grep RESULT)
                echo "$i $r $page $line" | tee -a "$R/times.txt"
            done
        done
        i=$((i + 1))
    done
    ;;
esac
cp "$S" "$R/summary.md"
