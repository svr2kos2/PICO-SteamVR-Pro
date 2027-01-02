#Requires -Version 7.3
[CmdletBinding()]
param([switch]$Offline)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
$root=Split-Path -Parent $PSScriptRoot
$archive="$root/android/.xr-sdk/openxr_loader_for_android-1.1.53.aar"
$hash='8495a9cb5f792d53effbee25825557227dee2192f15455fbd2214037d0d3b97c'
if(!(Test-Path -LiteralPath $archive)){
    if($Offline){throw 'Missing cached OpenXR headers. Run an online build first.'}
    $null=New-Item -ItemType Directory -Force -Path (Split-Path -Parent $archive)
    $url='https://repo.maven.apache.org/maven2/org/khronos/openxr/openxr_loader_for_android/1.1.53/openxr_loader_for_android-1.1.53.aar'
    try {
        Invoke-WebRequest -Uri $url -OutFile "$archive.$PID.tmp"
        if((Get-FileHash -LiteralPath "$archive.$PID.tmp").Hash -ne $hash){throw 'Incorrect OpenXR SDK archive.'}
        Move-Item -LiteralPath "$archive.$PID.tmp" -Destination $archive
    } finally {
        if(Test-Path -LiteralPath "$archive.$PID.tmp"){Remove-Item -LiteralPath "$archive.$PID.tmp"}
    }
}
if((Get-FileHash -LiteralPath $archive).Hash -ne $hash){throw 'Incorrect cached OpenXR headers.'}
$build="$root/target/native/openxr-build"
$dest="$root/target/native/psvrp_pro/openxr"
$source="$root/tools/quad-views"
$null=New-Item -ItemType Directory -Force -Path $build,$dest
$headers='prefab/modules/headers/include'
tar.exe -xf $archive -C $build $headers
. "$PSScriptRoot/cmake-windows.ps1"
Initialize-NativeCmake $build
& $nativeCmake -S $source -B $build -G $nativeGenerator @nativeFresh -A x64 "-DXR_HEADERS=$build/$headers"
& $nativeCmake --build $build --config Release --parallel 4 --target psvrp_auto_quad test_geometry test_vk_extensions
& "$build/Release/test_geometry.exe"
& "$build/Release/test_vk_extensions.exe"
Copy-Item -LiteralPath "$build/Release/psvrp_auto_quad.dll" -Destination "$dest/psvrp_quad.dll" -Force
Copy-Item -LiteralPath "$source/automatic.json" -Destination "$dest/psvrp_quad.json" -Force
