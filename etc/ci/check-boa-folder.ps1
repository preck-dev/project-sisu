# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

<#
.SYNOPSIS
  Tries the collected folder of a Windows build on Boa (issue #2119): `preck-shell --check`,
  which compiles and runs a WebAssembly module on Boa, must pass with and without the lockdown,
  and must fail when preck-wasm-compiler.exe is missing or is another program. With -Release, for
  a release build, only the run under the lockdown compiles a module (issue #2131), so only that
  one has to fail then.

.DESCRIPTION
  -Folder is copied, so that nothing is changed in it. The programs are run from the copy with a
  PATH that holds only Windows' own folders.
#>
param(
  [Parameter(Mandatory)][string]$Folder,
  [switch]$Release
)

$ErrorActionPreference = 'Stop'
$away = Join-Path $env:RUNNER_TEMP 'boa-folder-run'
Copy-Item $Folder $away -Recurse
$env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
Set-Location $away

# Runs preck-shell with these arguments and returns its exit code and what it said.
function Invoke-Check([string[]]$Arguments) {
  $said = Join-Path $away 'said.txt'
  $out = Join-Path $away 'out.txt'
  $p = Start-Process -FilePath "$away\preck-shell.exe" -ArgumentList $Arguments -WorkingDirectory $away -PassThru -NoNewWindow -RedirectStandardError $said -RedirectStandardOutput $out
  # Read at once, or `ExitCode` can be empty after the program has ended.
  $null = $p.Handle
  if (-not $p.WaitForExit(210000)) { $p.Kill(); Get-Content $said; throw "preck-shell $Arguments did not finish in 210 seconds" }
  $text = "$(Get-Content $out -Raw)$(Get-Content $said -Raw)"
  Write-Host $text
  [pscustomobject]@{ Code = $p.ExitCode; Said = $text }
}

$locked = @('--multiprocess', '--sandbox', '--check')
$ways = @(@('--check'), $locked)
# The ways in which --check compiles a module. The comma keeps one way an array of ways; it is
# assigned directly, as the output of an `if` would be unrolled into the single arguments.
$compiling = $ways
if ($Release) { $compiling = , $locked }
foreach ($way in $ways) {
  $result = Invoke-Check $way
  if ($result.Code -ne 0) { throw "preck-shell $way failed in the collected copy (exit code $($result.Code))" }
}

# The check has to notice a folder whose compiler is missing or is not the one of this build.
foreach ($broken in 'missing', 'another program') {
  Remove-Item preck-wasm-compiler.exe -ErrorAction SilentlyContinue
  if ($broken -eq 'another program') { Copy-Item "$env:SystemRoot\System32\where.exe" preck-wasm-compiler.exe }
  foreach ($way in $compiling) {
    $result = Invoke-Check $way
    if ($result.Code -eq 0 -or $result.Said -notmatch 'compiled no module') {
      throw "preck-shell $way did not fail for the module with the compiler $broken (exit code $($result.Code))"
    }
    "With the compiler $broken, preck-shell $way fails, as it must."
  }
}
# The last refusal's exit code is not the script's.
$global:LASTEXITCODE = 0
