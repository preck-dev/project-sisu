# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Keeps the call stacks of all threads of a preck-shell that hangs, or of a unit test that stands
# still, as text, on a Windows runner (issues #701 and #879, docs/checks.md). Nothing of this is part of the program: the Windows debugger,
# cdb, reads the process from outside and leaves it as it was (`-pv`). No memory image is made.
#
#   hang_stacks.ps1 -ProcessId 123 -Folder out          the stacks of one process, now
#   hang_stacks.ps1 -Watch -Folder out [-After 150]     those of each preck-shell that has run for
#                                                       After seconds, once each, until the job ends
#   hang_stacks.ps1 -Watch -Tests target\debug\deps -Folder out -After 35 [-KeepFrom 45]
#                                                       those of each test program in the folder
#                                                       Tests that has run for After seconds, and of
#                                                       the processes it started, at once. They are
#                                                       kept only if it then ran for KeepFrom seconds
#                                                       (nextest ends it after 60 on Windows). The watcher ends
#                                                       when the file out\stop appears.
#
# The program ends itself after 180 seconds where it has a time limit (preck/shell/src/limit.rs),
# so After must be less than that.

param(
    [int]$ProcessId = 0,
    [switch]$Watch,
    [int]$After = 150,
    [string]$Tests = '',
    [int]$KeepFrom = 18,
    # Only the symbols beside the program: those of Windows would take too long to fetch.
    [switch]$LocalSymbols,
    [Parameter(Mandatory)][string]$Folder
)

$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Folder | Out-Null

function Save-Stacks([int]$Id, [string]$Suffix) {
    $file = Join-Path $Folder "stacks-$Id$Suffix.txt"
    $debugger = "${env:ProgramFiles(x86)}\Windows Kits\10\Debuggers\x64\cdb.exe"
    # Which other runs of the programs are alive at this moment.
    Get-Process preck-shell, preck-headless, servoshell -ErrorAction SilentlyContinue |
        Format-Table Id, ProcessName, StartTime, CPU -AutoSize | Out-String | Set-Content $file
    if (-not (Test-Path $debugger)) {
        Add-Content $file "no stacks: $debugger is not on this machine"
        return
    }
    # The program's own symbols are beside it; those of Windows come from Microsoft's server.
    $program = Split-Path (Get-Process -Id $Id).Path
    $symbols = $program
    if (-not $LocalSymbols) {
        $symbols += ";srv*$(Join-Path $Folder 'symbols')*https://msdl.microsoft.com/download/symbols"
    }
    & $debugger -pv -p $Id -y $symbols -c '~*kn 100; qd' 2>&1 | Add-Content $file
}

# A test that has run long is read together with the processes it started (a content process is the
# same program). Each is read by a process of its own, all at once, because nextest does not wait.
# A test that then ends by itself was only slow, and its stacks are deleted.
function Watch-Tests {
    $below = $Tests.TrimEnd('\') + '\'
    $log = Join-Path $Folder 'watching.log'
    Set-Content $log "watching for a test in $below that runs for more than $After s"
    # For each such test, by process id and start: how long it was seen to run, and its readers.
    $read = @{}
    $done = $false
    while (-not $done) {
        # One more look after the file appears, so that the last test is judged.
        $done = Test-Path (Join-Path $Folder 'stop')
        try {
            $alive = @{}
            foreach ($process in Get-CimInstance Win32_Process) {
                if ($process.ExecutablePath -and $process.ExecutablePath.StartsWith($below, 'OrdinalIgnoreCase')) {
                    $alive["$($process.ProcessId) $($process.CreationDate.Ticks)"] = $process
                }
            }
            $ids = @($alive.Values | ForEach-Object ProcessId)
            foreach ($key in @($alive.Keys)) {
                $test = $alive[$key]
                # A content process is read with the test that started it.
                if ($ids -contains $test.ParentProcessId) { continue }
                $age = ((Get-Date) - $test.CreationDate).TotalSeconds
                if ($read[$key]) {
                    $read[$key].Age = $age
                } elseif ($age -ge $After) {
                    $group = @($test)
                    for ($i = 0; $i -lt $group.Count; $i++) {
                        $group += @($alive.Values | Where-Object ParentProcessId -EQ $group[$i].ProcessId)
                    }
                    $readers = foreach ($process in $group) {
                        Add-Content $log "read after $([int]$age) s: process $($process.ProcessId), started by $($process.ParentProcessId): $($process.CommandLine)"
                        $arguments = '-NoProfile', '-File', "`"$PSCommandPath`"", '-ProcessId', $process.ProcessId, '-LocalSymbols', '-Folder', "`"$Folder`""
                        @{ Id = $process.ProcessId; Process = Start-Process pwsh -PassThru -WindowStyle Hidden -ArgumentList $arguments }
                    }
                    $read[$key] = @{ Age = $age; Readers = @($readers); Judged = $false }
                }
            }
            foreach ($key in @($read.Keys)) {
                $entry = $read[$key]
                if ($entry.Judged) { continue }
                # Not waited for while tests run: the other tests must be looked at meanwhile.
                $reading = @($entry.Readers | Where-Object { -not $_.Process.HasExited })
                if (-not $done -and ($alive[$key] -or $reading)) { continue }
                foreach ($reader in $reading) {
                    Wait-Process -InputObject $reader.Process -Timeout 60 -ErrorAction SilentlyContinue
                }
                $entry.Judged = $true
                $id = $key.Split(' ')[0]
                if ($entry.Age -ge $KeepFrom) {
                    Add-Content $log "kept: test process $id ran for $([int]$entry.Age) s or more"
                } else {
                    Add-Content $log "not kept: test process $id ended after about $([int]$entry.Age) s"
                    foreach ($reader in $entry.Readers) {
                        Remove-Item (Join-Path $Folder "stacks-$($reader.Id).txt") -ErrorAction SilentlyContinue
                    }
                }
            }
        } catch {
            # A process ended while it was looked at.
            Add-Content $log "$_"
        }
        if (-not $done) { Start-Sleep -Seconds 1 }
    }
}

if (-not $Watch) {
    Save-Stacks $ProcessId
    return
}

if ($Tests) {
    Watch-Tests
    return
}

$seen = @{}
Set-Content (Join-Path $Folder 'watching.log') "watching for a preck-shell that runs for more than $After s"
while ($true) {
    foreach ($process in @(Get-Process preck-shell -ErrorAction SilentlyContinue)) {
        try {
            $key = "$($process.Id) $($process.StartTime.Ticks)"
            if (-not $seen[$key] -and ((Get-Date) - $process.StartTime).TotalSeconds -ge $After) {
                $seen[$key] = $true
                # A name of its own: a direct call for the same process may still be writing.
                Save-Stacks $process.Id -Suffix '-watch'
            }
        } catch {
            # It ended while it was looked at.
            Add-Content (Join-Path $Folder 'watching.log') "$_"
        }
    }
    Start-Sleep -Seconds 2
}
