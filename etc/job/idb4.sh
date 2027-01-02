# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

OUT=${JOB_RESULTS:-out}
PART=${JOB_PART:-1}
mkdir -p "$OUT"
note() { echo "$*" | tee -a "$OUT/summary.md"; }
: > "$OUT/summary.md"
storage() { cargo test --no-fail-fast -p servo-storage -p vedro >"$OUT/storage4-$1.log" 2>&1; note "EXIT storage $1 $?"; }
engine() { timeout 5400 ./mach test-unit -p servo -- -E 'test(/indexeddb|private_pages|site_data_manager/)' >"$OUT/engine4-$1.log" 2>&1; note "EXIT engine $1 $?"; }
broker() { cargo test -p preck-broker --test arms --test inventory >"$OUT/broker4-$1.log" 2>&1; note "EXIT broker $1 $?"; }
mutant() {
  name=$1 file=$2 script=$3 test=$4
  cp "$file" "$file.keep"
  sed -i "$script" "$file"
  if cmp -s "$file" "$file.keep"; then note "NOT APPLIED $name"; else $test "$name"; fi
  mv "$file.keep" "$file"
}
if [ "$PART" = 1 ]; then
storage head

broker head
cargo clippy -p servo-storage -p vedro --all-targets >"$OUT/clippy4.log" 2>&1; note "EXIT clippy $?"
Q=components/storage/quota.rs
mutant refuse-at-total $Q 's/if of_site.saturating_add(size) > self.site_limit() {/if of_site.saturating_add(size) > self.site_limit() || ledger.iter_mut().filter(|(other, _)| other.as_path() != path).fold(size, |sum, (other, entry)| sum + entry.size(other)) > self.total_limit() {/' storage
python3 - <<'PY'
import pathlib, shutil
p = pathlib.Path("components/storage/indexeddb/engines/sqlite.rs")
shutil.copy(p, str(p) + ".keep")
s = p.read_text()
a = s.index("AsyncReadWriteOperation::FillIndex {", s.index("fn process_transaction"))
b = s.index("AsyncOperation::ReadOnlyIndex {", a)
arm = s[a:b]
head = arm[:arm.index("let _ = callback.send(")]
new = head + "let _ = callback.send(index::fill(&connection, object_store.id, index_name, records));\n},\n"
p.write_text(s[:a] + new + s[b:])
PY
storage fill-unwrapped
mv components/storage/indexeddb/engines/sqlite.rs.keep components/storage/indexeddb/engines/sqlite.rs
mutant persistent-evicted components/storage/client_storage/mod.rs 's/Ok(origins) => keep.extend(origins.iter().map(|origin| site_of(origin))),/Ok(origins) => drop(origins),/' storage
else
engine head
mutant no-eviction components/storage/indexeddb/mod.rs 's/self\.evict_past_the_total(&origin, &db_name, txn);/let _ = txn;/' engine
mutant open-not-kept components/storage/indexeddb/mod.rs 's/\.chain(waiting)$/.chain(waiting).filter(|_| false)/' engine
fi
for log in "$OUT"/*.log; do echo "== $log"; grep -E "test result|FAIL|^error|panicked|Summary" "$log" | head -40; done
note DONE
