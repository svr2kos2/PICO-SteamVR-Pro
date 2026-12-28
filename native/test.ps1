# Run from any working directory. All generated files stay under target/.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$build = Join-Path $root 'target\native'
Push-Location -LiteralPath $root
try {
    cmake -S $PSScriptRoot -B $build -G 'Visual Studio 17 2022' -A x64
    if ($LASTEXITCODE) { throw "Native configuration failed ($LASTEXITCODE)" }
    cmake --build $build --config Release
    if ($LASTEXITCODE) { throw "Native compilation failed ($LASTEXITCODE)" }
    & (Join-Path $build 'Release\reference-scene.exe')
    if ($LASTEXITCODE) { throw "Synthetic scene test failed ($LASTEXITCODE)" }
    & (Join-Path $build 'Release\dashboard-test.exe')
    if ($LASTEXITCODE) { throw "Dashboard gesture test failed ($LASTEXITCODE)" }
    cargo test --locked -p psvrp-channel
    if ($LASTEXITCODE) { throw "Rust channel tests failed ($LASTEXITCODE)" }
    cargo run --locked -p psvrp-channel --example check_pvr1 -- (Join-Path $build 'Release\pvr1-probe.exe')
    if ($LASTEXITCODE) { throw "PVR1 interop failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
}
