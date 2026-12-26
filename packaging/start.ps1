#Requires -Version 5.1
# Development launcher. No installation, elevation or driver registration.
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'psvrp-core.exe'
$panel = Join-Path $PSScriptRoot 'psvrp-panel.exe'
if (!(Test-Path -LiteralPath $panel -PathType Leaf)) { throw 'Missing psvrp-panel.exe' }

$first = $false
$lock = [Threading.Mutex]::new($true, 'Local\PSVRP_Pro_Preview_Launcher_v1', [ref]$first)
if (!$first) {
    $lock.Dispose()
    Write-Host 'PSVRP is running. Open the panel from the notification area.'
    return
}
$core = $null
try {
    # If a separate core already owns the pipe, the panel can reuse it.
    $core = Start-Process -FilePath $exe -ArgumentList @('serve') -WindowStyle Hidden -PassThru
    $ui = Start-Process -FilePath $panel -PassThru
    $ui.WaitForExit()
    if ($ui.ExitCode) { throw "The control panel exited with code $($ui.ExitCode)." }
} finally {
    # Only the idle child created above is ours. A Lab process, or a standalone
    # core which already owned the pipe, must be left untouched.
    if ($null -ne $core) {
        if (!$core.HasExited) { $core.Kill(); $core.WaitForExit() }
        $core.Dispose()
    }
    $lock.ReleaseMutex()
    $lock.Dispose()
}
