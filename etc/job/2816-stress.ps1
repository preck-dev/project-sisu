# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue #2816: 200 runs of the test under load, and the mutant of the new test.
$results = $env:JOB_RESULTS
$env:RUSTFLAGS = '-D warnings'
.\mach bootstrap-gstreamer

# One busy loop for each processor.
$load = 1..[Environment]::ProcessorCount | ForEach-Object {
    Start-Process pwsh -ArgumentList '-NoProfile', '-Command', 'while ($true) {}' -PassThru -WindowStyle Hidden
}
.\mach test-unit -p servo test_a_lost_load_from_history_keeps_the_page_shown --test multiprocess `
    --stress-count 200 --success-output immediate --no-fail-fast *>&1 |
    Out-File "$results\stress.log"
$stress = $LASTEXITCODE
$load | Stop-Process -Force

$reused = @(Select-String -Path "$results\stress.log" -Pattern 'REUSED-ID').Count
$failed = @(Select-String -Path "$results\stress.log" -Pattern '^\s*(TRY \d+ )?FAIL ').Count
"stress: exit $stress, $failed FAIL lines, $reused runs where a new process had an ended one's id" |
    Tee-Object "$results\summary.md"
Get-Content "$results\stress.log" -Tail 15

# The mutant: every entry with an earlier id is taken away, as before.
$file = 'components\servo\tests\multiprocess.rs'
(Get-Content $file -Raw).Replace('since.remove(at);', 'let _ = at; since.retain(|process| process != old);') |
    Set-Content $file -NoNewline
.\mach test-unit -p servo test_a_process_with_the_id_of_an_ended_one --test multiprocess *>&1 |
    Out-File "$results\mutant.log"
$mutant = $LASTEXITCODE
"mutant: exit $mutant (not 0 means the new test saw it)" | Tee-Object "$results\summary.md" -Append
Get-Content "$results\mutant.log" -Tail 30

if ($stress -ne 0 -or $mutant -eq 0) { exit 1 }
exit 0
