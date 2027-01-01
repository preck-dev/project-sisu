# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Job only: memory of the window on Windows over half an hour, ten tabs (issue #2638).
# Part 1: ten sites, stack traces on, heap and address snapshots at minute 5 and 30.
# Part 2: the same without stack traces (private bytes as a person has them).
# Part 3: one tab, 20 pages of our own, what the history of a tab holds.
$ErrorActionPreference = 'Stop'
$part = [int]$env:JOB_PART
$out = $env:JOB_RESULTS
New-Item -ItemType Directory -Force $out, target\release | Out-Null
New-Item -ItemType File -Force target\release\servoshell.exe | Out-Null
$env:CARGO_PROFILE_RELEASE_LTO = 'false'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '16'
$env:CARGO_PROFILE_RELEASE_DEBUG = 'line-tables-only'
.\mach build --release --media-stack dummy -p preck-shell --no-default-features --features window,spidermonkey
if ($LASTEXITCODE -ne 0) { throw 'the build failed' }
$ErrorActionPreference = 'Continue'
$exe = (Resolve-Path target\release\preck-shell.exe).Path
$dbg = 'C:\Program Files (x86)\Windows Kits\10\Debuggers\x64'
"debugging tools: $(Test-Path "$dbg\umdh.exe") $(Test-Path "$dbg\cdb.exe") $(Test-Path "$dbg\gflags.exe")"
$env:_NT_SYMBOL_PATH = "$(Split-Path $exe);srv*$env:RUNNER_TEMP\sym*https://msdl.microsoft.com/download/symbols"
if ($part -eq 1) {
  & "$dbg\gflags.exe" /i preck-shell.exe +ust
  $key = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\preck-shell.exe'
  New-ItemProperty $key -Name StackTraceDatabaseSizeInMb -PropertyType DWord -Value 1024 -Force | Out-Null
}

Add-Type -AssemblyName System.Windows.Forms
Add-Type -Namespace W -Name U -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(System.IntPtr h);
[DllImport("user32.dll")] public static extern bool MoveWindow(System.IntPtr h, int x, int y, int w, int t, bool repaint);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, int data, System.IntPtr extra);
delegate bool EnumProc(System.IntPtr h, System.IntPtr l);
[DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, System.IntPtr l);
[DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(System.IntPtr h, out uint pid);
[DllImport("user32.dll")] static extern bool IsWindowVisible(System.IntPtr h);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(System.IntPtr h, System.Text.StringBuilder s, int n);
public static string Text(System.IntPtr h) { var s = new System.Text.StringBuilder(512); GetWindowText(h, s, 512); return s.ToString(); }
// Every visible window of a process: .NET's MainWindowHandle may name another than the browser's.
public static System.Collections.Generic.List<System.IntPtr> Windows(int id) {
  var found = new System.Collections.Generic.List<System.IntPtr>();
  EnumWindows((h, l) => { uint pid; GetWindowThreadProcessId(h, out pid); if (pid == id && IsWindowVisible(h)) found.Add(h); return true; }, System.IntPtr.Zero);
  return found;
}
'@

$probe = "$env:RUNNER_TEMP\probe"
$prof = "$env:RUNNER_TEMP\prof-mem"
New-Item -ItemType Directory -Force $probe, $prof | Out-Null
$env:PRECK_PROBE_DIR = $probe

function Title { [W.U]::Text($script:window) }
function Front { [void][W.U]::SetForegroundWindow($script:window); Start-Sleep -Milliseconds 300 }
function Keys($k) { Front; [System.Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds 300 }
function Go($url) { Keys '^l'; Keys $url; Keys '{ENTER}' }
function Wheel($n) { [void][W.U]::SetCursorPos(600, 500); foreach ($i in 1..$n) { [W.U]::mouse_event(0x800, 0, 0, -120, [IntPtr]::Zero); Start-Sleep -Milliseconds 100 } }
function Show-Tab($t) { if ($t -le 8) { Keys "^$t" } elseif ($t -eq 10) { Keys '^9' } else { Keys '^8'; Keys '^{TAB}' } }
function Mem($what) {
  $p.Refresh()
  "MEM $what $(Get-Date -Format HH:mm:ss) private $([int]($p.PrivateMemorySize64 / 1MB)) ws $([int]($p.WorkingSet64 / 1MB)) handles $($p.HandleCount) threads $($p.Threads.Count) processes $(@(Get-Process preck-shell -ErrorAction SilentlyContinue).Count)"
}
function Report($name) {
  Set-Content -Path "$probe\ask.tmp" -Value $name -NoNewline
  Move-Item -Force "$probe\ask.tmp" "$probe\ask"
  foreach ($i in 1..60) { if (Test-Path "$probe\$name") { break }; Start-Sleep 1; if ($i % 5 -eq 0) { Front; Wheel 1 } }
  if (Test-Path "$probe\$name") { Start-Sleep 1; Copy-Item "$probe\$name" "$out\$name" } else { "no memory report $name" }
}
function Snapshot($m) {
  Mem "snapshot-before-$m"
  Report "report-$m.tsv"
  & "$dbg\cdb.exe" -pv -p $p.Id -c '!address -summary; !heap -s; qd' > "$out\address-$m.txt" 2>&1
  if ($part -eq 1) {
    & "$dbg\umdh.exe" "-p:$($p.Id)" "-f:$env:RUNNER_TEMP\umdh-$m.txt" 2>&1 | Select-Object -Last 5
  }
  Mem "snapshot-after-$m"
}
function Screen($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save("$out\$name.png")
}
Add-Type -AssemblyName System.Drawing

if ($part -eq 3) {
  $site = "$env:RUNNER_TEMP\site"
  New-Item -ItemType Directory -Force $site | Out-Null
  foreach ($i in 1..21) {
    $rows = (1..2000 | ForEach-Object { "<p>Page $i, line ${_}: a sentence of ordinary words to lay out and draw.</p>" }) -join "`n"
    Set-Content -Path "$site\p$i.html" -Value "<!doctype html><title>p$i</title><script>window.kept = Array.from({length: 100000}, (_, n) => ({n, page: $i}))</script>$rows"
  }
  $server = Start-Process python -ArgumentList '-m', 'http.server', '8123', '--bind', '127.0.0.1', '--directory', $site -PassThru -WindowStyle Hidden
  Start-Sleep 3
  $first = 'http://127.0.0.1:8123/p1.html'
} else {
  $first = 'https://en.wikipedia.org/wiki/Web_browser'
}
$p = Start-Process $exe -ArgumentList '--profile', $prof, $first -PassThru
$window = [IntPtr]::Zero
foreach ($i in 1..600) {
  Start-Sleep -Milliseconds 100
  foreach ($h in [W.U]::Windows($p.Id)) { if ([W.U]::Text($h) -like '*Preck') { $window = $h } }
  if ($window -ne [IntPtr]::Zero) { break }
}
foreach ($h in [W.U]::Windows($p.Id)) { "window $h '$([W.U]::Text($h))'" }
if ($window -eq [IntPtr]::Zero) { Screen 'no-window'; throw 'no window of the browser' }
[void][W.U]::MoveWindow($window, 0, 0, 1200, 1000, $true)
Start-Sleep 8

if ($part -eq 3) {
  Mem 'pages-1'; Report 'history-1.tsv'
  foreach ($i in 2..21) {
    Go "127.0.0.1:8123/p$i.html"; Start-Sleep 5
    "page $i title $(Title)"
    Mem "pages-$i"
    if ($i -eq 10 -or $i -eq 21) { Start-Sleep 20; Mem "pages-$i-settled"; Report "history-$i.tsv" }
  }
  foreach ($i in 1..5) { Keys '%{LEFT}'; $sw = [Diagnostics.Stopwatch]::StartNew(); while ((Title) -notlike "p$(21 - $i)*" -and $sw.ElapsedMilliseconds -lt 10000) { Start-Sleep -Milliseconds 50 }; "back $i to $(Title) after about $($sw.ElapsedMilliseconds) ms" }
  Mem 'after-back'
  Stop-Process $server.Id
} else {
  $sites = 'www.youtube.com/', 'www.amazon.com/', 'github.com/servo/servo', 'www.bbc.com/news', 'www.yahoo.com/', 'www.twitch.tv/', 'open.spotify.com/', 'www.washingtonpost.com/', 'duckduckgo.com/'
  $changes = @(
    'en.wikipedia.org/wiki/Operating_system', 'www.youtube.com/trending', 'www.amazon.com/gp/bestsellers/', 'github.com/rust-lang/rust', 'www.bbc.com/sport',
    'www.yahoo.com/news/', 'www.twitch.tv/directory', 'open.spotify.com/search', 'www.washingtonpost.com/world/', 'duckduckgo.com/about',
    'en.wikipedia.org/wiki/Computer', 'www.youtube.com/feed/explore', 'www.amazon.com/gp/new-releases/', 'github.com/torvalds/linux', 'www.bbc.com/business',
    'www.yahoo.com/entertainment/', 'www.twitch.tv/p/en/about/', 'open.spotify.com/genre/section0JQ5DAqbMKFEC4WFtoNRpw', 'www.washingtonpost.com/technology/', 'duckduckgo.com/duckduckgo-help-pages/',
    'en.wikipedia.org/wiki/Internet', 'www.youtube.com/', 'www.amazon.com/', 'github.com/python/cpython', 'www.bbc.com/innovation',
    'www.yahoo.com/tech/', 'www.twitch.tv/jobs', 'open.spotify.com/', 'www.washingtonpost.com/sports/')
  # Stop at once if the keys do not arrive: half an hour with one tab says nothing.
  foreach ($u in $sites) {
    $before = Title; Keys '^t'; Go $u; Start-Sleep 8; $after = Title; "opened $u title $after"
    if ($after -eq $before) { Screen 'not-opened'; throw "the tab for $u did not open" }
  }
  $clock = [Diagnostics.Stopwatch]::StartNew()
  Mem 'minute-0'
  $failed = 0
  foreach ($m in 1..30) {
    if ($p.HasExited) { "ENDED, exit $($p.ExitCode)"; break }
    while ($clock.Elapsed.TotalSeconds -lt $m * 60) { Start-Sleep -Milliseconds 500 }
    Mem "minute-$m"
    if ($m -eq 5 -or $m -eq 30) { Snapshot $m; Screen "screen-$m" }
    $n = $m - 2
    if ($n -ge 0 -and $n -lt $changes.Count -and $m -lt 30) {
      Show-Tab (($n % 10) + 1); $before = Title
      Go $changes[$n]; Start-Sleep 10; $after = Title
      Wheel 10; Start-Sleep 3; Wheel 10
      if ($after -eq $before) { $failed++ }
      "CHANGE minute $m '$before' -> '$after'"
    }
  }
  "titles that stayed the same: $failed"
  if ($part -eq 1) {
    & "$dbg\umdh.exe" "$env:RUNNER_TEMP\umdh-5.txt" "$env:RUNNER_TEMP\umdh-30.txt" "-f:$out\umdh-diff.txt" 2>&1 | Select-Object -Last 5
  }
}
if (-not $p.HasExited) { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(30000)) { Stop-Process $p.Id -Force } }
'END'
exit 0
