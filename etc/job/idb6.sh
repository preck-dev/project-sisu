# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

OUT=${JOB_RESULTS:-out}
mkdir -p "$OUT"
exec >"$OUT/log${JOB_PART:-1}.txt" 2>&1
storage() { cargo test --no-fail-fast -p servo-storage -p vedro; echo "EXIT storage $1 $?"; }
engine() { timeout 5400 ./mach test-unit -p servo -- -E "test(/$2/)"; echo "EXIT engine $1 $?"; }
mutant() {
  name=$1 file=$2 script=$3
  shift 3
  cp "$file" "$file.keep"
  sed -i "$script" "$file"
  if cmp -s "$file" "$file.keep"; then echo "NOT APPLIED $name"; else "$@"; fi
  cp "$file.keep" "$file"
  rm "$file.keep"
  touch "$file"
}
if [ "${JOB_PART:-1}" = 1 ]; then
storage head
cargo test --no-fail-fast -p preck-broker --test arms --test inventory
echo "EXIT broker head $?"
cargo clippy -p servo-storage -p vedro --all-targets
echo "EXIT clippy $?"
Q=components/storage/quota.rs
mutant refuse-at-total $Q 's/if of_site.saturating_add(size) > self.site_limit() {/if of_site.saturating_add(size) > self.site_limit() || ledger.iter_mut().filter(|(other, _)| other.as_path() != path).fold(size, |sum, (other, entry)| sum + entry.size(other)) > self.total_limit() {/' storage refuse-at-total
S=components/storage/indexeddb/engines/sqlite.rs
mutant fill-unwrapped $S 's/let _ = callback.send(within_quota(&connection, &counted, || {/let _ = callback.send((|| -> Result<(), BackendError> {/;/index::fill(&connection, object_store.id, index_name, records)$/{n;s/}));$/})());/}' storage fill-unwrapped
mutant persistent-evicted components/storage/client_storage/mod.rs 's/Ok(origins) => keep.extend(origins.iter().map(|origin| site_of(origin))),/Ok(origins) => drop(origins),/' storage persistent-evicted
mutant folder-not-noted components/vedro/vedro/registry.rs 's/"INSERT OR IGNORE INTO deleted_directories (path) VALUES (?1);"/"SELECT ?1 WHERE 0;"/' storage folder-not-noted
else
engine head 'indexeddb|private_pages|site_data_manager'
M=components/storage/indexeddb/mod.rs
mutant no-eviction $M 's/self\.evict_past_the_total(&origin, &db_name, txn);/let _ = txn;/' engine no-eviction indexeddb_limit
mutant open-not-kept $M 's/\.chain(waiting)$/.chain(waiting).filter(|_| false)/' engine open-not-kept indexeddb_limit
fi
grep -E "EXIT|NOT APPLIED" "$OUT/log${JOB_PART:-1}.txt" >"$OUT/summary.md"
