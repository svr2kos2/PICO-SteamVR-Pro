# Use the matching bundled CMake when PATH points at an older installation.
function Initialize-NativeCmake([string]$Build) {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -format json | ConvertFrom-Json
    if (!$vs) { throw 'Install the Visual Studio C++ x64 workload.' }
    $major = [version]$vs.installationVersion
    $script:nativeGenerator = switch ($major.Major) {
        17 { 'Visual Studio 17 2022' }
        18 { 'Visual Studio 18 2026' }
        default { throw 'Visual Studio 2022 or 2026 is required.' }
    }
    $bundled = Join-Path $vs.installationPath 'Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe'
    $script:nativeCmake = if (Test-Path -LiteralPath $bundled) { $bundled } else { (Get-Command cmake.exe).Source }
    $cache = Join-Path $Build 'CMakeCache.txt'
    $script:nativeFresh = @()
    if (Test-Path -LiteralPath $cache) {
        $previous = Get-Content -LiteralPath $cache | Where-Object { $_ -like 'CMAKE_GENERATOR:INTERNAL=*' }
        if ($previous -ne "CMAKE_GENERATOR:INTERNAL=$nativeGenerator") { $script:nativeFresh = @('--fresh') }
    }
}
