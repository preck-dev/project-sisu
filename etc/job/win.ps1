# Copyright (c) Preck.Dev
# The test of an early answer on Windows: 50 runs on a busy machine, then with a page that
# writes slowly (with the server's old fixed pause and with its new wait), then with its rule
# taken out of the engine.
$ErrorActionPreference = 'Continue'
$out = if ($env:JOB_RESULTS) { $env:JOB_RESULTS } else { $env:TEMP }
$env:NEXTEST_RETRIES = '0'
$test = 'components/net/tests/body_ends.rs'
$loader = 'components/net/http_loader.rs'
$name = 'test_an_early_answer_is_whole'
$testText = Get-Content -Raw $test
$loaderText = Get-Content -Raw $loader

function Run($label) {
    .\mach test-unit -p servo-net $name *> "$out\$label.log"
    $code = $LASTEXITCODE
    Write-Host "=== ${label}: $code"
    Select-String -Path "$out\$label.log" -Pattern 'Summary \[|TIMEOUT|^\s*(PASS|FAIL) \[|TMT \[|panicked|^error' |
        Select-Object -First 8 | ForEach-Object { Write-Host $_.Line }
    return $code
}

function Need($before, $after, $what) {
    if ($before -ceq $after) { Write-Host "=== nothing replaced: $what"; exit 1 }
}

.\mach bootstrap-gstreamer
if ($LASTEXITCODE -ne 0) { Write-Host '=== no GStreamer'; exit 1 }
$first = Run 'build'
if ($first -ne 0) { Write-Host '=== the unchanged test does not pass, nothing more is run'; exit 1 }
$burners = 1..[Environment]::ProcessorCount | ForEach-Object {
    Start-Process pwsh -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile', '-Command', 'while ($true) {}'
}
$failed = 0
foreach ($round in 1..50) {
    if ((Run "busy-$round") -ne 0) { $failed++ }
}
Write-Host "=== busy runs that failed: $failed of 50"
$burners | Stop-Process -Force

$slow = $testText -replace 'let _ = sender\.send\(BodyChunkResponse::Chunk\(piece\)\);',
    'thread::sleep(Duration::from_secs(1)); eprintln!("a piece"); let _ = sender.send(BodyChunkResponse::Chunk(piece));'
Need $testText $slow 'slow page'
$old = $slow -replace 'if answered\.recv_timeout\(WAIT \* 3\)\.is_err\(\) \{\s*return;\s*\}',
    'thread::sleep(Duration::from_millis(LIMIT * 1000 + 1500));'
Need $slow $old 'old pause'

Set-Content -NoNewline $test $old
$null = Run 'slow-old-pause'
$pieces = (Select-String -Path "$out\slow-old-pause.log" -Pattern '^\s*a piece').Count
Write-Host "=== slow-old-pause: $pieces pieces written"
Set-Content -NoNewline $test $slow
$null = Run 'slow-new-wait'
Set-Content -NoNewline $test $testText

$mutant = $loaderText -replace 'unread_body = body_unread\.then_some\(ends_body\);',
    'unread_body = body_unread.then_some(ends_body).filter(|_| false);'
Need $loaderText $mutant 'mutant'
Set-Content -NoNewline $loader $mutant
$null = Run 'mutant'
Set-Content -NoNewline $loader $loaderText
exit 0
