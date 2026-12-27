#Requires -Version 7.3
[CmdletBinding()]
param([switch]$Offline, [switch]$TestGpu, [string]$SdkDirectory)
$ErrorActionPreference='Stop'
$base=Join-Path (Split-Path -Parent $PSScriptRoot) 'target\native'
$build=Join-Path $base 'driver-build'
$out=Join-Path $base 'psvrp_pro'
$source=Join-Path $PSScriptRoot 'driver'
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

cmake -S $source -B $build -G 'Visual Studio 17 2022' -A x64 "-DPSVRP_DRIVER_SDK=$sdk"
if ($LASTEXITCODE) { throw 'Driver configuration failed.' }
cmake --build $build --config Release --parallel 4
if ($LASTEXITCODE) { throw 'Driver compilation failed.' }
$release=Join-Path $build 'Release'
foreach ($test in 'test_direct_pose','direct_composite_test') {
    & (Join-Path $release "$test.exe")
    if ($LASTEXITCODE) { throw "$test failed." }
}

$runtimeTest=Join-Path $release 'driver_runtime.exe'
$dll=Join-Path $release 'driver_psvrp_pro.dll'
if ($TestGpu) {
    & $runtimeTest $dll (Join-Path $build 'stereo-test.h265')
} else { & $runtimeTest $dll }
if ($LASTEXITCODE) { throw 'Driver runtime test failed.' }
$bin=Join-Path $out 'bin\win64'
$settings=Join-Path $out 'resources\settings'
foreach ($dir in $bin,$settings) { [IO.Directory]::CreateDirectory($dir) | Out-Null }
Copy-Item -LiteralPath (Join-Path $source 'driver.vrdrivermanifest') -Destination $out -Force
Copy-Item -LiteralPath (Join-Path $source 'resources\settings\default.vrsettings') -Destination $settings -Force
Copy-Item -LiteralPath (Join-Path $sdk 'OpenVR-LICENSE.txt') -Destination $out -Force
$header=[IO.File]::ReadAllText((Join-Path $sdk 'nvEncodeAPI.h'))
[IO.File]::WriteAllText((Join-Path $out 'NVENC-header-LICENSE.txt'), $header.Substring(0,$header.IndexOf('*/')+2)+[char]10)
Copy-Item -LiteralPath (Join-Path $release 'driver_psvrp_pro.dll') -Destination $bin -Force
Write-Host "Built external driver in $out. No SteamVR settings were changed."
