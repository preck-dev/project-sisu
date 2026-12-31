# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# What the screen itself shows of an animation or of scrolling: every picture that Windows puts on
# the screen, taken with DXGI's desktop duplication. A program's own count says how often it took a
# picture, not whether a person saw a new one. See README.md.
#
# usage: read-screen.ps1 -Program <preck-shell.exe> -Page <page.html> [-Label name] [-Seconds 6] [-Scroll] [-Assistive]

param(
    [Parameter(Mandatory = $true)][string]$Program,
    [Parameter(Mandatory = $true)][string]$Page,
    [string]$Label = 'run',
    [int]$Seconds = 6,
    [int]$SettleSeconds = 9,
    # Pixels from the window's top to the row that is read, at 100 % scaling.
    [int]$PageRow = 100,
    # Turn the wheel over the page while the screen is read.
    [switch]$Scroll,
    # Read the window with UI Automation before the screen is read, as a screen reader does.
    [switch]$Assistive
)

$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

public static class Screen {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, int x, int y, int data, IntPtr extra);

    /// A notch of the wheel each 100 ms for `seconds`, down for 3 s and then up for 3 s.
    public static void Wheel(double seconds) {
        var turning = new System.Threading.Thread(() => {
            var clock = Stopwatch.StartNew();
            while (clock.Elapsed.TotalSeconds < seconds) {
                mouse_event(0x800, 0, 0, (int)(clock.Elapsed.TotalSeconds / 3) % 2 == 0 ? -120 : 120, IntPtr.Zero);
                System.Threading.Thread.Sleep(100);
            }
        });
        turning.IsBackground = true;
        turning.Start();
    }
    delegate bool Each(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] static extern bool EnumWindows(Each f, IntPtr p);

    /// The first visible window of the process with a title that is not its console.
    public static IntPtr WindowOf(int process) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, p) => {
            uint id; GetWindowThreadProcessId(h, out id);
            var title = new StringBuilder(400); GetWindowText(h, title, 400);
            var kind = new StringBuilder(200); GetClassName(h, kind, 200);
            if (IsWindowVisible(h) && id == process && title.Length > 0 && kind.ToString().IndexOf("Console") < 0) found = h;
            return found == IntPtr.Zero;
        }, IntPtr.Zero);
        return found;
    }

    [DllImport("dxgi.dll")] static extern int CreateDXGIFactory1(ref Guid id, out IntPtr factory);
    [DllImport("d3d11.dll")] static extern int D3D11CreateDevice(IntPtr adapter, int type, IntPtr software, uint flags,
        IntPtr levels, uint count, uint sdk, out IntPtr device, IntPtr level, out IntPtr context);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct OutputDesc {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Name;
        public Rect Where; public int Attached, Rotation; public IntPtr Monitor;
    }
    [StructLayout(LayoutKind.Sequential)] struct FrameInfo {
        public long Presented, Mouse; public uint Accumulated; public int Coalesced, Protected, X, Y, Visible;
        public uint Metadata, Shape;
    }
    // DXGI_OUTDUPL_DESC: the screen's mode, with its rate as a fraction.
    [StructLayout(LayoutKind.Sequential)] struct OutDuplDesc {
        public uint Width, Height, Numerator, Denominator, Format, Ordering, Scaling, Rotation;
        public int InSystemMemory;
    }
    [StructLayout(LayoutKind.Sequential)] struct TextureDesc {
        public uint Width, Height, Mips, Array, Format, Count, Quality, Usage, Bind, Cpu, Misc;
    }
    [StructLayout(LayoutKind.Sequential)] struct Box { public uint Left, Top, Front, Right, Bottom, Back; }
    [StructLayout(LayoutKind.Sequential)] struct Mapped { public IntPtr Data; public uint RowPitch, DepthPitch; }

    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int Query(IntPtr self, ref Guid id, out IntPtr o);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int Nth(IntPtr self, uint n, out IntPtr o);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int Describe(IntPtr self, out OutputDesc d);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int Duplicate(IntPtr self, IntPtr device, out IntPtr o);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate void DescribeCopies(IntPtr self, out OutDuplDesc d);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int Acquire(IntPtr self, uint ms, out FrameInfo info, out IntPtr resource);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int Release0(IntPtr self);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int MakeTexture(IntPtr self, ref TextureDesc d, IntPtr data, out IntPtr o);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate void CopyPart(IntPtr self, IntPtr to, uint toSub,
        uint x, uint y, uint z, IntPtr from, uint fromSub, ref Box box);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int Map(IntPtr self, IntPtr what, uint sub, int type, uint flags, out Mapped m);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate void Unmap(IntPtr self, IntPtr what, uint sub);

    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate void Flush(IntPtr self);

    static T Method<T>(IntPtr o, int slot) {
        IntPtr entry = Marshal.ReadIntPtr(Marshal.ReadIntPtr(o), slot * IntPtr.Size);
        return (T)(object)Marshal.GetDelegateForFunctionPointer(entry, typeof(T));
    }
    static void Check(int result, string what) {
        if (result < 0) throw new Exception(what + " failed: 0x" + result.ToString("X8"));
    }

    /// Reads the row of `width` pixels at (left, row) of the screen for `seconds`, once for each
    /// picture that the screen gets. With `blue`, a sample is where the first blue pixel is (-1:
    /// none); without, it is the brightness of the pixel in the middle. With more than one of
    /// `rows`, the rows from `row` down are read and a sample counts the changes: it goes up by one
    /// with each picture in which anything there differs from the picture before. Each entry:
    /// "ms:sample", the time from the start of the reading. `hz` is the screen's rate and `read`
    /// the milliseconds for which it was read.
    public static string Read(int left, int row, int width, int rows, bool blue, double seconds, out int missed,
        out double hz, out double read) {
        missed = 0;
        Guid factoryId = new Guid("770aae78-f26f-4dba-a829-253c83d1b387");
        IntPtr factory; Check(CreateDXGIFactory1(ref factoryId, out factory), "CreateDXGIFactory1");
        IntPtr adapter = IntPtr.Zero, output = IntPtr.Zero;
        var desc = new OutputDesc();
        for (uint a = 0; output == IntPtr.Zero; a++) {
            Check(Method<Nth>(factory, 12)(factory, a, out adapter), "no screen holds the row");
            for (uint n = 0; ; n++) {
                IntPtr o; if (Method<Nth>(adapter, 7)(adapter, n, out o) < 0) break;
                Check(Method<Describe>(o, 7)(o, out desc), "GetDesc");
                if (left >= desc.Where.L && left + width <= desc.Where.R && row >= desc.Where.T && row + rows <= desc.Where.B) { output = o; break; }
            }
        }
        IntPtr device, context;
        Check(D3D11CreateDevice(adapter, 0, IntPtr.Zero, 0, IntPtr.Zero, 0, 7, out device, IntPtr.Zero, out context), "D3D11CreateDevice");
        Guid outputId = new Guid("00cddea8-939b-4b83-a340-a685226666cc");
        IntPtr output1; Check(Method<Query>(output, 0)(output, ref outputId, out output1), "IDXGIOutput1");
        IntPtr copies; Check(Method<Duplicate>(output1, 22)(output1, device, out copies), "DuplicateOutput");
        OutDuplDesc mode; Method<DescribeCopies>(copies, 7)(copies, out mode);
        if (mode.Denominator == 0 || mode.Numerator == 0) throw new Exception("the screen says no rate");
        hz = (double)mode.Numerator / mode.Denominator;
        var shape = new TextureDesc { Width = (uint)width, Height = (uint)rows, Mips = 1, Array = 1, Format = 87, Count = 1, Usage = 3, Cpu = 0x20000 };
        // Several textures in turns: reading one back waits for the card, which can be longer than
        // a picture of the screen, so a picture is read only when the next ones are on their way.
        // Sixteen: a read-back of 28 ms is five pictures of a 180 Hz screen, and four textures
        // then take at most 144 of its 180 pictures a second.
        const int Turns = 16;
        var staging = new IntPtr[Turns];
        var when = new long[Turns];
        var passed = new int[Turns];
        for (int i = 0; i < Turns; i++)
            Check(Method<MakeTexture>(device, 5)(device, ref shape, IntPtr.Zero, out staging[i]), "CreateTexture2D");
        int first = 0, waiting = 0;
        var box = new Box {
            Left = (uint)(left - desc.Where.L), Top = (uint)(row - desc.Where.T), Front = 0,
            Right = (uint)(left - desc.Where.L + width), Bottom = (uint)(row - desc.Where.T + rows), Back = 1 };
        Guid textureId = new Guid("6f15aaf2-d208-4e89-9ab4-489535d34f9c");
        var acquire = Method<Acquire>(copies, 8);
        var done = Method<Release0>(copies, 14);
        var copy = Method<CopyPart>(context, 46);
        var map = Method<Map>(context, 14);
        var unmap = Method<Unmap>(context, 15);
        var flush = Method<Flush>(context, 111);
        var bytes = new byte[width * 4 * rows];
        var before = new byte[bytes.Length];
        int changes = 0;
        var samples = new List<string>();
        // Counted here: a lambda cannot write the `out` argument.
        int lost = 0;
        // The reading starts half a second from now: the first pictures that the reader gets come late
        // by its own doing. The last one of them stands for what was on the screen at the start.
        long start = Stopwatch.GetTimestamp() + Stopwatch.Frequency / 2;
        long end = start + (long)(seconds * Stopwatch.Frequency);
        // Takes the oldest picture that was copied and not yet read; with `now` false only if the
        // card is done with it.
        Func<bool, bool> take = now => {
            if (waiting == 0) return false;
            Mapped m;
            // 0x100000: D3D11_MAP_FLAG_DO_NOT_WAIT.
            int mapped = map(context, staging[first], 0, 1, now ? 0u : 0x100000u, out m);
            if (mapped == unchecked((int)0x887A000A)) return false; // still drawing
            Check(mapped, "Map");
            for (int line = 0; line < rows; line++)
                Marshal.Copy(new IntPtr(m.Data.ToInt64() + (long)line * m.RowPitch), bytes, line * width * 4, width * 4);
            unmap(context, staging[first], 0);
            int value = -1;
            if (rows > 1) {
                for (int i = 0; i < bytes.Length; i++)
                    if (bytes[i] != before[i]) { changes++; break; }
                bytes.CopyTo(before, 0);
                value = changes;
            } else if (blue) {
                for (int i = 0; i < bytes.Length; i += 4)
                    if (bytes[i] > 200 && bytes[i + 2] < 60) { value = i / 4; break; }
            } else {
                int middle = width / 2 * 4;
                value = bytes[middle] + bytes[middle + 1] + bytes[middle + 2];
            }
            double at = (when[first] - start) * 1000.0 / Stopwatch.Frequency;
            if (at < 0) { samples.Clear(); at = 0; }
            else if (samples.Count > 0) lost += passed[first];
            samples.Add(at.ToString("F1", System.Globalization.CultureInfo.InvariantCulture) + ":" + value);
            first = (first + 1) % Turns;
            waiting--;
            return true;
        };
        while (Stopwatch.GetTimestamp() < end) {
            while (take(false)) { }
            FrameInfo info; IntPtr resource;
            // A short wait while something is still to be read.
            int result = acquire(copies, waiting > 0 ? 1u : 100u, out info, out resource);
            if (result == unchecked((int)0x887A0027)) continue; // nothing new within the wait
            Check(result, "AcquireNextFrame");
            // A time of zero: only the pointer moved.
            if (info.Presented != 0) {
                if (waiting == Turns) take(true);
                int free = (first + waiting) % Turns;
                IntPtr texture; Check(Method<Query>(resource, 0)(resource, ref textureId, out texture), "ID3D11Texture2D");
                copy(context, staging[free], 0, 0, 0, 0, texture, 0, ref box);
                Marshal.Release(texture);
                flush(context);
                when[free] = info.Presented;
                passed[free] = (int)info.Accumulated - 1;
                waiting++;
            }
            Marshal.Release(resource);
            Check(done(copies), "ReleaseFrame");
        }
        while (take(true)) { }
        missed = lost;
        read = (Stopwatch.GetTimestamp() - start) * 1000.0 / Stopwatch.Frequency;
        return string.Join(" ", samples.ToArray());
    }
}
'@
[void][Screen]::SetProcessDPIAware()

$here = (Get-Location).Path
$profileDir = Join-Path $here "prof-$Label"
if (Test-Path $profileDir) { Remove-Item -Recurse -Force $profileDir }
# Pipes, not files: a write of the program to a file can stall for long and be measured with it.
$start = New-Object System.Diagnostics.ProcessStartInfo
$start.FileName = $Program
$start.UseShellExecute = $false
$start.RedirectStandardOutput = $true
$start.RedirectStandardError = $true
$start.Arguments = '--stats --profile "' + $profileDir + '" "' + ([Uri](Resolve-Path $Page).Path).AbsoluteUri + '"'
$p = [System.Diagnostics.Process]::Start($start)
$output = $p.StandardOutput.ReadToEndAsync()
$errors = $p.StandardError.ReadToEndAsync()
$null = $p.Handle
try {
    $until = (Get-Date).AddSeconds(5)
    do { Start-Sleep -Milliseconds 100; $h = [Screen]::WindowOf($p.Id) } while ($h -eq [IntPtr]::Zero -and (Get-Date) -lt $until)
    if ($h -eq [IntPtr]::Zero) { throw 'the program opened no window' }
    [void][Screen]::SetWindowPos($h, [IntPtr](-1), 100, 50, 1100, 850, 0x40)
    [void][Screen]::SetForegroundWindow($h)
    [void][Screen]::SetCursorPos(1900, 500)
    Start-Sleep $SettleSeconds
    $r = New-Object Screen+Rect; [void][Screen]::GetWindowRect($h, [ref]$r)
    # A row of the first box, from the window's top. Not asked of UI Automation: a program that
    # an assistive tool reads keeps an accessibility tree, which is another thing to measure.
    $y = $r.T + $PageRow
    if ($Assistive) {
        Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
        $all = [System.Windows.Automation.Condition]::TrueCondition
        [void][System.Windows.Automation.AutomationElement]::FromHandle($h).FindFirst('Descendants', $all)
        Start-Sleep 2
    }
    $missed = 0
    $hz = 0.0
    $read = 0.0
    if ($Scroll) {
        [void][Screen]::SetCursorPos($r.L + 500, $r.T + 400)
        Start-Sleep 1
        # A second move: without one the window sometimes did not know where the pointer was,
        # and the wheel then did not reach the page. A run whose page stood still does not count.
        [void][Screen]::SetCursorPos($r.L + 520, $r.T + 420)
        Start-Sleep -Milliseconds 200
        [void][Screen]::SetCursorPos($r.L + 500, $r.T + 400)
        Start-Sleep -Milliseconds 200
        [Screen]::Wheel($Seconds + 1)
        Start-Sleep -Milliseconds 500
    }
    # A fading box stands still at the left, a moving one goes to the right. Of a page that
    # scrolls or changes one box, any change counts.
    $name = Split-Path $Page -Leaf
    if ($Scroll -or $name -like 'onebox*') {
        $seen = [Screen]::Read($r.L + 10, $y, 760, 40, $false, $Seconds, [ref]$missed, [ref]$hz, [ref]$read)
    } elseif ($name -like 'fading*') {
        $seen = [Screen]::Read($r.L + 20, $y, 9, 1, $false, $Seconds, [ref]$missed, [ref]$hz, [ref]$read)
    } else {
        $seen = [Screen]::Read($r.L, $y, 760, 1, $true, $Seconds, [ref]$missed, [ref]$hz, [ref]$read)
    }
    # A dot in the figures, whatever the system's language is.
    [string]::Format([Globalization.CultureInfo]::InvariantCulture,
        '{0} y={1} missed={2} hz={3:0.###} read={4:F1} SEEN {5}', $Label, $y, $missed, $hz, $read, $seen)
} finally {
    [void]$p.CloseMainWindow()
    if (-not $p.WaitForExit(15000)) { "$Label : DID NOT CLOSE"; $p.Kill() }
}
# A child of the program that is left can hold the pipes open: do not wait for it for ever.
$errorText = if ($errors.Wait(5000)) { $errors.Result } else { '' }
if (-not $Assistive -and $errorText.Contains('an assistive tool asked')) {
    "$Label WARNING: an assistive tool read the window; these figures were taken with its accessibility tree"
}
$outputText = if ($output.Wait(5000)) { $output.Result } else { "$Label : the program's output was not closed" }
$outputText -split "`r?`n" | Where-Object { $_ -match 'pictures of the page' } | ForEach-Object { "$Label $_" }
