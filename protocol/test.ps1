#Requires -Version 7.3
[CmdletBinding()]
param([switch]$Offline)
$ErrorActionPreference='Stop'
$project=Split-Path -Parent $PSScriptRoot
function Start-LocalProbe([string]$File,[string[]]$Arguments) {
    $config = [Diagnostics.ProcessStartInfo]::new($File)
    $config.WorkingDirectory = $project
    $config.CreateNoWindow = $true
    $config.UseShellExecute = $false
    $config.RedirectStandardOutput = $true
    foreach ($arg in $Arguments) { $config.ArgumentList.Add($arg) }
    $child = [Diagnostics.Process]::Start($config)
    try {
        $line = $child.StandardOutput.ReadLineAsync().WaitAsync([TimeSpan]::FromSeconds(15)).GetAwaiter().GetResult()
        if ($line -notmatch '^LISTEN 127\.0\.0\.1:(\d+)$') { throw "Probe unavailable. $line" }
        return [pscustomobject]@{ Process=$child; Port=[int]$Matches[1] }
    } catch {
        if (!$child.HasExited) { $child.Kill($true); $child.WaitForExit() }
        $child.Dispose()
        throw
    }
}
function Test-HeadsetProtocol {
    $video = $sound = $null
    try {
        $video = Start-LocalProbe "$project\target\debug\psvrp-core.exe" @(
            'probe','--port','0','--native',"$project\target\native\Release\pvr1-probe.exe")
        $sound = Start-LocalProbe "$project\target\debug\examples\check_psa1.exe" @('0')
        & "$project\android\build.ps1" -Offline:$Offline -ProbeOnly -ProbePort $video.Port -AudioProbePort $sound.Port
        foreach ($probe in $video,$sound) {
            $child = $probe.Process
            if (!$child.WaitForExit(10000)) { throw 'Timed out waiting for the JVM protocol tests.' }
            Write-Host $child.StandardOutput.ReadToEnd()
            if ($child.ExitCode -ne 0) { throw "Probe exited with $($child.ExitCode)" }
        }
    } finally {
        foreach ($probe in $video,$sound) {
            if ($null -ne $probe) {
                $child = $probe.Process
                if (!$child.HasExited) { $child.Kill($true); $child.WaitForExit() }
                $child.Dispose()
            }
        }
    }
}


Test-HeadsetProtocol
