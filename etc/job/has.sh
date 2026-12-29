# Copyright (c) Preck.Dev
# :has() (issue 2202), Boa. Part 1: the engine tests, then each mend taken out: its test has to
# fail. Part 2: the probe of changes with the old Stylo, then with this branch also css/selectors.
set -x
export LIBGL_ALWAYS_SOFTWARE=1
R="$JOB_RESULTS"
S="$R/summary.md"
: >"$S"
new=b723c4c3b4ab23950a79299ff1366162c6f789c1
old=dc4a2864b2e539bb0dbdade991681b1159bd4e9f

run() { # name, test filter
    ./mach test-unit -p servo "$2" >"$R/$1.log" 2>&1
    echo "$1: exit $?" >>"$S"
    grep -E "FAIL \[|Summary|panicked|left:|right:|q\('" "$R/$1.log" | tail -n 15 >>"$S"
}

case "$JOB_PART" in
1)
    run with-the-mends test_has_
    sed -i "s/$new/$old/g" Cargo.toml Cargo.lock
    run mutant-old-stylo test_has_follows_an_inserted_read_only
    git checkout Cargo.toml Cargo.lock
    # node.rs as before the mend of the ends.
    git apply -R etc/job/has-node.patch || exit 1
    run mutant-old-node test_has_follows_the_ends
    ;;
2)
    cp etc/job/has-probe.html tests/wpt/tests/css/selectors/zz-has-probe.html
    ./mach build --release >"$R/build.log" 2>&1 || exit 1
    ./mach test-wpt --release css/selectors >"$R/selectors.txt" 2>&1
    echo "css/selectors exit $?" >>"$S"
    sed -n '/^Ran [0-9]/,$p' "$R/selectors.txt" | head -n 200 >>"$S"
    sed -i "s/$new/$old/g" Cargo.toml Cargo.lock
    ./mach build --release >"$R/build-old.log" 2>&1 || exit 1
    ./mach test-wpt --release css/selectors/zz-has-probe.html >"$R/probe-old.txt" 2>&1
    echo "probe with old Stylo exit $?" >>"$S"
    sed -n '/^Ran [0-9]/,$p' "$R/probe-old.txt" | head -n 80 >>"$S"
    ;;
esac
exit 0
