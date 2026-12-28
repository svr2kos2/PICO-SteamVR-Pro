#Requires -Version 7.3
# Compile only. The caller starts the desired SteamVR session separately.
[CmdletBinding()]
param([switch]$ActionsOnly)
$ErrorActionPreference='Stop'
$sdk=Join-Path $PSScriptRoot '..\..\target\native\scene-sdk'
$out=Join-Path $PSScriptRoot 'target'
foreach ($file in 'openvr.h','openvr_api.lib','openvr_api.dll','LICENSE') {
    if (!(Test-Path -LiteralPath "$sdk\$file" -PathType Leaf)) {
        throw "Missing $sdk\$file. Run native\build-scene.ps1 to populate the SDK cache."
    }
}
$vswhere=Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs=& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'Install Visual Studio C++ x64 and the Windows SDK' }
Import-Module (Join-Path $vs 'Common7\Tools\Microsoft.VisualStudio.DevShell.dll')
Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64' | Out-Null
[IO.Directory]::CreateDirectory($out) | Out-Null
$flags=@('/nologo','/std:c++20','/utf-8','/EHsc','/W4','/O2','/MT','/permissive-',"/external:I$sdk",'/external:W0')
if (!$ActionsOnly) {
    & cl.exe @flags /Fo"$out\probe.obj" /Fe"$out\lighthouse-probe.exe" "$PSScriptRoot\probe.cpp" /link /INCREMENTAL:NO "$sdk\openvr_api.lib"
    if ($LASTEXITCODE) { throw 'lighthouse-probe build failed' }
    Write-Host "Built $out\lighthouse-probe.exe. Read-only test: --seconds 5"
    & cl.exe @flags /DNOMINMAX /DWIN32_LEAN_AND_MEAN /Fo"$out\alignment.obj" /Fe"$out\alignment-probe.exe" "$PSScriptRoot\alignment.cpp" /link /INCREMENTAL:NO "$sdk\openvr_api.lib"
    if ($LASTEXITCODE) { throw 'alignment-probe build failed' }
    Write-Host "Built $out\alignment-probe.exe. Read-only test: --pid <vrserver PID>"
    & cl.exe @flags /DNOMINMAX /DWIN32_LEAN_AND_MEAN /Fo"$out\origin.obj" /Fe"$out\origin-probe.exe" "$PSScriptRoot\origin.cpp" /link /INCREMENTAL:NO "$sdk\openvr_api.lib"
    if ($LASTEXITCODE) { throw 'origin-probe build failed' }
    Write-Host "Built $out\origin-probe.exe. On-demand virtual reference: --pid <vrserver PID> [--baseline]"
}
& cl.exe @flags /Fo"$out\actions.obj" /Fe"$out\knuckles-actions.exe" "$PSScriptRoot\actions.cpp" /link /INCREMENTAL:NO "$sdk\openvr_api.lib"
if ($LASTEXITCODE) { throw 'knuckles-actions build failed' }
Copy-Item -LiteralPath "$PSScriptRoot\actions.json","$PSScriptRoot\knuckles.json" -Destination $out -Force
if (!(Test-Path -LiteralPath "$out\openvr_api.dll") -or
    (Get-FileHash -LiteralPath "$sdk\openvr_api.dll").Hash -ne (Get-FileHash -LiteralPath "$out\openvr_api.dll").Hash) {
    Copy-Item -LiteralPath "$sdk\openvr_api.dll" -Destination $out -Force
}
Copy-Item -LiteralPath "$sdk\LICENSE" -Destination "$out\OpenVR-LICENSE.txt" -Force
Write-Host "Built $out\knuckles-actions.exe. Read-only test: --actions --seconds 5"
