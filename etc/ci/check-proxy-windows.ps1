# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Step 17 of docs/releasing.md, as a job started by hand on Windows (docs/checks.md, "Jobs by hand"):
# it builds the browser window and runs etc/ci/check_proxy_windows.py, which says what it records.

$ErrorActionPreference = 'Stop'

# `.\mach build` looks for servoshell.exe after any build (as in build-windows.yml).
New-Item -ItemType Directory -Force target\debug | Out-Null
if (-not (Test-Path target\debug\servoshell.exe)) { New-Item -ItemType File target\debug\servoshell.exe | Out-Null }
# The engine of a release (issue #2209), which is not the default one: what is tried here is what is published.
$named = Select-String -Path .github\workflows\release-build.yml -Pattern '^  RELEASE_ENGINE: (\w+)$'
if (@($named).Count -ne 1) { throw 'release-build.yml does not name one RELEASE_ENGINE' }
$engine = $named.Matches[0].Groups[1].Value
$features = python etc\ci\release_engine.py features $engine preck\shell\Cargo.toml
if ($LASTEXITCODE -ne 0) { throw "the window cannot be built with $engine" }
.\mach build --media-stack dummy --locked -p preck-shell --no-default-features --features $features
if ($LASTEXITCODE -ne 0) { throw 'mach build -p preck-shell failed' }
python etc\ci\release_engine.py holds $engine target\debug\preck-shell.exe
if ($LASTEXITCODE -ne 0) { throw "the window is not a program on $engine alone" }

python etc\ci\check_proxy_windows.py --self-test
if ($LASTEXITCODE -ne 0) { throw 'the self-test failed' }

$results = if ($env:JOB_RESULTS) { $env:JOB_RESULTS } else { 'target\proxy-windows' }
python etc\ci\check_proxy_windows.py target\debug\preck-shell.exe $results
exit $LASTEXITCODE
