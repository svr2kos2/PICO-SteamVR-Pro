#Requires -Version 7.3
[CmdletBinding(DefaultParameterSetName='Desktop')]
param(
    [switch]$Offline,
    [Parameter(ParameterSetName='Desktop')][switch]$DesktopOnly,
    [Parameter(ParameterSetName='Desktop')][switch]$Incremental,
    [Parameter(ParameterSetName='Core')][switch]$CoreOnly,
    [Parameter(ParameterSetName='Full')][switch]$Full
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (!$IsWindows -or ![Environment]::Is64BitProcess) { throw 'Use PowerShell 7 x64 on Windows.' }

$oldOffline = $env:CARGO_NET_OFFLINE
$oldTarget = $env:CARGO_TARGET_DIR
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location -LiteralPath $PSScriptRoot
try {
    # Keep the two Cargo workspaces and their lockfiles independent.
    $env:CARGO_TARGET_DIR = $null
    if ($Offline) { $env:CARGO_NET_OFFLINE = 'true' }
    if (!$CoreOnly) { & "$PSScriptRoot\packaging\preview.ps1" -Preflight }

    if ($CoreOnly -or $Full) {
        cargo build --locked -p psvrp-core
        cargo build --locked -p psvrp-protocol --example check_psa1
        cargo test --locked --workspace
        & "$PSScriptRoot\modules\gestures\test.ps1"
        & "$PSScriptRoot\native\test.ps1"
    }
    if ($CoreOnly) { return }

    & "$PSScriptRoot\native\build-driver.ps1" -Offline:$Offline
    & "$PSScriptRoot\native\build-openxr.ps1" -Offline:$Offline
    $preview = @{}
    if ($Full) {
        & "$PSScriptRoot\android\build.ps1" -Offline:$Offline
        & "$PSScriptRoot\protocol\test.ps1" -Offline:$Offline
        $preview.ApkPath = "$PSScriptRoot\android\build\outputs\apk\debug\psvrp-headset-debug.apk"
        $preview.InputApkPath = "$PSScriptRoot\android\input\build\outputs\apk\debug\input-debug.apk"
    }

    Push-Location -LiteralPath "$PSScriptRoot\pc\panel"
    try {
        if (!$Incremental -or !(Test-Path -LiteralPath 'node_modules\.bin\tauri.cmd' -PathType Leaf)) {
            $options = @('ci','--no-fund','--no-audit')
            if ($Offline) { $options += '--offline' }
            npm.cmd @options
        }
        if ($Full) { npm.cmd test }

        # Keep local paths out of Rust panic locations and the PE debug directory.
        $flags = @(if ($oldFlags) { $oldFlags } elseif ($env:RUSTFLAGS) {
            $env:RUSTFLAGS -split '\s+'
        })
        foreach ($path in @($HOME,$env:CARGO_HOME,$env:RUSTUP_HOME,$PSScriptRoot)) {
            if ($path) {
                $flags += "--remap-path-prefix=$path=/build"
                $flags += "--remap-path-prefix=$($path.Replace('\','/'))=/build"
            }
        }
        $flags += '-Clink-arg=/PDBALTPATH:%_PDB%'
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        npm.cmd run tauri -- build --no-bundle -- --locked
        # cc-rs doesn't define NDEBUG for optimized C dependencies. MSVC's
        # debug assertions in libusb otherwise embed the local Cargo path.
        $oldCFlags = $env:CFLAGS
        try {
            $env:CFLAGS = "$oldCFlags -DNDEBUG".Trim()
            cargo build --locked --manifest-path "$PSScriptRoot\Cargo.toml" -p psvrp-core --release
        } finally { $env:CFLAGS = $oldCFlags }
        $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
        if ($Full) {
            cargo test --locked --manifest-path src-tauri/Cargo.toml
            cargo test --locked --manifest-path src-tauri/Cargo.toml managed_restart -- --ignored
        }
    } finally { Pop-Location }

    & "$PSScriptRoot\packaging\preview.ps1" @preview
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    $env:CARGO_NET_OFFLINE = $oldOffline
    $env:CARGO_TARGET_DIR = $oldTarget
}
