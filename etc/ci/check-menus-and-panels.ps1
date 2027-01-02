# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The menus and panels of the browser window, looked at in a picture of the screen (issue #2354,
# docs/checks/build/windows.md). UI Automation reads a menu from the tree, so it also passes on
# a menu that is not drawn (issue #2348). This script starts the packed program with the graphics
# renderer and then with the processor's, opens each menu and panel, and looks at the picture at a
# few places: the ground, the edge and the words. It needs a desktop that somebody is logged in to,
# with nothing else on top, and it uses the mouse and the keyboard.
#
#   check-menus-and-panels.ps1 -Shell <folder of the packed program>\preck-shell.exe
#
# The list of menus and panels is read from the sources of the window (-Source): one that no case
# below covers fails the check.

param(
    [Parameter(Mandatory = $true)][string]$Shell,
    # The root of the repository, at the commit of the program.
    # (Set below: Windows PowerShell started with -File has no $PSScriptRoot here yet.)
    [string]$Source,
    # Where the pictures, the profiles and the downloads go.
    [string]$Out = (Join-Path ([IO.Path]::GetTempPath()) 'menus-and-panels'),
    [ValidateSet('graphics', 'processor')][string[]]$Renderer = @('graphics', 'processor'),
    # Only the cases with these names (for work on the script).
    [string[]]$Only = @(),
    [int]$Port = 8766
)

$ErrorActionPreference = 'Stop'
if (-not $Source) { $Source = Join-Path $PSScriptRoot '..\..' }
# `powershell -File` hands a list over as one word.
$Only = @($Only | ForEach-Object { $_ -split ',' } | Where-Object { $_ })

# ---------- the cases ----------
#
# `Covers` names what of the code a case looks at (Get-Listed). `Ground` and `Edge` are roles of
# palette.toml.

$page = "http://localhost:$Port/"

$cases = @(
    @{ Name = 'menu'; Covers = 'Surface Menu'; Address = $page; Open = {
            Click '^Button Menu$'
            Look-At (Get-Box '^Menu Menu$') 'background' 'left', 'bottom' (Get-Box '^MenuItem Open a new tab') } }
    @{ Name = 'tab-menu'; Covers = 'Surface TabMenu', 'fn tab_menu_layer'; Address = $page; Open = {
            Click '^TabItem Plain page' -Right
            Look-At (Get-Box '^Menu Tab menu$') 'background' 'left', 'bottom' (Get-Box '^MenuItem Close tab') } }
    @{ Name = 'group-menu'; Covers = 'Surface GroupMenu', 'Layer Status', 'fn group_menu_layer'; Address = $page; Open = {
            Click '^TabItem Plain page' -Right
            Click '^MenuItem Add to new group'
            Look-At (Get-Box '^Menu Group menu$') 'background' 'left', 'bottom' (Get-Box '^MenuItem Ungroup')
            # The status says that the group was made.
            Look-At (Get-Box '^StatusBar Status$') 'panel' 'left', 'bottom' (Get-Box '^Text Tab group .* made') 'status' } }
    @{ Name = 'site-panel'; Covers = 'Surface Panel'; Address = $page; Open = {
            Click '^Button Site information$'
            Look-At (Get-Box '^Window Site information$') 'panel' 'left', 'top' (Get-Box '^Text localhost') } }
    # The page takes a picture from another site (127.0.0.1 beside localhost), so the panel says
    # that its cookies and data were refused (issue #2390).
    @{ Name = 'site-panel-embedded'; Covers = 'Surface Panel'; Address = "${page}embedded"; Open = {
            Click '^Button Site information$'
            Look-At (Get-Box '^Window Site information$') 'panel' 'left', 'top' (Get-Box '^Button Allow on this site') } }
    @{ Name = 'find-bar'; Covers = 'Surface Find'; Address = $page; Open = {
            Keys '^f'
            Look-At (Get-Box '^Group Find in page$') 'background' @() (Get-Box '^Button Close find bar') } }
    @{ Name = 'suggestions'; Covers = 'Surface Suggestions'; Address = $page; Open = {
            Keys '^t'
            Keys 'localhost'
            Look-At (Get-Box '^List Suggestions$') 'background' 'left', 'bottom' (Get-Box '^ListItem .*Plain page') } }
    @{ Name = 'question-and-notification'; Covers = 'Surface Question', 'Surface Notification'; Address = "${page}notify"; Open = {
            # The page asks when it is pressed.
            Click '^Group Page$'
            Look-At (Get-Box '^Window Show notifications') 'panel' 'left', 'top' (Get-Box '^Button Allow this time') 'question'
            Click '^Button Allow this time'
            Look-At (Get-Box '^Window Notification from') 'panel' 'left', 'bottom' (Get-Box '^Button Close the notification') 'notification' } }
    # The list of a `<select>`: the control fills the page, so a press in its middle opens it.
    @{ Name = 'select-list'; Covers = 'fn select_layer'; Address = "${page}select"; Open = {
            Click '^Group Page$'
            Look-At (Get-Box '^List Choices$') 'background' 'left', 'bottom' (Get-Box '^ListItem Cherry') } }
    # The box of a page's `alert`, which the page shows by itself. Its lower edge can fall
    # between two rows of pixels and be blurred over both, so the upper one is looked at.
    @{ Name = 'page-message'; Covers = 'fn page_message_layer'; Address = "${page}message"; Open = {
            Look-At (Get-Box '^Window .* says$') 'panel' 'left', 'top' (Get-Box '^Button OK') } }
    @{ Name = 'downloads'; Covers = 'Surface Downloads', 'Popup download_view'; Address = $page; Open = {
            Keys '^l'
            Keys "${page}file.bin{ENTER}"
            Click '^Button Downloads'
            Look-At (Get-Box '^Window Downloads$') 'panel' 'left', 'bottom' (Get-Box '^Button Show all downloads')
            $more = Get-Box '^Button More for'
            Click '^Button More for'
            Look-At-RowMenu $more 'download-row-menu' '^Button Remove from the list: ' } }
    @{ Name = 'bookmarks'; Covers = 'Surface Sidebar', 'Popup bookmarks_view'; Address = $page; Open = {
            Keys '^d'
            Keys '{ESC}'
            Keys '^l'
            Keys 'about:bookmarks{ENTER}'
            $side = Get-Box '^Group Pages of the browser$'
            # The sidebar has no card: its line is at its right, the side's room away.
            $side.Width += 10
            Look-At $side 'background' 'right' (Get-Box '^Hyperlink History$') 'sidebar'
            $more = Get-Box '^Button More for'
            Click '^Button More for'
            Look-At-RowMenu $more 'bookmark-row-menu' '^Button Edit: ', '^Button Delete: ' } }
    @{ Name = 'history'; Covers = 'Popup history_view'; Address = $page; Open = {
            Keys '^h'
            $more = Get-Box '^Button More for'
            Click '^Button More for'
            Look-At-RowMenu $more 'history-row-menu' '^Button Open in a new tab: ', '^Button Delete all from ' } }
    # Last: its download is never finished.
    @{ Name = 'close-question'; Covers = 'fn close_question_layer'; Address = $page; Open = {
            Keys '^+n'
            Use-Window '^Private window'
            Keys '^l'
            Keys "${page}slow.bin{ENTER}"
            Click '^Button Close$'
            Look-At (Get-Box '^Window A file is still downloading') 'panel' 'left', 'top' (Get-Box '^Button Keep the window open') } }
)

# ---------- the list of menus and panels, from the code ----------

function Get-Listed {
    $src = Join-Path $Source 'preck\shell\src'
    function Variants($file, $name) {
        $text = Get-Content -Raw (Join-Path $src $file)
        if ($text -notmatch "(?s)enum $name \{(.*?)\r?\n\}") { throw "no enum $name in $file" }
        $body = $Matches[1] -replace '(?m)^\s*(//|#).*$', ''
        foreach ($m in [regex]::Matches($body, '(?m)^\s*([A-Z]\w*)')) { $m.Groups[1].Value }
    }
    foreach ($v in (Variants 'surfaces.rs' 'Surface')) { "Surface $v" }
    # The layers that hang over the page and are no surface. `...Outside` draws nothing: it takes
    # the press outside.
    $surfaces = @(Variants 'surfaces.rs' 'Surface')
    foreach ($v in (Variants 'app\motion.rs' 'Layer')) {
        if ($v -notmatch 'Outside$' -and $surfaces -notcontains $v) { "Layer $v" }
    }
    foreach ($file in Get-ChildItem $src -Recurse -Filter *.rs) {
        $text = Get-Content -Raw $file.FullName
        # A menu that hangs from a control (popup.rs). Each one of a file is counted: the
        # second of `history_view` is `Popup history_view 2`, and needs a case of its own.
        $popups = [regex]::Matches($text, 'Popup::new\(').Count
        for ($i = 1; $i -le $popups; $i++) {
            if ($i -eq 1) { "Popup $($file.BaseName)" } else { "Popup $($file.BaseName) $i" }
        }
        # What is laid over the whole window.
        foreach ($m in [regex]::Matches($text, '\bfn (\w+_layer)\b')) {
            if ($m.Groups[1].Value -notmatch '^(start|end)_') { "fn $($m.Groups[1].Value)" }
        }
    }
}

$listed = @(Get-Listed | Sort-Object -Unique)
$covered = @($cases | ForEach-Object { $_.Covers })
$missing = @($listed | Where-Object { $covered -notcontains $_ })
$stale = @($covered | Where-Object { $listed -notcontains $_ })
"menus and panels in the code: $($listed -join ', ')"
if ($missing) { throw "No case of this check looks at: $($missing -join ', '). Give it one in $PSCommandPath." }
if ($stale) { throw "A case of this check names what is not in the code: $($stale -join ', ')." }
$unknown = @($Only | Where-Object { @($cases | ForEach-Object { $_.Name }) -notcontains $_ })
if ($unknown) { throw "no case of the name $($unknown -join ', ')" }

# ---------- the colours ----------

$palette = Get-Content (Join-Path $Source 'preck\shell\palette.toml')
function Table($name) {
    $inside = $false
    $table = @{}
    foreach ($line in $palette) {
        if ($line -match '^\[(.+)\]') { $inside = $Matches[1] -eq $name; continue }
        if ($inside -and $line -match '^([\w-]+)\s*=\s*"?([^"]*)"?') { $table[$Matches[1]] = $Matches[2].Trim() }
    }
    $table
}
$roles = Table 'roles'
$fjord = Table 'fjord-light'
$sizes = Table 'sizes'
function Colour($role) { [System.Drawing.ColorTranslator]::FromHtml($fjord[$roles[$role]]) }

# ---------- the window ----------

Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Desk {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int height, bool repaint);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
}
'@
[void][Desk]::SetProcessDPIAware()
$automation = [System.Windows.Automation.AutomationElement]

# The window of the program whose title matches, moved to the corner of the screen.
function Use-Window([string]$title) {
    $byProcess = New-Object System.Windows.Automation.PropertyCondition $automation::ProcessIdProperty, ([int]$script:process.Id)
    for ($i = 0; $i -lt 100; $i++) {
        foreach ($window in $automation::RootElement.FindAll('Children', $byProcess)) {
            if ($window.Current.ClassName -eq 'Window Class' -and $window.Current.Name -match $title) {
                $script:window = [IntPtr]$window.Current.NativeWindowHandle
                # The tree is made when it is first asked for.
                for ($j = 0; $j -lt 40 -and @(Elements).Count -le 8; $j++) { Start-Sleep -Milliseconds 500 }
                [void][Desk]::MoveWindow($script:window, 10, 10, 900, 640, $true)
                [void][Desk]::SetForegroundWindow($script:window)
                Start-Sleep -Seconds 2
                return
            }
        }
        Start-Sleep -Milliseconds 300
    }
    throw "no window `"$title`""
}

function Elements {
    $automation::FromHandle($script:window).FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)
}

# The element whose "type name" matches, waited for up to 20 seconds.
function Get-Element([string]$pattern) {
    for ($i = 0; $i -lt 40; $i++) {
        foreach ($element in (Elements)) {
            $now = $element.Current
            # An element that left the tree since it was listed has no type any more.
            # Each read asks the window again, so the type is read only once.
            $type = $now.ControlType
            if ($null -eq $type) { continue }
            $said = $type.ProgrammaticName.Substring(12) + ' ' + $now.Name
            if ($said -match $pattern -and -not $now.BoundingRectangle.IsEmpty) { return $element }
        }
        Start-Sleep -Milliseconds 500
    }
    throw "nothing in the window's tree matches `"$pattern`""
}

function Get-Box([string]$pattern) {
    $r = (Get-Element $pattern).Current.BoundingRectangle
    New-Object System.Drawing.Rectangle ([int]$r.X), ([int]$r.Y), ([int]$r.Width), ([int]$r.Height)
}

function Click([string]$pattern, [switch]$Right) {
    $box = Get-Box $pattern
    [void][Desk]::SetCursorPos($box.X + [int]($box.Width / 2), $box.Y + [int]($box.Height / 2))
    Start-Sleep -Milliseconds 200
    $down, $up = if ($Right) { 0x8, 0x10 } else { 0x2, 0x4 }
    [Desk]::mouse_event($down, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 60
    [Desk]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 1500
}

function Keys([string]$keys) {
    [System.Windows.Forms.SendKeys]::SendWait($keys)
    Start-Sleep -Milliseconds 1500
}

# ---------- the picture ----------

# A picture of the screen, with the pointer out of the way so that no tooltip is in it.
function Get-Picture {
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    [void][Desk]::SetCursorPos($screen.Width - 2, $screen.Height - 60)
    Start-Sleep -Milliseconds 1200
    $picture = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
    $graphics = [System.Drawing.Graphics]::FromImage($picture)
    $graphics.CopyFromScreen(0, 0, 0, 0, $picture.Size)
    $graphics.Dispose()
    $picture
}

# Keeps the part of a picture that the window is in.
function Save-Picture($picture, [string]$name) {
    $part = New-Object System.Drawing.Rectangle 0, 0, ([Math]::Min(930, $picture.Width)), ([Math]::Min(670, $picture.Height))
    $kept = $picture.Clone($part, $picture.PixelFormat)
    $kept.Save((Join-Path $script:pictures "$name.png"))
    $kept.Dispose()
}

# How far two colours are apart: the largest difference of red, green or blue.
function Far($a, $b) {
    [Math]::Max([Math]::Abs($a.R - $b.R), [Math]::Max([Math]::Abs($a.G - $b.G), [Math]::Abs($a.B - $b.B)))
}

function Hex($c) { '#{0:x2}{1:x2}{2:x2}' -f $c.R, $c.G, $c.B }

$script:failed = 0

function Check([bool]$ok, [string]$what) {
    if ($ok) { Write-Host "PASS $what" } else { Write-Host "FAIL $what"; $script:failed++ }
}

# A pixel of the edge colour within a few pixels of one side of the box.
function Has-Edge($picture, $box, [string]$side, $want) {
    $cx = $box.X + [int]($box.Width / 2)
    $cy = $box.Y + [int]($box.Height / 2)
    foreach ($off in -3..3) {
        $x, $y = switch ($side) {
            'left' { ($box.Left + $off), $cy }
            'right' { ($box.Right - 1 + $off), $cy }
            'top' { $cx, ($box.Top + $off) }
            'bottom' { $cx, ($box.Bottom - 1 + $off) }
        }
        if ((Far $picture.GetPixel($x, $y) $want) -le 28) { return $true }
    }
    return $false
}

# How many pixels of the box are near the colour of the words.
function Count-Words($picture, $box) {
    $want = Colour 'text'
    $count = 0
    for ($y = $box.Top; $y -lt [Math]::Min($box.Bottom, $picture.Height); $y++) {
        for ($x = $box.Left; $x -lt [Math]::Min($box.Right, $picture.Width); $x++) {
            if ((Far $picture.GetPixel($x, $y) $want) -le 90) { $count++ }
        }
    }
    $count
}

# Looks at a menu or panel: its ground just inside, its edge on the sides named, and its words.
function Look-At($box, [string]$ground, [string[]]$edges, $words, [string]$what = $script:label) {
    $picture = Get-Picture
    Save-Picture $picture $what
    $want = Colour $ground
    $cx = $box.X + [int]($box.Width / 2)
    $cy = $box.Y + [int]($box.Height / 2)
    $places = @(@(($box.Left + 3), $cy), @(($box.Right - 4), $cy), @($cx, ($box.Top + 3)), @($cx, ($box.Bottom - 4)))
    # The site panel has dividing lines, a scroll bar and buttons where these places fall, and
    # they move with its rows. There a place also counts when the ground is a few pixels along
    # its side, and the bottom place is right of the buttons.
    $slack = 0
    if ($what -like 'site-panel*') {
        $slack = 6
        $places[3] = @(($box.Left + [int]($box.Width * 3 / 4)), ($box.Bottom - 4))
    }
    $seen = @(foreach ($i in 0..3) {
        $x, $y = $places[$i]
        $pixel = $picture.GetPixel($x, $y)
        # The first two places are on the upright sides, so they move up and down.
        foreach ($off in (-$slack)..$slack) {
            $near = if ($i -lt 2) { $picture.GetPixel($x, $y + $off) } else { $picture.GetPixel($x + $off, $y) }
            if ((Far $near $want) -le 3) { $pixel = $near; break }
        }
        $pixel
    })
    $good = @($seen | Where-Object { (Far $_ $want) -le 3 }).Count
    # One of the four may be on a row that is marked, or on a letter.
    Check ($good -ge 3) "$what, ground: $good of 4 places are $(Hex $want) (seen $(($seen | ForEach-Object { Hex $_ }) -join ' '))"
    foreach ($side in $edges) {
        Check (Has-Edge $picture $box $side (Colour 'edge')) "$what, edge: $(Hex (Colour 'edge')) at the $side"
    }
    # Without a box for the words, they are looked for inside the card.
    if ($null -eq $words) { $words = [System.Drawing.Rectangle]::Inflate($box, -6, -6) }
    $count = Count-Words $picture $words
    Check ($count -ge 8) "$what, words: $count dark pixels"
    $picture.Dispose()
}

# The menu of a row hangs under its button, with their right edges in line or nearly. UI
# Automation says where each of its entries is (issue #2371): under the button, in the menu.
function Look-At-RowMenu($button, [string]$what, [string[]]$entries) {
    $width = [int][double]$sizes['list_menu_width']
    $picture = Get-Picture
    Save-Picture $picture $what
    $ground = Colour 'background'
    # The top of the menu: the first line of the edge's colour under the button.
    $x = $button.Right - 60
    $top = $null
    foreach ($y in $button.Bottom..($button.Bottom + 8)) {
        if ($null -eq $top -and (Far $picture.GetPixel($x, $y) (Colour 'edge')) -le 28) { $top = $y }
    }
    Check ($null -ne $top) "$what, edge: a line under the button"
    if ($null -eq $top) { $top = $button.Bottom + 3 }
    $seen = @($picture.GetPixel($x, $top + 4), $picture.GetPixel($button.Right - 30, $top + 4))
    Check (@($seen | Where-Object { (Far $_ $ground) -gt 3 }).Count -eq 0) "$what, ground: $(Hex $ground) (seen $(($seen | ForEach-Object { Hex $_ }) -join ' '))"
    $words = New-Object System.Drawing.Rectangle ($button.Right - $width + 30), ($top + 8), ($width - 60), 26
    $count = Count-Words $picture $words
    Check ($count -ge 8) "$what, words: $count dark pixels"
    $picture.Dispose()
    foreach ($entry in $entries) {
        $box = Get-Box $entry
        $inside = $box.Top -ge $top -and $box.Bottom -le $top + 200 -and $box.Width -le $width -and
            $box.Left -ge $button.Right - $width -and $box.Right -le $button.Right + $button.Width
        Check $inside "$what, place of `"$entry`": $box, under the button $button"
    }
}

# ---------- the pages ----------

New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$Shell = (Resolve-Path $Shell).Path

# A server of this computer's own. The page is of a loud colour, so that a card that is not drawn
# shows it.
$server = Start-Job -ArgumentList $Port -ScriptBlock {
    param($Port)
    $listener = New-Object System.Net.HttpListener
    $listener.Prefixes.Add("http://localhost:$Port/")
    $listener.Start()
    $held = @()
    while ($true) {
        $context = $listener.GetContext()
        $response = $context.Response
        $path = $context.Request.Url.AbsolutePath
        if ($path -eq '/file.bin' -or $path -eq '/slow.bin') {
            $response.ContentType = 'application/octet-stream'
            $response.Headers.Add('Content-Disposition', "attachment; filename=$($path.Substring(1))")
            $bytes = New-Object byte[] 2000
        } else {
            $response.ContentType = 'text/html'
            $html = '<!doctype html><title>Plain page</title><body style="background:#c000c0">plain'
            if ($path -eq '/embedded') {
                $html += "<img src='http://127.0.0.1:$Port/picture'>"
            }
            if ($path -eq '/select') {
                $html += '<select style="display:block;width:100%;height:80vh"><option>Apple<option>Cherry<option>Plum</select>'
            }
            if ($path -eq '/message') {
                $html += '<script>setTimeout(function () { alert("A message of the page") }, 500)</script>'
            }
            if ($path -eq '/notify') {
                $html += '<script>document.addEventListener("click", function () { Notification.requestPermission().then(function (a) { if (a == "granted") new Notification("Notification shown", { body: "The page was allowed to show this." }) }) })</script>'
            }
            $bytes = [Text.Encoding]::UTF8.GetBytes($html)
        }
        if ($path -eq '/slow.bin') {
            # A download that goes on: a part is sent and the rest never.
            $response.ContentLength64 = 1000000
            $response.OutputStream.Write($bytes, 0, $bytes.Length)
            $response.OutputStream.Flush()
            $held += $response
        } else {
            $response.OutputStream.Write($bytes, 0, $bytes.Length)
            $response.Close()
        }
    }
}

# ---------- the run ----------

$before = $env:ICED_BACKEND
try {
    for ($i = 0; ; $i++) {
        try { [void](Invoke-WebRequest -UseBasicParsing $page -TimeoutSec 2); break } catch {
            if ($i -ge 30) { throw "the server of the pages did not answer: $(Receive-Job $server 2>&1)" }
            Start-Sleep -Milliseconds 500
        }
    }
    foreach ($kind in $Renderer) {
        "---- the $kind renderer"
        if ($kind -eq 'graphics') {
            $env:ICED_BACKEND = 'wgpu'
            $software = @()
            $said = 'the window is drawn with wgpu'
        } else {
            Remove-Item Env:ICED_BACKEND -ErrorAction SilentlyContinue
            $software = @('--software')
            $said = 'the window is drawn by the processor'
        }
        $script:pictures = Join-Path $Out $kind
        New-Item -ItemType Directory -Force $script:pictures | Out-Null
        foreach ($case in $cases) {
            if ($Only -and $Only -notcontains $case.Name) { continue }
            $script:label = $case.Name
            $run = Join-Path $script:pictures "run-$($case.Name)"
            Remove-Item -Recurse -Force $run -ErrorAction SilentlyContinue
            New-Item -ItemType Directory -Force "$run\downloads" | Out-Null
            $arguments = $software + @(
                '--profile', "`"$run\profile`"", '--downloads-folder', "`"$run\downloads`"",
                '--size', '900x640', '--colours', 'light', '--palette', 'fjord', $case.Address)
            $script:process = Start-Process -FilePath $Shell -ArgumentList $arguments -PassThru `
                -RedirectStandardOutput "$run\out.log" -RedirectStandardError "$run\err.log"
            try {
                Use-Window 'Plain page'
                . $case.Open
                Check ([bool](Select-String -Path "$run\out.log", "$run\err.log" -SimpleMatch $said -Quiet)) "$($case.Name): $said"
            } catch {
                Check $false "$($case.Name): $_"
                try { Save-Picture (Get-Picture) "$($case.Name)-stopped" } catch {}
            } finally {
                Stop-Process -Id $script:process.Id -Force -ErrorAction SilentlyContinue
                [void]$script:process.WaitForExit(10000)
            }
        }
    }
} finally {
    if ($null -ne $before) { $env:ICED_BACKEND = $before } else { Remove-Item Env:ICED_BACKEND -ErrorAction SilentlyContinue }
    Stop-Job $server
    Remove-Job $server -Force
}

"pictures: $Out"
if ($script:failed) { throw "$($script:failed) check(s) of the menus and panels failed" }
'every menu and panel is drawn'
