#Requires -Version 7.4
# Windows-only integration test against the two desktop executables, run explicitly.
[CmdletBinding()]
param(
    [string]$Directory = (Join-Path $PSScriptRoot '..\..\..\dist'),
    # Explicit opt-in because this test opens a real WebView twice.
    [switch]$Window
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (!$IsWindows) { throw 'Windows required.' }

function Get-PsvrpProcesses {
    $filter = "Name='PSVRP.exe' OR Name='psvrp-core.exe' OR Name='psvrp-panel.exe'"
    Get-CimInstance -ClassName Win32_Process -Filter $filter -Property ProcessId,ParentProcessId,ExecutablePath
}

# Avoid signaling an existing instance, including one from a different folder.
$pipeBase = 'PSVRP.Pro.Core.v1'
if (@(Get-PsvrpProcesses).Count -or [IO.Directory]::GetFiles('\\.\pipe\', $pipeBase).Count) {
    Write-Warning 'SKIP lifecycle test: PSVRP, a panel, or a service already exists.'
    return
}

if (!('PsvrpLifecycle.Pipe' -as [type])) {
    Add-Type -TypeDefinition @"
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
namespace PsvrpLifecycle {
    public static class Pipe {
        [DllImport("user32.dll")]
        public static extern bool IsWindow(System.IntPtr window);
        [DllImport("user32.dll")]
        public static extern bool IsWindowVisible(System.IntPtr window);
        [DllImport("kernel32.dll", SetLastError=true)]
        public static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint pid);
    }
}
"@
}

function Assert-ProcessOwner([Diagnostics.Process]$Process, [int]$ParentId, [string]$Path) {
    if ($Process.HasExited) { throw "PID $($Process.Id) exited unexpectedly." }
    # Hold the handle through exit to retrieve the actual exit code of grandchildren.
    $null = $Process.SafeHandle
    $row = Get-CimInstance -ClassName Win32_Process -Filter "ProcessId=$($Process.Id)" -Property ExecutablePath,ParentProcessId
    if (!$row -or $row.ParentProcessId -ne $ParentId -or $row.ExecutablePath -ine $Path) {
        throw "Unverified executable path or parent for PID $($Process.Id)."
    }
}

function Start-TestProcess([string]$Path, [string]$Argument, [string]$ProfileDir) {
    $envBlock = @{ LOCALAPPDATA = $ProfileDir; APPDATA = $ProfileDir; WEBVIEW2_USER_DATA_FOLDER = (Join-Path $ProfileDir 'webview') }
    $params = @{}
    if ($Argument) { $params.ArgumentList = $Argument }
    $p = Start-Process -FilePath $Path @params -WorkingDirectory $sandbox -Environment $envBlock -WindowStyle Hidden -PassThru
    $owned.Add($p)
    return $p
}

function Wait-ManagedCore([Diagnostics.Process]$Tray) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 15) {
        if ($Tray.HasExited) { throw "Tray exited during startup with code $($Tray.ExitCode)." }
        $rows = @(Get-CimInstance -ClassName Win32_Process -Filter "ParentProcessId=$($Tray.Id) AND Name='psvrp-core.exe'")
        if ($rows.Count -gt 1) { throw 'Multiple managed cores.' }
        if ($rows.Count -eq 1) {
            $row = $rows[0]
            if ($row.ExecutablePath -ine $corePath -or $row.CommandLine -notmatch '\sserve\s+--managed\s*$') {
                throw 'Unexpected managed executable or arguments.'
            }
            $child = [Diagnostics.Process]::GetProcessById($row.ProcessId)
            Assert-ProcessOwner $child $Tray.Id $corePath
            $owned.Add($child)
            return $child
        }
        Start-Sleep -Milliseconds 80
    }
    throw 'Timed out waiting for the tray to launch its own child.'
}

function Assert-CoreReady([Diagnostics.Process]$Process, [string]$Name) {
    if ($Process.HasExited) { throw "Core exited with code $($Process.ExitCode)." }
    $pipe = [IO.Pipes.NamedPipeClientStream]::new('.', $Name, [IO.Pipes.PipeDirection]::InOut, [IO.Pipes.PipeOptions]::Asynchronous)
    try {
        $pipe.Connect(8000)
        [uint32]$ownerId = 0
        if (![PsvrpLifecycle.Pipe]::GetNamedPipeServerProcessId($pipe.SafePipeHandle, [ref]$ownerId) -or $ownerId -ne $Process.Id) {
            throw 'The status pipe is owned by another process.'
        }
        $request = [Text.Encoding]::UTF8.GetBytes('{"op":"status"}' + [char]10)
        $timeout = [TimeSpan]::FromSeconds(4)
        [void]$pipe.WriteAsync($request, 0, $request.Length).WaitAsync($timeout).GetAwaiter().GetResult()
        $reader = [IO.StreamReader]::new($pipe)
        try {
            $line = $reader.ReadLineAsync().WaitAsync($timeout).GetAwaiter().GetResult()
            $reply = ConvertFrom-Json -InputObject $line
            if ($reply.ok -ne $true -or $reply.status.phase -cne 'idle') { throw 'Expected an idle core.' }
            # This fixture deliberately omits the driver, so neither service may listen.
            if (!$reply.status.video -or $reply.status.video.scale -lt 50 -or $reply.status.video.scale -gt 400 -or $reply.status.video.scale % 5) {
                throw 'Missing or invalid video settings.'
            }
        } finally { $reader.Dispose() }
    } finally { $pipe.Dispose() }
}

function Wait-TestExit([Diagnostics.Process]$Process, [switch]$Forced) {
    if (!$Process.WaitForExit(6000)) { throw "PID $($Process.Id) did not exit." }
    if (!$Forced -and $Process.ExitCode -ne 0) {
        throw "PID $($Process.Id) returned $($Process.ExitCode) instead of a clean exit."
    }
}

function Wait-PanelWindow([Diagnostics.Process]$Process, [IntPtr]$Closed = [IntPtr]::Zero) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 10) {
        if ($Process.HasExited) { throw 'PSVRP exited unexpectedly.' }
        if ($Closed -ne [IntPtr]::Zero) {
            if (![PsvrpLifecycle.Pipe]::IsWindow($Closed)) { return }
        } else {
            # Process.MainWindowHandle can retain the handle of a destroyed
            # window. Resolve it again from the live owner before accepting it.
            $current = [Diagnostics.Process]::GetProcessById($Process.Id)
            try {
                $h = $current.MainWindowHandle
                if ([PsvrpLifecycle.Pipe]::IsWindowVisible($h) -and $current.MainWindowTitle -eq 'PICO SteamVR Pro') {
                    return $h
                }
            } finally { $current.Dispose() }
        }
        Start-Sleep -Milliseconds 100
    }
    throw "Timed out waiting for panel window transition (previous HWND $Closed)."
}

function Assert-TestProcesses([int[]]$Expected) {
    $seen = @(Get-PsvrpProcesses)
    if ($seen.Count -ne $Expected.Count -or @($seen | Where-Object { $_.ProcessId -notin $Expected }).Count) {
        throw 'Unexpected process set. Aborting before further singleton commands.'
    }
}

$owned = [Collections.Generic.List[Diagnostics.Process]]::new()
$tempRoot = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath([IO.Path]::GetTempPath()))
$sandbox = [IO.Directory]::CreateTempSubdirectory('psvrp-lifecycle-').FullName
$trayPath = Join-Path $sandbox 'PSVRP.exe'
$corePath = Join-Path $sandbox 'psvrp-core.exe'
try {
    foreach ($file in 'PSVRP.exe','psvrp-core.exe') {
        Copy-Item -LiteralPath (Join-Path $Directory $file) -Destination $sandbox
    }
    $profileDir = [IO.Directory]::CreateDirectory((Join-Path $sandbox 'managed')).FullName
    $independentDir = [IO.Directory]::CreateDirectory((Join-Path $sandbox 'standalone')).FullName
    Assert-TestProcesses @()
    Wait-TestExit (Start-TestProcess $trayPath '--quit' $profileDir)
    Assert-TestProcesses @()
    $standalone = Start-TestProcess $corePath 'serve' $independentDir
    Assert-ProcessOwner $standalone $PID $corePath
    Assert-CoreReady $standalone $pipeBase
    foreach ($forced in $false, $true) {
        Assert-TestProcesses @($standalone.Id)
        $showWindow = $Window -and !$forced
        $firstArgs = if ($showWindow) { '' } else { '--tray' }
        $tray = Start-TestProcess $trayPath $firstArgs $profileDir
        Assert-ProcessOwner $tray $PID $trayPath
        $child = Wait-ManagedCore $tray
        $privatePipe = "$pipeBase.$($child.Id)"
        Assert-CoreReady $child $privatePipe
        $expected = @($standalone.Id, $tray.Id, $child.Id)
        Assert-TestProcesses $expected

        if ($forced) {
            # Kill only the parent. A leaked job handle must fail the test.
            Assert-ProcessOwner $tray $PID $trayPath
            $tray.Kill()
        } else {
            Wait-TestExit (Start-TestProcess $trayPath '--tray' $profileDir)
            Assert-TestProcesses $expected
            Assert-ProcessOwner $child $tray.Id $corePath
            Assert-CoreReady $child $privatePipe
            Assert-ProcessOwner $tray $PID $trayPath
            Assert-TestProcesses $expected
            if ($showWindow) {
                $firstWindow = Wait-PanelWindow $tray
                Assert-ProcessOwner $tray $PID $trayPath
                if (!$tray.CloseMainWindow()) { throw 'Could not close the panel window.' }
                Wait-PanelWindow $tray $firstWindow
                Assert-TestProcesses $expected
                Assert-CoreReady $child $privatePipe
                Wait-TestExit (Start-TestProcess $trayPath '' $profileDir)
                $secondWindow = Wait-PanelWindow $tray
                Assert-TestProcesses $expected
                Assert-CoreReady $child $privatePipe
                Write-Host "Window $firstWindow closed, reopened $secondWindow. Core PID $($child.Id) preserved."
            }
            Wait-TestExit (Start-TestProcess $trayPath '--quit' $profileDir)
        }
        Wait-TestExit $tray -Forced:$forced
        Wait-TestExit $child -Forced:$forced
        Assert-TestProcesses @($standalone.Id)
        Assert-CoreReady $standalone $pipeBase
        Write-Host "Lifecycle OK: forced=$forced tray=$($tray.ExitCode) core=$($child.ExitCode), standalone healthy"
    }
} finally {
    # Only handles returned by Start-Process and the verified managed child.
    foreach ($p in $owned) {
        if (!$p.HasExited) {
            try { $p.Kill() } catch { if (!$p.HasExited) { throw } }
            Wait-TestExit $p -Forced
        }
        $p.Dispose()
    }
    $resolved = Get-Item -LiteralPath $sandbox -Force
    if ($resolved.FullName -ine $sandbox -or $resolved.Parent.FullName -ine $tempRoot -or
        !$resolved.Name.StartsWith('psvrp-lifecycle-') -or ($resolved.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Unexpected test directory. Refusing recursive cleanup.'
    }
    if (Get-PsvrpProcesses | Where-Object { $_.ExecutablePath -in @($trayPath, $corePath) }) {
        throw 'A test process remains. Refusing to delete its directory.'
    }
    Remove-Item -LiteralPath $resolved.FullName -Recurse -Force
}
