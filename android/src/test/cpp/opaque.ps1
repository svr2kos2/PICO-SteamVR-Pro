# Compile the two fragment variants using the same settings as android/CMakeLists.txt.
# No Vulkan device, headset, shader cache or build tree outside this worktree is needed.
[CmdletBinding()]
param([string]$ShaderTools)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$android = (Resolve-Path "$PSScriptRoot\..\..\..").Path
if (!$ShaderTools) {
    $sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME }
        elseif ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT }
        else { Join-Path $env:LOCALAPPDATA 'Android\Sdk' }
    $revision = [regex]::Match((Get-Content "$android/build.gradle.kts" -Raw), 'ndkVersion\s*=\s*"([^"]+)"').Groups[1].Value
    $ShaderTools = Join-Path $sdk "ndk/$revision/shader-tools/windows-x86_64"
}
$out = (New-Item -ItemType Directory -Force -Path "$android/build/host-tests").FullName
foreach ($mode in 'general','opaque') {
    [string[]]$argsShader = if ($mode -eq 'opaque') { '-DPSVRP_OPAQUE' } else { @() }
    $module = "$out/$mode.spv"
    & "$ShaderTools/glslc.exe" --target-env=vulkan1.1 -O @argsShader "$android/shaders/stream.frag" -o $module
    & "$ShaderTools/spirv-val.exe" --target-env vulkan1.1 $module
    $instructions = & "$ShaderTools/spirv-dis.exe" $module
    $loads = @($instructions | Select-String 'OpImageSample').Count
    $mask = @($instructions | Select-String 'Binding 1$').Count
    if (!($instructions -match ' Pow ') -or !($instructions -match 'OpFOrdLessThanEqual')) {
        throw "Missing sRGB transfer in $mode shader"
    }
    if ($mode -eq 'opaque' -and ($loads -ne 3 -or !($instructions -match 'OpBranchConditional') -or $mask -or ($instructions -match 'StorageBuffer'))) {
        throw 'Opaque shader must sample Y and conditionally sample U/V without alpha coverage'
    }
    if ($mode -eq 'general' -and ($loads -lt 2 -or !$mask)) {
        throw 'General shader lost alpha coverage'
    }
    Write-Host "$mode SPIR-V PASS ($loads image sample instructions, $mask mask bindings)"
}
