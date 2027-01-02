# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Job only: what the collection of hidden tabs costs and gains on Windows (issue #2638).
# One program; the base is a run with PRECK_PROBE_NOGC set. Part 1: base, then with the rule. Part 2: the other
# order. Part 3: both with UMDH stack traces.
$ErrorActionPreference = 'Stop'
$part = [int]$env:JOB_PART
$out = $env:JOB_RESULTS
New-Item -ItemType Directory -Force $out, target\release | Out-Null
New-Item -ItemType File -Force target\release\servoshell.exe | Out-Null
# The UMDH of the Windows 11 kits records no stacks; take the one of the Windows 10 kit.
if ($part -eq 3) {
  $t = "$env:RUNNER_TEMP\sdk10"
  Invoke-WebRequest 'https://go.microsoft.com/fwlink/p/?linkid=2120843' -OutFile "$env:RUNNER_TEMP\winsdksetup.exe"
  Start-Process -Wait "$env:RUNNER_TEMP\winsdksetup.exe" -ArgumentList '/layout', $t, '/features', 'OptionId.WindowsDesktopDebuggers', '/quiet', '/norestart'
  $msi = Get-ChildItem $t -Recurse -Filter 'X64 Debuggers And Tools*.msi' | Select-Object -First 1
  if (-not $msi) { throw 'no debugger package of the Windows 10 kit' }
  Start-Process -Wait msiexec -ArgumentList '/a', "`"$($msi.FullName)`"", '/qn', "TARGETDIR=$t\x"
  $umdh = (Get-ChildItem "$t\x" -Recurse -Filter umdh.exe | Where-Object FullName -like '*x64*' | Select-Object -First 1).FullName
  if (-not $umdh) { throw 'no umdh.exe in the package' }
}
$env:CARGO_PROFILE_RELEASE_LTO = 'false'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '16'
$env:CARGO_PROFILE_RELEASE_DEBUG = 'line-tables-only'
.\mach build --release --media-stack dummy -p preck-shell --no-default-features --features window,spidermonkey
if ($LASTEXITCODE -ne 0) { throw 'the build failed' }
$ErrorActionPreference = 'Continue'
$exe = (Resolve-Path target\release\preck-shell.exe).Path
$env:_NT_SYMBOL_PATH = "$(Split-Path $exe);srv*$env:RUNNER_TEMP\sym*https://msdl.microsoft.com/download/symbols"
if ($part -eq 3) {
  & "$(Split-Path $umdh)\gflags.exe" /i preck-shell.exe +ust
  $key = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\preck-shell.exe'
  New-ItemProperty $key -Name StackTraceDatabaseSizeInMb -PropertyType DWord -Value 1024 -Force | Out-Null
}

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
function Mem($what) {
  $script:p.Refresh()
  "MEM $what $(Get-Date -Format HH:mm:ss) private $([int]($script:p.PrivateMemorySize64 / 1MB)) ws $([int]($script:p.WorkingSet64 / 1MB))"
}
function Screen($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
  $bmp.Save("$out\$name.png")
}
$probe = "$env:RUNNER_TEMP\probe"
New-Item -ItemType Directory -Force $probe | Out-Null
$env:PRECK_PROBE_DIR = $probe
function Snapshot($name) {
  Set-Content -Path "$probe\ask.tmp" -Value "$name.tsv" -NoNewline
  Move-Item -Force "$probe\ask.tmp" "$probe\ask"
  foreach ($i in 1..90) { if (Test-Path "$probe\$name.tsv") { break }; Start-Sleep 1; if ($i % 5 -eq 0) { Front; Wheel 1 } }
  if (Test-Path "$probe\$name.tsv") {
    Start-Sleep 1; Copy-Item "$probe\$name.tsv" "$out\$name.tsv"
    $sum = @{}
    Select-String -Path "$out\$name.tsv" -Pattern 'probe-(count|heap)/' | ForEach-Object { $f = $_.Line -split "`t"; $sum[$f[2]] += [long]$f[1] }
    foreach ($k in ($sum.Keys | Sort-Object)) { "SUM $name $k $($sum[$k])" }
  } else { "no memory report $name" }
  Mem "after-$name"
}
function Stacks($label) {
  & $umdh "-p:$($script:p.Id)" "-f:$env:RUNNER_TEMP\umdh-$label.txt" 2>&1 | Select-Object -Last 5
  $diff = "$env:RUNNER_TEMP\diff-$label.txt"
  & $umdh "$env:RUNNER_TEMP\umdh-start.txt" "$env:RUNNER_TEMP\umdh-$label.txt" "-f:$diff" 2>&1 | Select-Object -Last 5
  python etc\job\umdh2.py $diff | Tee-Object "$out\malloc-$label.txt"
  Remove-Item -Force $diff
}
# 300 points of the page area.
function Picture {
  $bmp = New-Object System.Drawing.Bitmap 800, 600
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen(100, 250, 0, 0, $bmp.Size)
  $s = New-Object System.Text.StringBuilder
  foreach ($x in 0..19) { foreach ($y in 0..14) { [void]$s.Append($bmp.GetPixel($x * 40 + 7, $y * 40 + 7).ToArgb()).Append(',') } }
  $g.Dispose(); $bmp.Dispose()
  $s.ToString()
}
function Now { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }
# Shows a tab that was hidden: how long until the screen changes, then one click into the page.
function Visit($t) {
  if ($t -eq 9) { Keys '^8'; Start-Sleep 5; $k = '^{TAB}' } elseif ($t -eq 10) { $k = '^9' } else { $k = "^$t" }
  Front
  $old = Picture
  $from = Now
  $clock = [Diagnostics.Stopwatch]::StartNew()
  [System.Windows.Forms.SendKeys]::SendWait($k)
  $changed = -1
  while ($clock.ElapsedMilliseconds -lt 5000) { if ((Picture) -ne $old) { $changed = $clock.ElapsedMilliseconds; break } }
  Start-Sleep 4
  $title = Title
  [void][W.U]::SetCursorPos(20, 600)
  $click = Now
  [W.U]::mouse_event(0x2, 0, 0, 0, [IntPtr]::Zero); [W.U]::mouse_event(0x4, 0, 0, 0, [IntPtr]::Zero)
  Start-Sleep 3
  "VISIT tab $t key-at $from picture-ms $changed click-at $click title $title"
}

# A new browser with an empty profile, its window found and placed.
function Open-Browser($name, $url) {
  $dir = "$env:RUNNER_TEMP\prof-$name"
  New-Item -ItemType Directory -Force $dir | Out-Null
  Remove-Item -Force "$probe\*" -ErrorAction SilentlyContinue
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
function Close-Browser {
  if (-not $script:p.HasExited) { [void]$script:p.CloseMainWindow(); [void]$script:p.WaitForExit(30000) }
  if (-not $script:p.HasExited) { Stop-Process $script:p.Id -Force; $script:p.WaitForExit() }
}

$sites = 'www.youtube.com/', 'www.amazon.com/', 'github.com/servo/servo', 'www.bbc.com/news', 'www.yahoo.com/', 'www.twitch.tv/', 'open.spotify.com/', 'www.washingtonpost.com/', 'duckduckgo.com/'
$changes = @(
  'en.wikipedia.org/wiki/Operating_system', 'www.youtube.com/trending', 'www.amazon.com/gp/bestsellers/', 'github.com/rust-lang/rust', 'www.bbc.com/sport',
  'www.yahoo.com/news/', 'www.twitch.tv/directory', 'open.spotify.com/search', 'www.washingtonpost.com/world/', 'duckduckgo.com/about',
  'en.wikipedia.org/wiki/Computer', 'www.youtube.com/feed/explore', 'www.amazon.com/gp/new-releases/', 'github.com/torvalds/linux', 'www.bbc.com/business',
  'www.yahoo.com/entertainment/', 'www.twitch.tv/p/en/about/', 'open.spotify.com/genre/section0JQ5DAqbMKFEC4WFtoNRpw', 'www.washingtonpost.com/technology/', 'duckduckgo.com/duckduckgo-help-pages/',
  'en.wikipedia.org/wiki/Internet', 'www.youtube.com/', 'www.amazon.com/', 'github.com/python/cpython', 'www.bbc.com/innovation',
  'www.yahoo.com/tech/', 'www.twitch.tv/jobs', 'open.spotify.com/', 'www.washingtonpost.com/sports/')
$variants = if ($part -eq 2) { 'rule', 'base' } else { 'base', 'rule' }
foreach ($s in $variants) {
  "SESSION $s"
  if ($s -eq 'base') { $env:PRECK_PROBE_NOGC = '1' } else { Remove-Item Env:PRECK_PROBE_NOGC -ErrorAction SilentlyContinue }
  Open-Browser "tabs$s" 'https://en.wikipedia.org/wiki/Web_browser'
  if ($part -eq 3) { & $umdh "-p:$($p.Id)" "-f:$env:RUNNER_TEMP\umdh-start.txt" 2>&1 | Select-Object -Last 5 }
  # Stop at once if the keys do not arrive: half an hour with one tab says nothing.
  foreach ($u in $sites) {
    $before = Title; Keys '^t'; Go $u; Start-Sleep 8; $after = Title; "opened $u title $after"
    if ($after -eq $before -and $after -notlike 'New tab*') { Screen 'not-opened'; throw "the tab for $u did not open" }
  }
  $clock = [Diagnostics.Stopwatch]::StartNew()
  Mem 'minute-0'
  foreach ($m in 1..30) {
    if ($p.HasExited) { "ENDED, exit $($p.ExitCode)"; break }
    while ($clock.Elapsed.TotalSeconds -lt $m * 60) { Start-Sleep -Milliseconds 500 }
    Mem "minute-$m"
    # Per thread: collector heap and malloc heap, and which tabs share it.
    if ($part -ne 3 -and $m % 5 -eq 0) { Snapshot "$s-m$m" }
    # Every part changes pages.
    $n = $m - 2
    if ($n -ge 0 -and $n -lt $changes.Count -and $m -lt 30) {
      Show-Tab (($n % 10) + 1); $before = Title
      Go $changes[$n]; Start-Sleep 10; $after = Title
      Wheel 10; Start-Sleep 3; Wheel 10
      "CHANGE minute $m '$before' -> '$after'"
    }
  }
  Screen "screen-$s-30"
  if ($part -eq 3) {
    Snapshot "$s-m30"
    Stacks $s
  } else {
    # Four minutes without a change: every hidden thread has had its turn (60 to 116 s).
    Start-Sleep 240
    Mem 'minute-34'
    Snapshot "$s-m34"
    foreach ($t in 1, 2, 3, 4, 5, 6, 7, 9, 10) { Visit $t }
    Mem 'after-visits'
  }
  Close-Browser
}
'END'
exit 0
