# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Job only: ten tabs over half an hour on Windows in one process, twice in each part (issue #2638).
# Part 1: 8 kept pages, no collection. Part 2: 3 kept, no collection. Part 3: 8 kept, with the
# collection of a discarded page. Part 4: 3 kept, with it. At minute 5 and 30 of each session: the
# memory report with what is alive, and the heaps.
$ErrorActionPreference = 'Stop'
$part = [int]$env:JOB_PART
$out = $env:JOB_RESULTS
New-Item -ItemType Directory -Force $out, target\release | Out-Null
New-Item -ItemType File -Force target\release\servoshell.exe | Out-Null
$kept = if ($part -eq 1 -or $part -eq 3) { 8 } else { 3 }
$collect = $part -ge 3
$source = 'components\config\prefs.rs'
$text = Get-Content -Raw $source
$new = $text.Replace('session_history_max_kept_pages: 8,', "session_history_max_kept_pages: $kept,")
if ($kept -ne 8 -and $new -ceq $text) { throw 'the number of kept pages was not applied' }
Set-Content -NoNewline -Path $source -Value $new
$source = 'components\script\event_loop\script_thread.rs'
$text = Get-Content -Raw $source
if ($collect) {
  $new = $text -replace '(fn collect_garbage_of_a_page_if_due[\s\S]*?)JS_GC\(cx, GCReason::API\);', '$1let t = Instant::now(); JS_GC(cx, GCReason::API); eprintln!("PAGEGC {} us bound {}", t.elapsed().as_micros(), in_use);'
} else {
  $new = $text.Replace('self.collect_garbage_of_a_page_later();', '{}')
}
if ($new -ceq $text) { throw 'the change for the collection was not applied' }
Set-Content -NoNewline -Path $source -Value $new
"BUILD kept $kept collect $collect"
$env:CARGO_PROFILE_RELEASE_LTO = 'false'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '16'
.\mach build --release --media-stack dummy -p preck-shell --no-default-features --features window,spidermonkey
if ($LASTEXITCODE -ne 0) { throw 'the build failed' }
$ErrorActionPreference = 'Continue'
$exe = (Resolve-Path target\release\preck-shell.exe).Path

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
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

function Title { [W.U]::Text($script:window) }
function Front { [void][W.U]::SetForegroundWindow($script:window); Start-Sleep -Milliseconds 300 }
function Keys($k) { Front; [System.Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds 300 }
function Go($url) { Keys '^l'; Keys $url; Keys '{ENTER}' }
function Wheel($n) { [void][W.U]::SetCursorPos(600, 500); foreach ($i in 1..$n) { [W.U]::mouse_event(0x800, 0, 0, -120, [IntPtr]::Zero); Start-Sleep -Milliseconds 100 } }
function Show-Tab($t) { if ($t -le 8) { Keys "^$t" } elseif ($t -eq 10) { Keys '^9' } else { Keys '^8'; Keys '^{TAB}' } }
$probe = "$env:RUNNER_TEMP\probe"
New-Item -ItemType Directory -Force $probe | Out-Null
$env:PRECK_PROBE_DIR = $probe
$dbg = 'C:\Program Files (x86)\Windows Kits\10\Debuggers\x64'
"cdb $(Test-Path "$dbg\cdb.exe")"
function Snapshot($name) {
  Set-Content -Path "$probe\ask.tmp" -Value "$name.tsv" -NoNewline
  Move-Item -Force "$probe\ask.tmp" "$probe\ask"
  foreach ($i in 1..60) { if (Test-Path "$probe\$name.tsv") { break }; Start-Sleep 1; if ($i % 5 -eq 0) { Front; Wheel 1 } }
  if (Test-Path "$probe\$name.tsv") {
    Start-Sleep 1; Copy-Item "$probe\$name.tsv" "$out\$name.tsv"
    Select-String -Path "$out\$name.tsv" -Pattern 'probe-count/' | ForEach-Object { $f = $_.Line -split "`t"; "COUNT $name $($f[2]) $($f[1])" }
  } else { "no memory report $name" }
  & "$dbg\cdb.exe" -pv -p $script:p.Id -c '!address -summary; !heap -s; qd' > "$out\address-$name.txt" 2>&1
  Mem "after-$name"
}
function Mem($what) {
  $p.Refresh()
  "MEM $what $(Get-Date -Format HH:mm:ss) private $([int]($p.PrivateMemorySize64 / 1MB)) ws $([int]($p.WorkingSet64 / 1MB))"
}
function Screen($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save("$out\$name.png")
}
# A new browser with an empty profile, its window found and placed.
function Open-Browser($name, $url) {
  $dir = "$env:RUNNER_TEMP\prof-$name"
  New-Item -ItemType Directory -Force $dir | Out-Null
  $script:p = Start-Process $exe -ArgumentList '--one-process', '--profile', $dir, $url -PassThru -RedirectStandardError "$out\stderr-$name.txt"
  $script:window = [IntPtr]::Zero
  foreach ($i in 1..600) {
    Start-Sleep -Milliseconds 100
    foreach ($h in [W.U]::Windows($script:p.Id)) { if ([W.U]::Text($h) -like '*Preck') { $script:window = $h } }
    if ($script:window -ne [IntPtr]::Zero) { break }
  }
  if ($script:window -eq [IntPtr]::Zero) { Screen "no-window-$name"; throw "no window of the browser ($name)" }
  [void][W.U]::MoveWindow($script:window, 0, 0, 1200, 1000, $true)
  Start-Sleep 8
}
# The runner ends what is left of a browser when the job ends.
function Close-Browser { if (-not $script:p.HasExited) { [void]$script:p.CloseMainWindow(); [void]$script:p.WaitForExit(30000) } }

foreach ($s in 1, 2) {
"SESSION $s"
Open-Browser "tabs$s" 'https://en.wikipedia.org/wiki/Web_browser'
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
  # A slow site still says "New tab", as the one before it may: that is not a failure.
  if ($after -eq $before -and $after -notlike 'New tab*') { Screen 'not-opened'; throw "the tab for $u did not open" }
}
$clock = [Diagnostics.Stopwatch]::StartNew()
Mem 'minute-0'
$failed = 0
foreach ($m in 1..30) {
  if ($p.HasExited) { "ENDED, exit $($p.ExitCode)"; break }
  while ($clock.Elapsed.TotalSeconds -lt $m * 60) { Start-Sleep -Milliseconds 500 }
  Mem "minute-$m"
    if ($m -eq 5 -or $m -eq 30) { Snapshot "s$s-m$m" }
  if ($m -eq 5 -or $m -eq 30) { Screen "screen-s$s-$m" }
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
Close-Browser
if (-not $p.HasExited) { Stop-Process $p.Id -Force; $p.WaitForExit() }
$pauses = @(Select-String -Path "$out\stderr-tabs$s.txt" -Pattern 'PAGEGC (\d+) us' | ForEach-Object { [int]$_.Matches[0].Groups[1].Value } | Sort-Object)
"PAUSES session $s count $($pauses.Count) us $($pauses -join ' ')"

}
'END'
exit 0
