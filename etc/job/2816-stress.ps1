# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue #2816: 200 runs of the test under load.
$results = $env:JOB_RESULTS
.\mach bootstrap-gstreamer

# One busy loop for each processor.
$load = 1..[Environment]::ProcessorCount | ForEach-Object {
    Start-Process pwsh -ArgumentList '-NoProfile', '-Command', 'while ($true) {}' -PassThru -WindowStyle Hidden
}
# `no-wgl` (ANGLE): the whole unit run has it from servoshell; `-p servo` alone does not, and the runner
# has no card for WGL.
# `--nextest-profile ci`: the limit of the CI run (60 s on Windows). The default profile ends a test
# after 20 s, which every run under this load passed.
.\mach test-unit -p servo --features=no-wgl --nextest-profile ci `
    test_a_lost_load_from_history_keeps_the_page_shown --test multiprocess `
    --stress-count 200 --success-output immediate *>&1 |
    Out-File "$results\stress.log"
$stress = $LASTEXITCODE
$load | Stop-Process -Force

$reused = @(Select-String -Path "$results\stress.log" -Pattern 'REUSED-ID').Count
$failed = @(Select-String -Path "$results\stress.log" -Pattern '^\s*(TRY \d+ )?FAIL ').Count
$timedOut = @(Select-String -Path "$results\stress.log" -Pattern '^\s*(TRY \d+ )?TIMEOUT ').Count
"stress: exit $stress, $failed FAIL lines, $timedOut TIMEOUT lines, $reused runs where a new process had an ended one's id" |
    Tee-Object "$results\summary.md"
Get-Content "$results\stress.log" -Tail 15


if ($stress -ne 0) { exit 1 }
exit 0
