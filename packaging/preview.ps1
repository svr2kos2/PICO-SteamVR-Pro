#Requires -Version 7.3
[CmdletBinding()]
param([switch]$Preflight, [string]$ApkPath, [string]$InputApkPath)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root 'dist'
. "$PSScriptRoot\layout.ps1"
$files = $previewFiles

# Check before compiling and again before publishing. Do not terminate the
# application, traverse links, or remove files from an existing distribution.
if (Test-Path -LiteralPath $dest) {
    Test-PreviewTree $dest -Preflight
}
if ($Preflight) { return }

# Verify all executables, driver resources and notices before replacement.
$stage = Join-Path $root ("target\preview-" + [guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory($stage) | Out-Null
$keepStage = $false
try {
    foreach ($directory in $previewDirs) { [IO.Directory]::CreateDirectory((Join-Path $stage $directory)) | Out-Null }
    foreach ($file in $files.GetEnumerator()) {
        Copy-Item -LiteralPath (Join-Path $root $file.Value) -Destination (Join-Path $stage $file.Key)
    }
    & "$PSScriptRoot\check.ps1" -Directory $stage -ApkPath $ApkPath -InputApkPath $InputApkPath
    [IO.Directory]::CreateDirectory($dest) | Out-Null
    foreach ($directory in $previewDirs) { [IO.Directory]::CreateDirectory((Join-Path $dest $directory)) | Out-Null }
    $installed = @()
    try {
        foreach ($name in $files.Keys) {
            $source = Join-Path $stage $name
            $target = Join-Path $dest $name
            if ([IO.File]::Exists($target)) {
                [IO.File]::Replace($source, $target, "$source.bak")
            } else {
                [IO.File]::Move($source, $target)
            }
            $installed += $name
        }
    } catch {
        $reason = $_.Exception.Message
        try {
            foreach ($name in $installed) {
                $backup = Join-Path $stage "$name.bak"
                $target = Join-Path $dest $name
                if ([IO.File]::Exists($backup)) {
                    [IO.File]::Move($backup, $target, $true)
                } else {
                    [IO.File]::Move($target, (Join-Path $stage $name))
                }
            }
        } catch {
            $keepStage = $true
            throw "Update failed ($reason). Rollback failed. Recovery files retained in $stage. $($_.Exception.Message)"
        }
        throw "Cannot update dist. Exit PSVRP and retry. $reason"
    }
    Write-Host "Ready: $dest\PSVRP.exe"
} finally {
    if (!$keepStage) {
        foreach ($name in $files.Keys) {
            $source = Join-Path $stage $name
            [IO.File]::Delete($source)
            [IO.File]::Delete("$source.bak")
        }
        foreach ($directory in ($previewDirs | Sort-Object Length -Descending)) {
            $path=Join-Path $stage $directory
            if ([IO.Directory]::Exists($path)) { [IO.Directory]::Delete($path) }
        }
        [IO.Directory]::Delete($stage)
    }
}
