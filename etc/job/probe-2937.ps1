# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

$ErrorActionPreference = 'Continue'
.\mach bootstrap-gstreamer
$out = $env:JOB_RESULTS
if ($env:JOB_PART -eq '1') {
    # Build first, so that the load runs beside the test and not beside the compiler.
    .\mach test-unit -p servo --features=no-wgl --nextest-profile ci --no-run *> "$out\build.log"
    # Load beside the test, as the other tests of a check run are. Each ends by itself.
    1..3 | ForEach-Object { Start-Process pwsh -WindowStyle Hidden -ArgumentList '-NoProfile', '-Command', '$end = (Get-Date).AddMinutes(40); while ((Get-Date) -lt $end) {}' }
    .\mach test-unit -p servo --features=no-wgl --nextest-profile ci --stress-count=30 --success-output=final test_what_the_connection_holds_of_streamed_bodies_counts *> "$out\load.log"
    $env:PROBE_STALL = '2'
    .\mach test-unit -p servo --features=no-wgl --nextest-profile ci --stress-count=3 test_what_the_connection_holds_of_streamed_bodies_counts *> "$out\short-stall.log"
    Select-String -Path "$out\load.log", "$out\short-stall.log" -Pattern 'PROBE|PASS|FAIL|TIMEOUT|Summary|left:|right:' | ForEach-Object { $_.Line } | Select-Object -Last 150
} else {
    .\mach test-unit -p servo-net --nextest-profile ci --stress-count=20 test_a_303_of_a_get_or_head *> "$out\net-plain.log"
    $env:PROBE_LATE_BODY = '1'
    .\mach test-unit -p servo-net --nextest-profile ci --stress-count=10 test_a_303_of_a_get_or_head *> "$out\net-late.log"
    Select-String -Path "$out\net-*.log" -Pattern 'PROBE|FAIL|TIMEOUT|Summary|left:|right:' | ForEach-Object { $_.Line } | Select-Object -Last 100
}
exit 0
