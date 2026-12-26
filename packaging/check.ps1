#Requires -Version 7.3
# Read-only package checks. No Windows applications are launched.
[CmdletBinding()]
param([string]$Directory=(Join-Path (Split-Path -Parent $PSScriptRoot) 'dist'))
$ErrorActionPreference='Stop'
$root = Split-Path -Parent $PSScriptRoot
$files = @('PSVRP-dev-win64.zip','PSVRP-dev-headset-debug.apk')
$expected = foreach ($file in $files) {
    $hash = (Get-FileHash -LiteralPath (Join-Path $Directory $file) -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $file"
}
$actual = @(Get-Content -LiteralPath (Join-Path $Directory 'SHA256SUMS'))
if (Compare-Object $expected $actual) { throw 'Checksum mismatch.' }
function Test-NoBuildPath([IO.Compression.ZipArchiveEntry]$Entry) {
    $stream=$Entry.Open()
    $memory=[IO.MemoryStream]::new()
    try {
        $stream.CopyTo($memory)
        $data=[Text.Encoding]::Latin1.GetString($memory.ToArray())
        foreach ($dir in @($HOME,$root)) {
            if (!$dir) { continue }
            foreach ($value in @($dir,$dir.Replace('\','/'))) {
                foreach ($encoding in @([Text.Encoding]::UTF8,[Text.Encoding]::Unicode)) {
                    if ($data.Contains([Text.Encoding]::Latin1.GetString($encoding.GetBytes($value)),[StringComparison]::OrdinalIgnoreCase)) {
                        throw "Build path found in $($Entry.FullName). Rebuild with .\build.ps1 -Package"
                    }
                }
            }
        }
    } finally { $stream.Dispose(); $memory.Dispose() }
}
foreach ($file in $files) {
    $archive = [IO.Compression.ZipFile]::OpenRead((Join-Path $Directory $file))
    try {
        $items=@($archive.Entries.FullName)
        if ($file.EndsWith('.zip')) {
            $allow = @('psvrp-core.exe','psvrp-panel.exe','start.ps1','README.md','SOURCES.md','FRONTEND-NOTICES.txt')
            if (Compare-Object $allow $items) { throw 'Unexpected PC archive content.' }
            foreach ($entry in $archive.Entries) { Test-NoBuildPath $entry }
        } else {
            $assets = @($items | Where-Object { $_ -like 'assets/*' })
            $samples = @('assets/pvs9.hex','assets/xrf2.hex','assets/pos1.hex','assets/frm9.hex')
            if (Compare-Object $samples $assets) { throw 'Unexpected APK assets.' }
            if ($items -notcontains 'AndroidManifest.xml' -or $items -notcontains 'classes.dex') { throw 'Incomplete APK.' }
            if ($items -match '\.(key|keystore|pfx|jks|py|pem|der)$') { throw 'Private or unrelated file in APK.' }
            foreach ($entry in $archive.Entries) {
                if ($entry.FullName -like '*.dex') { Test-NoBuildPath $entry }
            }
        }
        Write-Host "OK $file"
    } finally { $archive.Dispose() }
}
