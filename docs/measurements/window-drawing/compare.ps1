# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Compares the browser window as the processor draws it (--software) with the window as wgpu
# draws it (issue #1615): pictures taken from the screen and the tree that UI Automation reads,
# at the text sizes 100, 150 and 200 per cent. For Windows, as a job run by hand
# (docs/checks.md, "Jobs by hand"); it needs a desktop that somebody is logged in to.
# Results: pictures, trees and summary.md in $env:JOB_RESULTS.

$ErrorActionPreference = 'Stop'
$out = $env:JOB_RESULTS
New-Item -ItemType Directory -Force $out | Out-Null

# `.\mach build` looks for `servoshell.exe` after any build, to copy the DLLs beside it
# (docs/checks/build/parts.md). An empty file is enough; nothing here runs it.
if (-not (Test-Path target\debug\servoshell.exe)) {
    New-Item -ItemType File -Force target\debug\servoshell.exe | Out-Null
}
.\mach build --media-stack dummy --locked -p preck-shell
if ($LASTEXITCODE -ne 0) { throw 'mach build -p preck-shell failed' }
cargo build --locked -p preck-uia-check
if ($LASTEXITCODE -ne 0) { throw 'cargo build -p preck-uia-check failed' }
$shell = "$PWD\target\debug\preck-shell.exe"
$uia = "$PWD\target\debug\uia-dump.exe"

# 800x500 at 200 per cent needs 1600x1000 pixels.
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Host }
catch { Write-Host "the resolution stays as it is: $_" }

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class Win
{
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int height, uint flags);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
}

'@
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
[void][Win]::SetProcessDPIAware()

# A page with text: sizes, weights, a serif and a fixed-width face, small print.
$page = Join-Path $env:RUNNER_TEMP 'text.html'
Set-Content -Path $page -Encoding utf8 -Value @'
<!doctype html><meta charset="utf-8"><title>Text</title>
<style>body{font-family:sans-serif;margin:16px;color:#111;background:#fff}
.s{font-size:11px}.g{color:#666}.serif{font-family:serif}pre{font-size:13px}</style>
<h1>The quick brown fox jumps over the lazy dog</h1>
<p>Sphinx of black quartz, judge my vow. 0123456789 ÄÖÜ æøå éèê fi fl — “quotes”.</p>
<p class="serif"><i>Pack my box</i> with <b>five dozen</b> liquor jugs. <a href="#x">A link</a></p>
<p class="s g">Small grey print: illiterate minimum, rn m, Il1 O0, the smallest a page often uses.</p>
<pre>fn main() { println!("{}", 1 + 1); }  |||| ____ ----</pre>
<p><button>A button</button> <input value="A text field"> <input type="checkbox" checked></p>
'@
$text = ([Uri]$page).AbsoluteUri

# Each scene: the address, what is done once the window is there (uia-dump commands) and the
# keys pressed after that (Press).
$scenes = @(
    @{ Name = 'page'; Address = $text },
    @{ Name = 'tabs'; Address = $text; Press = @('^t', '^t', '^1') },
    @{ Name = 'menu'; Address = $text; Uia = @('expand', 'Menu') },
    @{ Name = 'tab-menu'; Address = $text; Uia = @('focus', 'Text'); Press = @('+{F10}') },
    @{ Name = 'site-panel'; Address = $text; Uia = @('expand', 'Site information') },
    @{ Name = 'new-tab'; Address = $text; Press = @('^t') },
    @{ Name = 'settings'; Address = 'about:settings' },
    @{ Name = 'bookmarks'; Address = 'about:bookmarks' },
    @{ Name = 'history'; Address = 'about:history' },
    @{ Name = 'downloads'; Address = 'about:downloads' }
)

$script:failed = @()

function Capture([IntPtr]$hwnd, [string]$file) {
    $r = New-Object Win+RECT
    [void][Win]::GetWindowRect($hwnd, [ref]$r)
    $w = $r.Right - $r.Left
    $h = $r.Bottom - $r.Top
    $bitmap = New-Object System.Drawing.Bitmap $w, $h
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($r.Left, $r.Top, 0, 0, $bitmap.Size)
    $bitmap.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    $graphics.Dispose()
    $bitmap.Dispose()
}

function Run($scene, [int]$percent, [string]$drawer) {
    $label = "$($scene.Name)-$percent-$drawer"
    Write-Host "== $label"
    $folder = Join-Path $env:RUNNER_TEMP "profile-$label"
    New-Item -ItemType Directory -Force $folder | Out-Null
    Set-Content -Path (Join-Path $folder 'settings.json') -Encoding ascii `
        -Value "{`"form`":1,`"mode`":`"user-friendly`",`"values`":{`"appearance.text_size`":`"$percent`"}}"
    $arguments = @('--profile', $folder, '--size', '800x500')
    if ($drawer -eq 'processor') {
        $arguments += '--software'
        Remove-Item Env:ICED_BACKEND -ErrorAction SilentlyContinue
    } else {
        # Without this the stand-in adapter is passed over for the processor.
        $env:ICED_BACKEND = 'wgpu'
    }
    $errors = Join-Path $out "$label.err.txt"
    $process = Start-Process -FilePath $shell -ArgumentList ($arguments + $scene.Address) -RedirectStandardError $errors -PassThru
    try {
        & $uia --pid $process.Id --wait 120 expect Button Minimize | Out-Host
        if ($LASTEXITCODE -ne 0) { throw 'no window' }
        $process.Refresh()
        $hwnd = $process.MainWindowHandle
        # No new size: only to the corner, and above everything.
        [void][Win]::SetWindowPos($hwnd, [IntPtr]::Zero, 0, 0, 0, 0, 0x1)
        [void][Win]::SetForegroundWindow($hwnd)
        [void][Win]::SetCursorPos(1919, 700)
        Start-Sleep -Seconds 6
        if ($scene.Uia) {
            $commands = $scene.Uia
            & $uia --pid $process.Id --wait 60 @commands | Out-Host
            if ($LASTEXITCODE -ne 0) { throw "uia-dump $commands failed" }
            Start-Sleep -Seconds 2
        }
        foreach ($key in @($scene.Press | Where-Object { $_ })) {
            [System.Windows.Forms.SendKeys]::SendWait($key)
            Start-Sleep -Seconds 2
        }
        Start-Sleep -Seconds 3
        Capture $hwnd (Join-Path $out "$label.png")
        Start-Sleep -Milliseconds 800
        Capture $hwnd (Join-Path $out "$label-again.png")
        $tree = & $uia --pid $process.Id --wait 60 dump
        if ($LASTEXITCODE -ne 0) { throw 'uia-dump dump failed' }
        # The line that names the window holds the process's number.
        $tree | Where-Object { $_ -notmatch '^uia-dump: window ' } | Set-Content (Join-Path $out "$label.tree.txt") -Encoding utf8
    } catch {
        Write-Host "FAIL ${label}: $_"
        $script:failed += "${label}: $_"
    } finally {
        if (-not $process.HasExited) { & taskkill.exe /PID $process.Id /T /F 2>&1 | Out-Null }
        Start-Sleep -Seconds 2
    }
    $said = Get-Content $errors -Raw -ErrorAction SilentlyContinue
    $wanted = if ($drawer -eq 'processor') { 'drawn by the processor' } else { 'drawn with wgpu' }
    # The line is written where a web page is drawn, so the browser's own pages do not have it.
    if ($scene.Address -notlike 'about:*' -and "$said" -notmatch $wanted) { $script:failed += "${label}: standard error does not say '$wanted'" }
}

foreach ($percent in 100, 150, 200) {
    foreach ($scene in $scenes) {
        Run $scene $percent 'processor'
        Run $scene $percent 'wgpu'
    }
}
Set-Content -Path (Join-Path $out 'failed.txt') -Value ($script:failed -join "`n") -Encoding utf8
if ($script:failed.Count -eq 0) { Remove-Item (Join-Path $out 'failed.txt') }
uv run --no-project --with pillow python "$PSScriptRoot\tables.py" $out
if ($LASTEXITCODE -ne 0) { throw 'tables.py failed' }
if ($script:failed.Count -gt 0) { exit 1 }
exit 0
