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
        private delegate bool WindowCallback(System.IntPtr hwnd, System.IntPtr data);
        [DllImport("user32.dll")]
        private static extern bool EnumWindows(WindowCallback callback, System.IntPtr data);
        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(System.IntPtr hwnd, out uint pid);
        [DllImport("user32.dll", CharSet=CharSet.Unicode)]
        private static extern int GetWindowText(System.IntPtr hwnd, System.Text.StringBuilder text, int count);
        // The single-instance plugin also owns a WS_VISIBLE message window.
        // Only the actual panel counts as a visible or reopened WebView.
        public static System.IntPtr Panel(uint pid) {
            System.IntPtr result = System.IntPtr.Zero;
            EnumWindows((hwnd, data) => {
                uint owner;
                GetWindowThreadProcessId(hwnd, out owner);
                if (owner != pid || !IsWindowVisible(hwnd)) return true;
                var text = new System.Text.StringBuilder(128);
                GetWindowText(hwnd, text, text.Capacity);
                if (text.ToString() != "PICO SteamVR Pro") return true;
                result = hwnd;
                return false;
            }, System.IntPtr.Zero);
            return result;
        }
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

function Wait-ManagedCore([Diagnostics.Process]$Tray, [string]$ProfileDir) {
    $state = [regex]::Escape((Join-Path $ProfileDir 'PSVRP-Pro'))
    $arguments = '\sserve\s+--managed\s+--state-dir\s+"?' + $state + '"?\s*$'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 15) {
        if ($Tray.HasExited) { throw "Tray exited during startup with code $($Tray.ExitCode)." }
        $rows = @(Get-CimInstance -ClassName Win32_Process -Filter "ParentProcessId=$($Tray.Id) AND Name='psvrp-core.exe'")
        if ($rows.Count -gt 1) { throw 'Multiple managed cores.' }
        if ($rows.Count -eq 1) {
            $row = $rows[0]
            if ($row.ExecutablePath -ine $corePath -or $row.CommandLine -notmatch $arguments) {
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
            $h = [PsvrpLifecycle.Pipe]::Panel($Process.Id)
            if ($h -ne [IntPtr]::Zero) { return $h }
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

function Assert-TrayOnly([Diagnostics.Process]$Tray) {
    Assert-ProcessOwner $Tray $PID $trayPath
    # A reattached tray has no new child to wait for. Wait for the GUI
    # message loop before sending another singleton command.
    if (!$Tray.WaitForInputIdle(10000)) { throw 'Tray did not reach its message loop.' }
    $Tray.Refresh()
    if ($Tray.HasExited -or [PsvrpLifecycle.Pipe]::Panel($Tray.Id) -ne [IntPtr]::Zero) {
        throw "Expected PID $($Tray.Id) to stay in the tray without a visible panel."
    }
}

function Assert-RetainedCore([Diagnostics.Process]$Child, [int]$OriginalParent, [Diagnostics.Process]$Tray) {
    $expected = @($standalone.Id, $Child.Id)
    if ($Tray) {
        Assert-TrayOnly $Tray
        $expected += $Tray.Id
    }
    Assert-TestProcesses $expected
    # Windows keeps the creating PID even after the original tray exits.
    # Check the held process handle and the actual pipe owner across reattach.
    Assert-ProcessOwner $Child $OriginalParent $corePath
    Assert-CoreReady $Child "$pipeBase.$($Child.Id)"
    Assert-CoreReady $standalone $pipeBase
    Assert-TestProcesses $expected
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
    $diagnosticDir = [IO.Directory]::CreateDirectory((Join-Path $sandbox 'standalone')).FullName
    Assert-TestProcesses @()
    Wait-TestExit (Start-TestProcess $trayPath '--quit' $profileDir)
    Assert-TestProcesses @()
    $standalone = Start-TestProcess $corePath 'serve' $diagnosticDir
    Assert-ProcessOwner $standalone $PID $corePath
    Assert-CoreReady $standalone $pipeBase
    foreach ($forced in $false, $true) {
        Assert-TestProcesses @($standalone.Id)
        $showWindow = $Window -and !$forced
        $firstArgs = if ($showWindow) { '' } else { '--tray' }
        $tray = Start-TestProcess $trayPath $firstArgs $profileDir
        Assert-ProcessOwner $tray $PID $trayPath
        $child = Wait-ManagedCore $tray $profileDir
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

    # Only the isolated panel profile opts in. Keep its session metadata
    # across restarts and never share settings with the diagnostic service.
    $independentDir = Join-Path $sandbox 'independent'
    $settingsDir = [IO.Directory]::CreateDirectory((Join-Path $independentDir 'PSVRP-Pro')).FullName
    Set-Content -LiteralPath (Join-Path $settingsDir 'panel-v1.json') -Value '{"independent":true}' -Encoding utf8NoBOM -NoNewline
    Assert-TestProcesses @($standalone.Id)
    Wait-TestExit (Start-TestProcess $trayPath '--panel-only-quit' $independentDir)
    Assert-TestProcesses @($standalone.Id)
    Assert-CoreReady $standalone $pipeBase

    foreach ($forced in $false, $true) {
        Assert-TestProcesses @($standalone.Id)
        $tray = Start-TestProcess $trayPath '--tray' $independentDir
        Assert-ProcessOwner $tray $PID $trayPath
        $originalParent = $tray.Id
        $child = Wait-ManagedCore $tray $independentDir
        Assert-RetainedCore $child $originalParent $tray
        if ($forced) {
            Assert-ProcessOwner $tray $PID $trayPath
            $tray.Kill()
        } else {
            Wait-TestExit (Start-TestProcess $trayPath '--panel-only-quit' $independentDir)
        }
        Wait-TestExit $tray -Forced:$forced
        Assert-RetainedCore $child $originalParent

        $reopened = Start-TestProcess $trayPath '--tray' $independentDir
        Assert-RetainedCore $child $originalParent $reopened
        Wait-TestExit (Start-TestProcess $trayPath '--tray' $independentDir)
        Assert-RetainedCore $child $originalParent $reopened
        if ($forced) {
            # Test full shutdown when there is no longer a singleton tray.
            Wait-TestExit (Start-TestProcess $trayPath '--panel-only-quit' $independentDir)
            Wait-TestExit $reopened
            Assert-RetainedCore $child $originalParent
        }
        Wait-TestExit (Start-TestProcess $trayPath '--quit' $independentDir)
        if (!$forced) { Wait-TestExit $reopened }
        Wait-TestExit $child
        Assert-TestProcesses @($standalone.Id)
        Assert-CoreReady $standalone $pipeBase
        Write-Host "Independent lifecycle OK: forced=$forced original core=$($child.Id), quit without tray=$forced, standalone healthy"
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
