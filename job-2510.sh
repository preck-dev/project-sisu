# Copyright (c) Preck.Dev
#
# Issue #2510: names inside an inline SVG: engine tests, two breaks, web platform tests.
set -u
dir=components/layout/accessibility
base=6a9da5d12e08b77d77c7c290808c8ade9419dcaa
old=f949e4427b74daee5a1327140c547d879b46ffdf
git fetch --quiet --depth 1 origin "$old" || exit 1
mkdir "$RUNNER_TEMP/new" && cp "$dir"/*.rs "$RUNNER_TEMP/new/"

run() {
  ./mach test-unit -p servo accessibility >"$JOB_RESULTS/test-$1.log" 2>&1
  echo "## $1: exit $?" >>"$JOB_RESULTS/summary.md"
  grep -E "test result|^test .*FAILED|^error" "$JOB_RESULTS/test-$1.log" >>"$JOB_RESULTS/summary.md"
  cp "$RUNNER_TEMP/new"/*.rs "$dir"/
}

run with-change
git show "$old:$dir/accessibility_node.rs" >"$dir/accessibility_node.rs"
git show "$old:$dir/accessibility_tree.rs" >"$dir/accessibility_tree.rs"
run previous-head
sed -i 's/let withheld = from_ancestors.names_withheld ||/let withheld = from_ancestors.hidden ||/' "$dir/accessibility_node.rs"
git diff --quiet -- "$dir" && exit 1
run all-hidden-withheld
sed -i 's/let withheld = from_ancestors.names_withheld ||/let withheld =/' "$dir/accessibility_node.rs"
git diff --quiet -- "$dir" && exit 1
run ancestors-ignored

./mach build --locked >"$JOB_RESULTS/build.log" 2>&1 || { tail -50 "$JOB_RESULTS/build.log"; exit 1; }
./mach test-wpt --log-raw "$JOB_RESULTS/after.raw" accname wai-aria html-aam svg-aam core-aam \
  graphics-aria dpub-aam shadow-dom/reference-target custom-elements >"$JOB_RESULTS/wpt-after.log" 2>&1
echo "## web platform tests: exit $?" >>"$JOB_RESULTS/summary.md"
