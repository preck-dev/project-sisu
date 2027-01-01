#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The window's tests and Clippy, then the rules of the sites of the new tab page broken one by
# one.

set -o errexit
set -o nounset
set -o pipefail

results="${JOB_RESULTS:?}"

cargo test --locked -p preck-shell --lib --no-fail-fast 2>&1 | tee "${results}/lib.log" | tail -n 60 ||
    true
cargo clippy --locked -p preck-shell --all-targets -- --deny warnings 2>&1 |
    tee "${results}/clippy.log" | tail -n 40 || true

if grep -q 'could not compile' "${results}/lib.log"; then
    exit 1
fi

fast=(cargo test --locked -p preck-shell --no-default-features --lib)

mutant() {
    local name="${1}" file="preck/shell/src/${2}" from="${3}" to="${4}"
    cp "${file}" "${results}/orig"
    sed -i "0,/${from}/s//${to}/" "${file}"
    if cmp -s "${file}" "${results}/orig"; then
        echo "${name}: NOT APPLIED" | tee -a "${results}/mutants.txt"
        return
    fi
    if timeout 900 "${fast[@]}" sites >"${results}/mutant-${name}.log" 2>&1; then
        echo "${name}: SURVIVED" | tee -a "${results}/mutants.txt"
    else
        echo "${name}: $(grep -c '^test .* FAILED$' "${results}/mutant-${name}.log" || true) tests failed" |
            tee -a "${results}/mutants.txt"
    fi
    cp "${results}/orig" "${file}"
    touch "${file}"
}

mutant twelve sites.rs 'self.pinned.len() >= MAX_PINNED' 'false'
mutant row sites.rs '\.take(left)' '.take(99)'
mutant newer sites.rs '(4, 100), (14, 70)' '(4, 10), (14, 70)'
mutant removed-stays sites.rs '\.chain(self.removed.iter().cloned())' ''
mutant pinned-once sites.rs '\.map(|pin| site_of(&pin.address))$' '.filter(|_| false).map(|pin| site_of(\&pin.address))'
mutant credentials sites.rs 'let _ = url.set_password(None);' ''
mutant pin-again sites.rs 'self.removed.retain(|removed| \*removed != site);' ''
mutant icon-count sites/icons.rs 'self.icons.len() > MAX_ICONS ||' ''
mutant icon-bytes sites/icons.rs '|| self.bytes() > MAX_BYTES' ''
mutant icon-history sites/kept.rs '!history.entries.iter().any(|entry| entry.site() == site) ||' ''
mutant icon-goes sites/kept.rs '!self.icons.retain_sites(&visited)' 'true'
mutant clear-removed sites/kept.rs 'self.sites.clear_removed();' ''
mutant unreadable sites/kept.rs 'if !self.sites_unreadable' 'if true'
mutant menu-left sites/edit.rs 'if place > 0 {' 'if true {'
mutant add-full sites/edit.rs 'if sites.pinned().len() < MAX_PINNED {$' 'if true {'
mutant drag-often sites/edit.rs 'from < pinned \&\& to < pinned' 'true'
mutant undo sites/edit.rs 'sites.undo(removal);' 'let _ = removal;'

rm -f "${results}/orig"
