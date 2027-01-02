# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

<#
.SYNOPSIS
  Collects the Windows programs that the checks hand to a person (the download of the Windows
  check, issue #122, and the zip of a release, issue #234), with what their licences require.

.DESCRIPTION
  Run from the root of a checkout, after the programs have been built. It puts into -Stage:
  the programs from target\<TargetDir>, every *.dll beside them, LICENSE, SOURCE.txt and the
  folder licences; with servoshell.exe also the pages it reads from resources\resource_protocol.
  It then fails (throws) if any other file is under resources, if any of the licence files is
  missing, if the index names a text that is missing or empty, if a DLL has no line in
  licences\index.txt, or if anything of GStreamer is in the download. The downloads are built
  without GStreamer (`mach build --media-stack dummy`, issues #191 and #269): the script lists
  every DLL it has collected, and fails if one belongs to GStreamer or to a library that only
  GStreamer brings, if a folder of GStreamer's plug-ins is there, or if a program imports one
  of those DLLs (which is what a program built with GStreamer would do). Both workflows call
  this one script, so that the two downloads keep the same rules. The caller writes README.txt
  itself, because its words differ.

  docs/checks.md ("The Windows download" and "Releases") says what the rules are and why.
#>
param(
  # The folder to fill. It is created if it does not exist.
  [Parameter(Mandatory)][string]$Stage,
  # The folder of target\ that holds the programs: 'debug' or 'release'.
  [Parameter(Mandatory)][ValidateSet('debug', 'release')][string]$TargetDir,
  # The names of the programs to copy from target\<TargetDir>, for example preck-shell.exe.
  [Parameter(Mandatory)][string[]]$Programs,
  # The full commit id that was built.
  [Parameter(Mandatory)][string]$Commit,
  # Where the build was made, in words, for SOURCE.txt: "run 1 of the Windows build and test check".
  [Parameter(Mandatory)][string]$Origin,
  # For a build on Boa only: the licence page of preck-wasm-compiler.exe, which is then collected
  # too. Without its compiler beside it the window compiles no WebAssembly (issue #1990).
  [string]$BoaCompilerPage
)

$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Stage | Out-Null

# `.\mach build --media-stack dummy` has put the DLLs that the programs load (ANGLE and the
# Visual C++ runtime) next to them. It puts no GStreamer DLL there.
foreach ($program in $Programs) {
  Copy-Item "target\$TargetDir\$program" -Destination $Stage
}
# The page of third-party licences of each program, as a plain file beside it (issue #190, rule
# FN7 of the first-run screen). It is the page that is compiled into the program: the same file.
# One program gets LICENCES.html; with several, each gets LICENCES-<program>.html.
$pages = @{ 'preck-shell.exe' = 'preck\shell\LICENCES.html'; 'preck-headless.exe' = 'preck\headless\LICENCES.html' }
foreach ($program in $Programs) {
  if (-not $pages.ContainsKey($program)) { continue }
  $pageName = if ($Programs.Count -eq 1) { 'LICENCES.html' } else { 'LICENCES-' + [IO.Path]::GetFileNameWithoutExtension($program) + '.html' }
  Copy-Item $pages[$program] -Destination (Join-Path $Stage $pageName)
}
if ($BoaCompilerPage) {
  Copy-Item "target\$TargetDir\preck-wasm-compiler.exe" -Destination $Stage
  Copy-Item $BoaCompilerPage -Destination "$Stage\LICENCES-preck-wasm-compiler.html"
}
Copy-Item "target\$TargetDir\*.dll" -Destination $Stage
# The window reads no file of `resources`: what the engine needs is compiled into it (the
# feature `bundled`). servoshell reads its own pages (`resource:` addresses) from
# resources\resource_protocol. Servo's logos there stay out, as does everything else of the
# folder (Servo's other logos, a certificate and settings for tests). Issue #2736.
if ($Programs -contains 'servoshell.exe') {
  New-Item -ItemType Directory -Force "$Stage\resources\resource_protocol" | Out-Null
  Copy-Item resources\resource_protocol\*.html, resources\resource_protocol\*.css -Destination "$Stage\resources\resource_protocol"
}

# What the licences of the programs and of the libraries require of a download: the licence of
# the programs, where their source is, and the licence text of every DLL. The texts are in
# docs/third-party-licences/windows-build, with an index that says which DLLs each text covers;
# the Visual C++ terms come from the runner.
$licenceDir = Join-Path $Stage 'licences'
New-Item -ItemType Directory -Force $licenceDir | Out-Null
Copy-Item LICENSE -Destination "$Stage\LICENSE"
Copy-Item docs\third-party-licences\windows-build\*.txt -Destination $licenceDir
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -property installationPath
Copy-Item "$vs\Licenses\1033\Redist.txt" -Destination "$licenceDir\Microsoft-VC-Redist.txt"
# The notices of Rust's standard library, which is compiled into the programs: the script fails
# without the file of the version in rust-toolchain.toml.
python etc\ci\rust_notices.py $licenceDir
if ($LASTEXITCODE -ne 0) { throw 'the notices of the Rust standard library are not in the download' }

# The address of the repository is the one the run belongs to, so that no name is written here.
$repo = "$env:GITHUB_SERVER_URL/$env:GITHUB_REPOSITORY"
@"
Source of this build

These programs were built from commit $Commit
of $repo ($Origin).

Repository:  $repo
Commit:      $Commit
Source:      $repo/tree/$Commit
As a zip:    $repo/archive/$Commit.zip

The programs are under the Mozilla Public Licence 2.0 (the file LICENSE). The libraries
next to them have their own licences: see licences\index.txt, which names each library's
licence text and where its source is.

These programs are built without GStreamer, so they play no audio or video, and no
GStreamer file is in this folder.
"@ | Set-Content -Encoding utf8 "$Stage\SOURCE.txt"

# The download fails here if any of this is missing, so that a later change to the libraries
# (a new GStreamer, a new plug-in) cannot leave one without its licence.
$problems = @()
foreach ($name in 'LICENSE', 'SOURCE.txt', 'licences\index.txt', 'licences\COPYRIGHT-library.html') {
  if (-not (Test-Path "$Stage\$name")) { $problems += "$name is not in the download" }
}
if ((Get-Item "$Stage\LICENSE").Length -lt 10000) { $problems += 'LICENSE is too short to be the Mozilla Public Licence 2.0' }
foreach ($program in ($Programs | Where-Object { $pages.ContainsKey($_) })) {
  $pageName = if ($Programs.Count -eq 1) { 'LICENCES.html' } else { 'LICENCES-' + [IO.Path]::GetFileNameWithoutExtension($program) + '.html' }
  $pagePath = Join-Path $Stage $pageName
  if (-not (Test-Path $pagePath)) { $problems += "$pageName, the page of third-party licences of $program, is not in the download"; continue }
  if ((Get-Item $pagePath).Length -lt 10000) { $problems += "$pageName is too short to be a licence page" }
  if (Select-String -Path $pagePath -SimpleMatch 'PLACEHOLDER' -Quiet) { $problems += "$pageName still holds the word PLACEHOLDER" }
  # Every font inside the program is named on its page (etc/ci/check_fonts.py says which it lacks).
  python etc\ci\check_fonts.py $pagePath "$Stage\$program"
  if ($LASTEXITCODE -ne 0) { $problems += "$program holds a font that $pageName does not name" }
}
if ($BoaCompilerPage) {
  $compilerPage = Join-Path $Stage 'LICENCES-preck-wasm-compiler.html'
  if ((Get-Item $compilerPage).Length -lt 10000) { $problems += 'LICENCES-preck-wasm-compiler.html is too short to be a licence page' }
  if (Select-String -Path $compilerPage -SimpleMatch 'PLACEHOLDER' -Quiet) { $problems += 'LICENCES-preck-wasm-compiler.html still holds the word PLACEHOLDER' }
}
# Nothing else of `resources` travels (issue #2736): no folder at all without servoshell.exe.
if ($Programs -notcontains 'servoshell.exe') {
  if (Test-Path "$Stage\resources") { $problems += 'the folder resources is in a download without servoshell.exe, and the window reads nothing from it' }
} else {
  foreach ($file in @(Get-ChildItem "$Stage\resources" -Recurse -File)) {
    if ($file.Directory.Name -ne 'resource_protocol' -or $file.Extension -notin '.html', '.css') { $problems += "$($file.FullName) is not a page that servoshell reads" }
  }
}
$index = Get-Content "$licenceDir\index.txt" | Where-Object { $_.Trim() -and -not $_.StartsWith('#') }
$rows = foreach ($line in $index) {
  $columns = $line -split ' \| '
  if ($columns.Count -ne 4) { $problems += "licences\index.txt has a line that is not 'DLLs | licence files | what | source': $line"; continue }
  [pscustomobject]@{ Patterns = $columns[0] -split ',\s*'; Files = $columns[1] -split ',\s*' }
}
foreach ($file in ($rows.Files | Sort-Object -Unique)) {
  $path = Join-Path $licenceDir $file
  if (-not (Test-Path $path) -or (Get-Item $path).Length -eq 0) { $problems += "licences\index.txt names $file, which is missing or empty" }
}
foreach ($dll in Get-ChildItem $Stage -Filter *.dll) {
  $covered = $rows | Where-Object { $name = $dll.Name; $_.Patterns | Where-Object { $name -like $_ } }
  if (-not $covered) { $problems += "$($dll.Name) has no line in licences\index.txt" }
}

# Nothing of GStreamer travels with the download (issues #191 and #269). Every DLL is listed. The
# download fails if one is GStreamer's or belongs to a library that comes only with it (FFmpeg,
# GLib, libnice, OpenSSL and Orc), if a file or folder of the download is named for GStreamer, or
# if a program imports such a DLL, which is what a program built with GStreamer does even when
# its DLLs were left out.
$gstreamerNames = 'gst*', 'av*-*.dll', 'swresample-*', 'swscale-*', 'glib-2.0-*', 'gio-2.0-*', 'gmodule-2.0-*', 'gobject-2.0-*', 'intl-*', 'nice-*', 'libssl-*', 'libcrypto-*', 'orc-*'
$dlls = @(Get-ChildItem $Stage -Filter *.dll | Sort-Object Name)
"DLLs in the download ({0}):" -f $dlls.Count
$dlls | ForEach-Object { '  {0} ({1:N0} bytes)' -f $_.Name, $_.Length }
foreach ($item in @(Get-ChildItem $Stage) + @(Get-ChildItem $licenceDir) + @(Get-ChildItem $Stage -Recurse -Directory -Filter 'gst*')) {
  if ($gstreamerNames | Where-Object { $item.Name -like $_ }) { $problems += "$($item.FullName.Substring($Stage.Length + 1)) is GStreamer's, or comes only with it, and the download is built without GStreamer" }
}
$built = @($Programs) + @(if ($BoaCompilerPage) { 'preck-wasm-compiler.exe' })
foreach ($program in $built) {
  $listing = @(llvm-objdump -p "$Stage\$program")
  if ($LASTEXITCODE -ne 0) { $problems += "llvm-objdump could not read the import table of $program"; continue }
  $imported = @($listing | Select-String -Pattern 'DLL Name:' | ForEach-Object { ($_.Line -replace '^\s*DLL Name:\s*', '').Trim() })
  if ($imported.Count -eq 0) { $problems += "The import table of $program lists no library, so the check for GStreamer proves nothing"; continue }
  $hits = @($imported | Where-Object { $library = $_; $gstreamerNames | Where-Object { $library -like $_ } })
  foreach ($library in $hits) { $problems += "$program imports $library, so it was built with GStreamer (build it with --media-stack dummy)" }
  if ($hits.Count -eq 0) { "{0} imports {1} libraries, none of them GStreamer's" -f $program, $imported.Count }
}
if ($problems.Count -gt 0) { throw ("The download is not as it must be:`n" + ($problems -join "`n")) }
"Licence check passed: {0} DLLs, each covered by a line of licences\index.txt; no GStreamer" -f $dlls.Count

Get-ChildItem $Stage -Recurse -File |
  Sort-Object Length -Descending |
  Select-Object -First 15 FullName, @{ n = 'MiB'; e = { [math]::Round($_.Length / 1MB, 1) } } |
  Format-Table -AutoSize
$files = Get-ChildItem $Stage -Recurse -File
"{0} files, {1} MiB before compression" -f $files.Count, [math]::Round(($files | Measure-Object Length -Sum).Sum / 1MB, 1)
