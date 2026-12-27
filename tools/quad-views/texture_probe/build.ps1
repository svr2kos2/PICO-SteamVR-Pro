#Requires -Version 7.4
$ErrorActionPreference='Stop'
$repo=(Resolve-Path "$PSScriptRoot/../../..").Path
$out="$repo/target/texture-lab"
$build="$out/build"
cmake -S $PSScriptRoot -B $build -G 'Visual Studio 17 2022' -A x64
if($LASTEXITCODE){throw 'Configure failed'}
cmake --build $build --config Release --parallel 4
if($LASTEXITCODE){throw 'Compile failed'}
Copy-Item -LiteralPath "$repo/dist/psvrp-core.exe","$build/Release/texture_probe.exe" -Destination $out -Force
Copy-Item -LiteralPath "$repo/dist/psvrp_pro" -Destination $out -Recurse -Force
Copy-Item -LiteralPath "$build/Release/driver_psvrp_pro.dll" -Destination "$out/psvrp_pro/bin/win64/" -Force
# Separate tree for end-to-end testing of the actual automatic layer and driver.
if((Test-Path "$repo/target/native/psvrp_pro/openxr/psvrp_quad.dll") -and
   (Test-Path "$repo/target/quad-lab/verify.exe")){
    $prod="$out/production"
    $null=New-Item -ItemType Directory -Force -Path $prod
    Copy-Item -LiteralPath "$repo/dist/psvrp-core.exe","$build/Release/texture_probe.exe","$repo/target/quad-lab/verify.exe" -Destination $prod -Force
    Copy-Item -LiteralPath "$repo/target/native/psvrp_pro" -Destination $prod -Recurse -Force
}
