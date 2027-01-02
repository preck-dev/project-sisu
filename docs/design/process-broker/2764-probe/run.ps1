# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the probe of issue #2764 and runs it (a job by hand, docs/checks.md). The results and
# the program with its clips go to JOB_RESULTS, so that the same program can be run on a
# Windows 11 machine with a graphics card.
$ErrorActionPreference = 'Stop'
$probe = 'docs/design/process-broker/2764-probe'
$out = if ($env:JOB_RESULTS) { $env:JOB_RESULTS } else { Join-Path $PWD 'probe-results' }
New-Item -ItemType Directory -Force $out | Out-Null

$channel = [regex]::Match((Get-Content rust-toolchain.toml -Raw), 'channel = "([^"]+)"').Groups[1].Value
rustup toolchain install $channel --profile minimal --no-self-update
if ($LASTEXITCODE -ne 0) { throw 'rustup failed' }
$env:RUSTUP_TOOLCHAIN = $channel

# The versions of the workspace. The C runtime is linked in, so that the program runs alone.
Copy-Item Cargo.lock "$probe/Cargo.lock"
# Media Foundation and COM are loaded when they are first called, not with the program: a
# library that a piece of the lockdown refuses is then named in the table.
$late = 'ole32', 'oleaut32', 'mfplat', 'mfreadwrite' | ForEach-Object { "-C link-arg=/DELAYLOAD:$_.dll" }
$env:RUSTFLAGS = "-C target-feature=+crt-static -C link-arg=delayimp.lib $late"
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target-probe'
cargo build --release --manifest-path "$probe/Cargo.toml"
if ($LASTEXITCODE -ne 0) { throw 'the probe does not build' }

$run = Join-Path $out 'run'
New-Item -ItemType Directory -Force $run | Out-Null
Copy-Item "$env:CARGO_TARGET_DIR/release/media-lockdown-probe.exe" $run
foreach ($name in 'h264', 'av1', 'vp9') { Copy-Item "tests/wpt/tests/webcodecs/$name.mp4" $run }

# An AppContainer must be allowed to read the program that it starts.
icacls $run /grant '*S-1-15-2-1:(OI)(CI)RX' '*S-1-15-2-2:(OI)(CI)RX' /T
if ($LASTEXITCODE -ne 0) { throw 'icacls failed' }

Get-CimInstance Win32_OperatingSystem | Format-List Caption, Version, BuildNumber
Push-Location $run
./media-lockdown-probe.exe (Join-Path $out 'results.md') h264=h264.mp4 av1=av1.mp4 vp9=vp9.mp4
$code = $LASTEXITCODE
if ($code -ne 0) { throw "the probe ended with $code" }
# What a child reaches under each lockdown for the card (issue #2850).
./media-lockdown-probe.exe --reach (Join-Path $out 'reach.md')
$code = $LASTEXITCODE
Pop-Location
if ($code -ne 0) { throw "the probe ended with $code" }
