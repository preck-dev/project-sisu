# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

<#
.SYNOPSIS
  Writes the two licence pages of a Windows build of the browser window on Boa (issues #1990 and
  #2119): the window's page over preck\shell\LICENCES.html, and the page of
  preck-wasm-compiler into -CompilerPage.

.DESCRIPTION
  Run from the root of a checkout, before the window is built: the window holds its page. It
  downloads cargo-about, at the version and checksum below, into the runner's temporary folder.
  The Windows check and the release build call it (etc\ci\licence_pages.py).
#>
param(
  # Where to write the page of preck-wasm-compiler.
  [Parameter(Mandatory)][string]$CompilerPage,
  # The tag of a release, which the compiler's page then names. The window's page gets it from
  # `licence_pages.py fill`, after this script.
  [string]$Ref
)

$ErrorActionPreference = 'Stop'
# The version of python\servo\platform\base.py and etc\ci\licence_pages.py.
$version = '0.9.3'
$sha256 = '9e2942533ef1c592c4a70bdb384cae1550a3f5fc9ae40379b6662e3d2f16fe02'

$name = "cargo-about-$version-x86_64-pc-windows-msvc"
$archive = Join-Path $env:RUNNER_TEMP "$name.tar.gz"
curl.exe --proto '=https' --tlsv1.2 -fsSL -o $archive "https://github.com/EmbarkStudios/cargo-about/releases/download/$version/$name.tar.gz"
if ($LASTEXITCODE -ne 0) { throw 'cargo-about could not be downloaded' }
if ((Get-FileHash $archive -Algorithm SHA256).Hash -ne $sha256) { throw 'cargo-about is not the file of the checksum' }
tar -xzf $archive -C $env:RUNNER_TEMP
if ($LASTEXITCODE -ne 0) { throw 'cargo-about could not be unpacked' }
$env:PATH = "$(Join-Path $env:RUNNER_TEMP $name);$env:PATH"
cargo fetch --locked
if ($LASTEXITCODE -ne 0) { throw 'cargo fetch failed' }
# cargo-about reads the licence of a Git dependency from Cargo's checkout, which has Windows
# line ends here, and about.toml holds the checksum of the file as the repository has it.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
foreach ($file in Get-ChildItem "$cargoHome\git\checkouts\boa-*\*\LICENSE-MIT") {
  [IO.File]::WriteAllText($file.FullName, [IO.File]::ReadAllText($file.FullName).Replace("`r`n", "`n"))
}
python etc\ci\licence_pages.py boa
if ($LASTEXITCODE -ne 0) { throw 'the licence page of the Boa build could not be written' }
# The compiler of WebAssembly, which the build puts beside the window, has Cranelift: a page of its own.
$of = @(if ($Ref) { $Ref })
python etc\ci\licence_pages.py boa-compiler $CompilerPage @of
if ($LASTEXITCODE -ne 0) { throw 'the licence page of the compiler of WebAssembly could not be written' }
