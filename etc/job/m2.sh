#!/usr/bin/env bash

# Copyright (c) Preck.Dev

# Issue #2363. A job by hand, not for dev: the tests of the cut lists with one of the two rules
# of the glide taken out at a time.
set -o errexit
set -o nounset
set -o pipefail

note() { echo "$*" | tee -a "${JOB_RESULTS}/summary.md"; }

I=components/layout/layout_impl.rs
W=components/script/dom/window/window.rs

run() { # label
  local engine=0
  ./mach test-unit -p servo -- -E 'test(/interest_area::/)' \
    > "${JOB_RESULTS}/$1-engine.log" 2>&1 || engine=$?
  note "$1: engine exit ${engine}"
  grep -hE "^ *(FAIL|Summary)|TRY [0-9]+ FAIL|tests? run:|^error" "${JOB_RESULTS}/$1-engine.log" |
    sort -u | tee -a "${JOB_RESULTS}/summary.md" || true
}

mutant() { # label file old new
  if ! python3 -c 'import pathlib,sys; p=pathlib.Path(sys.argv[1]); t=p.read_text(); t.count(sys.argv[2])==1 or sys.exit(1); p.write_text(t.replace(sys.argv[2],sys.argv[3]))' "$2" "$3" "$4"; then
    note "$1 did not apply"
    return
  fi
  run "$1"
  git checkout -q -- components
}

mutant no-glide-list "$W" 'if self.layout().whole_list_due_in().is_some() {' \
  'if scroll_id.is_root() && self.layout().whole_list_due_in().is_some() {'
mutant no-gone-check "$I" 'scroll_tree.node_with_external_scroll_node_id(id).is_some()' \
  '{ let _ = (scroll_tree, id); true }'
