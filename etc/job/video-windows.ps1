# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The browser with AV1 pictures (the development build), to be run by hand on a computer with a
# graphics card: docs/measurements/video-playing.
$ErrorActionPreference = 'Stop'
if (-not (Get-Command nasm -ErrorAction SilentlyContinue)) {
    choco install --no-progress -y nasm
    if ($LASTEXITCODE -ne 0) { throw 'NASM could not be installed' }
    $env:PATH += ";$env:ProgramFiles\NASM"
}
.\mach build -r --media-stack rust --features media-video-in-page-process
if ($LASTEXITCODE -ne 0) { throw 'mach build failed' }
$to = Join-Path $env:JOB_RESULTS 'shell'
New-Item -ItemType Directory -Force $to | Out-Null
Copy-Item target\release\servoshell.exe, target\release\*.dll $to
