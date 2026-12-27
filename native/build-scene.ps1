#Requires -Version 7.3
# Builds manual tests only. Never runs them or starts SteamVR.
[CmdletBinding()]
param([switch]$Offline, [switch]$Vrs, [switch]$InputsOnly)
$ErrorActionPreference='Stop'
if ($Vrs -and $InputsOnly) { throw '-Vrs and -InputsOnly are mutually exclusive.' }
$base=Join-Path (Split-Path -Parent $PSScriptRoot) 'target\native'
$sdk=Join-Path $base 'scene-sdk'
$out=Join-Path $base 'scene'
[IO.Directory]::CreateDirectory($out) | Out-Null
function Get-SceneSdkFiles([string]$Cache, [string]$Source, [hashtable]$Files) {
    [IO.Directory]::CreateDirectory($Cache) | Out-Null
    foreach ($file in $Files.Keys) {
        $path=Join-Path $Cache (Split-Path -Leaf $file)
        if ((Test-Path -LiteralPath $path) -and (Get-FileHash -LiteralPath $path).Hash -eq $Files[$file]) { continue }
        if ($Offline) { throw "Missing or invalid cached SDK file: $path" }
        $tmp="$path.$PID.tmp"
        try {
            Invoke-WebRequest -Uri "https://raw.githubusercontent.com/$Source/$file" -OutFile $tmp
            if ((Get-FileHash -LiteralPath $tmp).Hash -ne $Files[$file]) { throw "Wrong SHA-256: $file" }
            Move-Item -LiteralPath $tmp -Destination $path -Force
        } finally {
            if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
        }
    }
}
if (!$InputsOnly) {
    Get-SceneSdkFiles $sdk 'ValveSoftware/openvr/v2.18.4' @{
        'headers/openvr.h'='8A60C7FCA0541B5819DA9B0ECDBAEC9CB99A471887B652B62F034B96746B5FA9'
        'lib/win64/openvr_api.lib'='A0BF57C5920F569E8D21AB3E5BC95BAC4B73E2016217F8B5B93495A2A7197BBB'
        'bin/win64/openvr_api.dll'='5D2AB20DB40A68D5042AE52B1CAAEABE55E9DF09FFE9445AE07E1A3969EF7135'
        'LICENSE'='F56FF606104D4EF18E617921A75C73AD73B5A1A1D70C69590C29DE16919E04AD'
    }
}
if ($Vrs) {
    $nv=Join-Path $base 'vrs-sdk'
    Get-SceneSdkFiles $nv 'NVIDIA/nvapi/51e5aae4bc40c3ccd3fb7d4dfd94256e7bfc496e' @{
        'nvapi.h'='9F301D0B362A017143D833CCB64D55B2D9CBD6A5C9705C11032C1D74335A6858'
        'nvapi_lite_common.h'='06AD8425F599025043FD8ACB9AC35AB41B4F25DD314EDD5EDEDED14F93884DDE'
        'nvapi_lite_d3dext.h'='2322DB28A2F7384FF6DF6FD1110B48E99660FA29956A2CBCD28A9D7157017E1A'
        'nvapi_lite_salend.h'='92017F8E26F585601F4EAAC475FA9E542EAA2F99A80E376DDE52F2F73AB18E67'
        'nvapi_lite_salstart.h'='9DB770E52947B33D68B0C1F17BC21EDD9D736B824CCECEE2C5C527D48A89BE93'
        'nvapi_lite_sli.h'='2A9C75FAECB32BC7A5237A4B83CC28A6A488C75493E44BF28688ABF3FEC01A34'
        'nvapi_lite_stereo.h'='BD6FE69136CFF36C73A9967A7CEF37186791D9B7C3EB3AE7AC61B4EFA628325B'
        'nvapi_lite_surround.h'='197AD1E4762B2243904B0A13418747436AE70E4824099BF56BE4804C4C29956F'
        'amd64/nvapi64.lib'='2C595DAA4ACBAF2BA7B6D762464184CBBE181473F64E840FF85AE492DADC590B'
        'License.txt'='84726B60C17FE0F71F92A6C074C3D4087370886EBA5D21CCC4EC55DB37D6C8BA'
    }
}
$vswhere=Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs=& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'Install Visual Studio C++ x64 and the Windows SDK' }
Import-Module (Join-Path $vs 'Common7\Tools\Microsoft.VisualStudio.DevShell.dll')
Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64' | Out-Null
$flags=@('/nologo','/std:c++20','/utf-8','/EHsc','/W4','/O2','/MT','/permissive-',
         '/DNOMINMAX','/DWIN32_LEAN_AND_MEAN',"/I$PSScriptRoot\include")
& cl.exe @flags /Fo"$out\inputs.obj" /Fe"$out\inputs.exe" "$PSScriptRoot\tests\inputs.cpp" /link /INCREMENTAL:NO
if ($LASTEXITCODE) { throw 'inputs build failed' }
Write-Host "Built $out\inputs.exe. Read-only test: --seconds 10"
if ($InputsOnly) { return }
$flags+=@("/external:I$sdk",'/external:W0')
foreach ($name in 'live_scene','eye_centers') {
    & cl.exe @flags /Fo"$out\$name.obj" /Fe"$out\$name.exe" "$PSScriptRoot\tests\$name.cpp" /link /INCREMENTAL:NO "$sdk\openvr_api.lib" d3d11.lib dxgi.lib
    if ($LASTEXITCODE) { throw "$name build failed" }
}
Copy-Item -LiteralPath "$sdk\openvr_api.dll" -Destination $out -Force
Copy-Item -LiteralPath "$sdk\LICENSE" -Destination "$out\OpenVR-LICENSE.txt" -Force
Write-Host "Built $out\live_scene.exe and eye_centers.exe. Manual tests only, after the PSVRP HMD is active: --seconds 30"
if ($Vrs) {
    & cl.exe @flags "/external:I$nv" /Fo"$out\vrs_bench.obj" /Fe"$out\vrs_bench.exe" "$PSScriptRoot\tests\vrs_bench.cpp" /link /INCREMENTAL:NO "$sdk\openvr_api.lib" "$nv\nvapi64.lib" d3d11.lib dxgi.lib d3dcompiler.lib
    if ($LASTEXITCODE) { throw 'VRS benchmark build failed' }
    Copy-Item -LiteralPath "$nv\License.txt" -Destination "$out\NVAPI-LICENSE.txt" -Force
    Write-Host "Built $out\vrs_bench.exe."
}
