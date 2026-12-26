#!/bin/sh
# Copyright (c) Preck.Dev
#
# A job by hand for issue #1971: the new tests as they are, then each new rule taken out.

mutant() {
    python3 - "$2" "$3" "$4" <<'EOF' || { echo "$1: NOT APPLIED"; return; }
import pathlib
import sys

file = pathlib.Path(sys.argv[1])
text = file.read_text()
assert sys.argv[2] in text, sys.argv[2]
file.write_text(text.replace(sys.argv[2], sys.argv[3]))
EOF
    "$5" "$1"
    git checkout -q -- components
}
report() {
    echo "$1: exit $2" | tee -a "$JOB_RESULTS/summary.md"
    grep -E "PASS |FAIL |TIMEOUT|Summary|^error|left:|right:|frames|list|panicked" "$JOB_RESULTS/$1.log" | cut -c1-300 | head -30
}
engine_test() {
    ./mach test-unit -p servo tree >"$JOB_RESULTS/$1.log" 2>&1
    report "$1" $?
}
unit_test() {
    ./mach test-unit -p servo-constellation document_tree >"$JOB_RESULTS/$1.log" 2>&1
    report "$1" $?
}

./mach build >"$JOB_RESULTS/build.log" 2>&1
echo "build: exit $?"
unit_test unit
engine_test engine
mutant quadratic components/constellation/pipeline.rs \
    "sent.retain(|id| not_yet_named.remove(id));" \
    "sent.retain(|id| children.contains(id));" unit_test
mutant no-list-before-post components/script/dom/window/dissimilaroriginwindow.rs \
    "ScriptThread::send_document_tree_children_now();" "" engine_test
mutant sent-even-if-unchanged components/script/dom/document/iframe_collection.rs \
    "if *self.sent_document_tree_children.borrow() == children {" "if false {" engine_test
mutant never-after-a-task components/script/event_loop/script_thread.rs \
    "self.send_document_tree_children();
        }" "}" engine_test
mutant moves-not-noted components/script/dom/html/embedded_content/htmliframeelement.rs \
    "if self.browsing_context_id().is_some() {
            self.owner_document()" "if false {
            self.owner_document()" engine_test
