#Requires -Version 7.4
[CmdletBinding()]
param([string]$Compiler)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (!$Compiler) {
    $Compiler = Get-Command g++.exe,clang++.exe -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty Source
    if (!$Compiler) { throw 'Install a C++20 compiler (g++ or clang++) or pass its path with -Compiler.' }
}
$android = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$archive = Join-Path $android '.xr-sdk\openxr_loader_for_android-1.1.53.aar'
if (!(Test-Path -LiteralPath $archive)) {
    throw 'Missing cached OpenXR headers. Run android/build.ps1 once to populate android/.xr-sdk.'
}
$out = (New-Item -ItemType Directory -Force -Path "$android\build\host-tests").FullName
$headers = 'prefab/modules/headers/include'
tar.exe -xf $archive -C $out $headers
$exe = Join-Path $out 'projection-tests.exe'
& $Compiler -std=c++20 -Wall -Wextra -Werror -O2 "-I$out/$headers" "-I$android/../native/include" "$PSScriptRoot\detail_fov.cpp" -o $exe
& $exe
$pass = Join-Path $out 'passthrough-tests.exe'
& $Compiler -std=c++20 -Wall -Wextra -Werror -O2 "-I$out/$headers" "$PSScriptRoot\passthrough.cpp" -o $pass
& $pass
$tracking = Join-Path $out 'anchor-tracking-tests.exe'
& $Compiler -std=c++20 -Wall -Wextra -Werror -O2 "-I$out/$headers" "-I$android/../native/include" "$PSScriptRoot\anchor_tracking.cpp" -o $tracking
& $tracking
$floor = Join-Path $out 'floor-tests.exe'
& $Compiler -std=c++20 -Wall -Wextra -Werror -O2 "-I$out/$headers" "$PSScriptRoot\floor.cpp" -o $floor
& $floor
$face = Join-Path $out 'face-tests.exe'
& $Compiler -std=c++20 -Wall -Wextra -Werror -O2 "-I$out/$headers" "$PSScriptRoot\face.cpp" -o $face
& $face
Write-Host 'Passed OpenXR floor sync, face and hand samples, anchor tracking and deletion, projection geometry, passthrough and layer sizing tests.'
