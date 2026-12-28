#Requires -Version 7.3
[CmdletBinding()]
param([string]$OutputDirectory = (Join-Path $PSScriptRoot '../../target/gestures'))

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
[void][IO.Directory]::CreateDirectory($OutputDirectory)
foreach ($name in 'swipes','middle','index','example','relay') {
    $source = Join-Path $PSScriptRoot "$name.rs"
    $test = Join-Path $OutputDirectory "test-$name.exe"
    $module = Join-Path $OutputDirectory "$name.wasm"
    rustc --edition 2024 --test $source -o $test
    & $test
    rustc --edition 2024 --target wasm32-unknown-unknown --crate-type cdylib -C panic=abort -C opt-level=3 -C strip=symbols $source -o $module
}
Write-Host "Importable gesture example: $(Join-Path $OutputDirectory 'example.wasm')"
