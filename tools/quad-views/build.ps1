#Requires -Version 7.4
# Independent staging area. Do not replace the preview driver or install the layer.
$ErrorActionPreference='Stop'
$repo=(Resolve-Path "$PSScriptRoot/../..").Path
$out="$repo/target/quad-lab"
$build="$out/build"
if(!(Test-Path "$repo/dist/psvrp_pro/bin/win64/driver_psvrp_pro.dll")){throw 'Build the desktop preview first.'}
$headers="$repo/android/build/host-tests"
if(!(Test-Path "$headers/prefab/modules/headers/include/openxr/openxr_loader_negotiation.h")){
    $archive="$repo/android/.xr-sdk/openxr_loader_for_android-1.1.53.aar"
    if(!(Test-Path $archive)){throw 'Run android/build.ps1 first for the OpenXR SDK.'}
    $null=New-Item -ItemType Directory -Path $headers -Force
    tar.exe -xf $archive -C $headers prefab/modules/headers/include
    if($LASTEXITCODE){throw 'Failed to extract the cached OpenXR headers.'}
}
cmake -S $PSScriptRoot -B $build -G "Visual Studio 17 2022" -A x64
if($LASTEXITCODE){throw 'Configure failed'}
cmake --build $build --config Release --parallel 4
if($LASTEXITCODE){throw 'Compile failed'}
& "$build/Release/test_geometry.exe"
if($LASTEXITCODE){throw 'Geometry checks failed'}
& "$build/Release/test_vk_extensions.exe"
if($LASTEXITCODE){throw 'Vulkan extension checks failed'}
$null=New-Item -ItemType Directory -Path "$out/layer" -Force
Copy-Item -LiteralPath "$repo/dist/psvrp-core.exe" -Destination "$out/psvrp-core.exe" -Force
Copy-Item -LiteralPath "$repo/dist/psvrp_pro" -Destination $out -Recurse -Force
Copy-Item -LiteralPath "$build/Release/driver_psvrp_pro.dll" -Destination "$out/psvrp_pro/bin/win64/" -Force
Copy-Item -LiteralPath "$build/Release/psvrp_quad.dll","$PSScriptRoot/quad.json" -Destination "$out/layer/" -Force
Copy-Item -LiteralPath "$build/Release/probe.exe","$build/Release/verify.exe" -Destination $out -Force
# Exercise the shipped D3D11 DLL and automatic registry lifecycle separately
# from the explicit development layer and always-on lab driver.
$prod="$out/production"
$null=New-Item -ItemType Directory -Path $prod -Force
Copy-Item -LiteralPath "$repo/dist/psvrp-core.exe","$out/probe.exe","$out/verify.exe" -Destination $prod -Force
Copy-Item -LiteralPath "$repo/dist/psvrp_pro" -Destination $prod -Recurse -Force
Write-Host "Ready: $out"
