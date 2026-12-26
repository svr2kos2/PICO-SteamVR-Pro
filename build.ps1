#Requires -Version 7.3
[CmdletBinding()]
param([switch]$Offline,[switch]$Package,[switch]$CoreOnly)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if ($Package -and $CoreOnly) { throw 'The preview package needs the desktop and Android builds.' }
if (!$IsWindows -or ![Environment]::Is64BitProcess) { throw 'Use PowerShell 7 x64 on Windows.' }

$oldOffline=$env:CARGO_NET_OFFLINE
$oldTarget=$env:CARGO_TARGET_DIR
$oldFlags=$env:CARGO_ENCODED_RUSTFLAGS
Push-Location -LiteralPath $PSScriptRoot
try {
    # Do not reuse a global target directory across the two independent lockfiles.
    $env:CARGO_TARGET_DIR=$null
    if ($Offline) { $env:CARGO_NET_OFFLINE='true' }
    cargo build --locked -p psvrp-core
    cargo build --locked -p psvrp-protocol --example check_psa1
    cargo test --locked --workspace
    & "$PSScriptRoot\native\test.ps1"
    if (!$CoreOnly) {
        & "$PSScriptRoot\android\build.ps1" -Offline:$Offline
        & "$PSScriptRoot\protocol\test.ps1" -Offline:$Offline
        Push-Location -LiteralPath "$PSScriptRoot\pc\panel"
        try {
            $opts = @('ci','--no-fund','--no-audit')
            if ($Offline) { $opts += '--offline' }
            npm.cmd @opts
            npm.cmd test
            if ($Package) {
                # Keep machine paths out of Rust panic locations and the PE debug directory.
                $flags = @(if ($oldFlags) { @($oldFlags) } elseif ($env:RUSTFLAGS) {
                    @($env:RUSTFLAGS -split '\s+')
                })
                foreach ($path in @($HOME,$env:CARGO_HOME,$env:RUSTUP_HOME,$PSScriptRoot)) {
                    if ($path) {
                        $flags += "--remap-path-prefix=$path=/build"
                        $flags += "--remap-path-prefix=$($path.Replace('\','/'))=/build"
                    }
                }
                $flags += '-Clink-arg=/PDBALTPATH:%_PDB%'
                $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
            }
            npm.cmd run tauri -- build --no-bundle -- --locked
            if ($Package) {
                cargo build --locked --manifest-path "$PSScriptRoot\Cargo.toml" -p psvrp-core --release
                $env:CARGO_ENCODED_RUSTFLAGS=$oldFlags
            }
            cargo test --locked --manifest-path src-tauri/Cargo.toml
        } finally { Pop-Location }
        if ($Package) {
            & "$PSScriptRoot\packaging\preview.ps1"
        }
    }
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS=$oldFlags
    $env:CARGO_NET_OFFLINE=$oldOffline
    $env:CARGO_TARGET_DIR=$oldTarget
}
