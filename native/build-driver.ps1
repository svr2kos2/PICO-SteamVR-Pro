#Requires -Version 7.3
[CmdletBinding()]
param([switch]$Offline, [switch]$TestGpu, [switch]$TestAmf, [string]$SdkDirectory)
$ErrorActionPreference='Stop'
$base=Join-Path (Split-Path -Parent $PSScriptRoot) 'target\native'
$build=Join-Path $base 'driver-build'
$out=Join-Path $base 'psvrp_pro'
$source=Join-Path $PSScriptRoot 'driver'
$clientSdk=Join-Path $base 'scene-sdk'
. "$PSScriptRoot\openvr-sdk.ps1"
Get-OpenVrSdk $clientSdk
if (!$SdkDirectory) { $SdkDirectory=Join-Path $base 'driver-sdk' }
$sdk=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($SdkDirectory)
[IO.Directory]::CreateDirectory($sdk) | Out-Null
$files=@{
    'openvr_driver.h' = @(
        'ValveSoftware/openvr/v2.18.4/headers/openvr_driver.h',
        '58B08C7E8E6836605C2BDB2B02459D43B6FE5D9DB0C8664AE78D697E8D17A17E'
    )
    'OpenVR-LICENSE.txt' = @(
        'ValveSoftware/openvr/v2.18.4/LICENSE',
        'F56FF606104D4EF18E617921A75C73AD73B5A1A1D70C69590C29DE16919E04AD'
    )
    'nvEncodeAPI.h' = @(
        'FFmpeg/nv-codec-headers/n13.0.19.0/include/ffnvcodec/nvEncodeAPI.h',
        '4FE4094541EF0F8A13249D97A8692DC5F835A6E9DD42EEADB3E2F7321D54DC7E'
    )
}
foreach ($name in $files.Keys) {
    $path=Join-Path $sdk $name
    $url,$hash=$files[$name]
    if ((Test-Path -LiteralPath $path) -and (Get-FileHash -LiteralPath $path).Hash -eq $hash) { continue }
    if ($Offline) { throw "Missing or invalid cached SDK file: $path" }
    $tmp="$path.$PID.tmp"
    try {
        Invoke-WebRequest -Uri "https://raw.githubusercontent.com/$url" -OutFile $tmp
        if ((Get-FileHash -LiteralPath $tmp).Hash -ne $hash) { throw "Wrong SHA-256: $name" }
        Move-Item -LiteralPath $tmp -Destination $path -Force
    } finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
    }
}

& "$PSScriptRoot\amf-sdk.ps1" -Directory (Join-Path $sdk 'AMF') -Offline:$Offline
. "$PSScriptRoot/cmake-windows.ps1"
Initialize-NativeCmake $build
& $nativeCmake -S $source -B $build -G $nativeGenerator @nativeFresh -A x64 "-DPSVRP_DRIVER_SDK=$sdk" "-DPSVRP_OPENVR_SDK=$clientSdk"
if ($LASTEXITCODE) { throw 'Driver configuration failed.' }
& $nativeCmake --build $build --config Release --parallel 4
if ($LASTEXITCODE) { throw 'Driver compilation failed.' }
$release=Join-Path $build 'Release'
foreach ($test in 'test_direct_pose','direct_composite_test','lighthouse_proxy','lighthouse_alignment','alignment_session',
                   'fusion_input','fusion_selection','fusion_runtime','dashboard_bindings') {
    & (Join-Path $release "$test.exe")
    if ($LASTEXITCODE) { throw "$test failed." }
}

$runtimeTest=Join-Path $release 'driver_runtime.exe'
$dll=Join-Path $release 'driver_psvrp_pro.dll'
if ($TestGpu) {
    & $runtimeTest $dll (Join-Path $build 'stereo-test.h265')
} else { & $runtimeTest $dll }
if ($LASTEXITCODE) { throw 'Driver runtime test failed.' }
if ($TestAmf) {
    $samples = Join-Path $build 'amf'
    [IO.Directory]::CreateDirectory($samples) | Out-Null
    & (Join-Path $release 'amf_smoke.exe') $samples
    if ($LASTEXITCODE) { throw 'AMD hardware encoder test failed.' }
    & $runtimeTest $dll (Join-Path $samples 'stereo-test.h265') --amf
    if ($LASTEXITCODE) { throw 'AMF Direct Mode test failed.' }
}
$bin=Join-Path $out 'bin\win64'
$settings=Join-Path $out 'resources\settings'
$profiles=Join-Path $out 'resources\input'
$model=Join-Path $out 'resources\rendermodels\psvrp_pro_hidden'
foreach ($dir in $bin,$settings,$profiles,$model) { [IO.Directory]::CreateDirectory($dir) | Out-Null }
Copy-Item -LiteralPath (Join-Path $source 'driver.vrdrivermanifest') -Destination $out -Force
Copy-Item -LiteralPath (Join-Path $source 'resources\settings\default.vrsettings') -Destination $settings -Force
foreach ($name in 'hmd_profile','laser','left_profile','menu','right_profile','left_vrchat','right_vrchat') {
    $file=Join-Path $source "resources\input\$name.json"
    Get-Content -LiteralPath $file -Raw | ConvertFrom-Json | Out-Null
    Copy-Item -LiteralPath $file -Destination $profiles -Force
}
# No plastic controller at the palm. SteamVR requires a loadable model, so
# provide a zero-area triangle with distinct UVs and a transparent pixel.
[IO.File]::WriteAllText("$model\psvrp_pro_hidden.obj",@'
mtllib hidden.mtl
o hidden
v 0 0 0
v 0 0 0
v 0 0 0
vt 0 0
vt 1 0
vt 0 1
vn 0 0 1
usemtl hidden
f 1/1/1 2/2/1 3/3/1
'@)
[IO.File]::WriteAllText("$model\hidden.mtl",@'
newmtl hidden
Kd 0 0 0
d 0
map_Kd hidden.png
'@)
[IO.File]::WriteAllBytes("$model\hidden.png",[Convert]::FromBase64String('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNgYAAAAAMAASsJTYQAAAAASUVORK5CYII='))
Copy-Item -LiteralPath (Join-Path $sdk 'OpenVR-LICENSE.txt') -Destination $out -Force
Copy-Item -LiteralPath (Join-Path $sdk 'AMF\LICENSE.txt') -Destination "$out\AMF-header-LICENSE.txt" -Force
$header=[IO.File]::ReadAllText((Join-Path $sdk 'nvEncodeAPI.h'))
[IO.File]::WriteAllText((Join-Path $out 'NVENC-header-LICENSE.txt'), $header.Substring(0,$header.IndexOf('*/')+2)+[char]10)
Copy-Item -LiteralPath (Join-Path $release 'driver_psvrp_pro.dll') -Destination $bin -Force
# Experimental module, deliberately separate from the preview installation.
$proxy=Join-Path $base 'psvrp_lighthouse'
foreach ($part in 'bin\win64','resources\settings') {
    [IO.Directory]::CreateDirectory((Join-Path $proxy $part)) | Out-Null
}
Copy-Item -LiteralPath "$release\driver_psvrp_lighthouse.dll" -Destination "$proxy\bin\win64" -Force
Copy-Item -LiteralPath "$release\alignment-agent.exe","$release\psvrp-dashboard.exe","$clientSdk\openvr_api.dll","$clientSdk\LICENSE" -Destination $proxy -Force
Copy-Item -LiteralPath "$PSScriptRoot\lighthouse-proxy\driver.vrdrivermanifest" -Destination $proxy -Force
Copy-Item -LiteralPath "$PSScriptRoot\lighthouse-proxy\default.vrsettings" -Destination "$proxy\resources\settings" -Force
Copy-Item -LiteralPath "$sdk\OpenVR-LICENSE.txt" -Destination $proxy -Force
Write-Host "Built external driver in $out. No SteamVR settings were changed."
