#Requires -Version 7.3
$ErrorActionPreference='Stop'
$root = Split-Path -Parent $PSScriptRoot
$dest = Join-Path $root 'dist'
$work = Join-Path $root ("target\preview-"+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
[IO.Directory]::CreateDirectory($dest) | Out-Null
# Explicit allowlist: never recursively collect a build tree or a user profile.
$pc = [ordered]@{
    'psvrp-core.exe' = 'target\release\psvrp-core.exe'
    'psvrp-panel.exe' = 'pc\panel\src-tauri\target\release\psvrp-panel.exe'
    'start.ps1' = 'packaging\start.ps1'
    'README.md' = 'packaging\README.md'
    'SOURCES.md' = 'SOURCES.md'
    'FRONTEND-NOTICES.txt' = 'pc\panel\FRONTEND-NOTICES.txt'
}
foreach ($item in $pc.GetEnumerator()) {
    Copy-Item -LiteralPath (Join-Path $root $item.Value) -Destination (Join-Path $work $item.Key)
}
$zip = Join-Path $work 'PSVRP-dev-win64.zip'
$apk = Join-Path $work 'PSVRP-dev-headset-debug.apk'
$stage = $zip
Compress-Archive -LiteralPath @($pc.Keys | ForEach-Object { Join-Path $work $_ }) -DestinationPath $stage
$archive = [IO.Compression.ZipFile]::OpenRead($stage)
try {
    if (Compare-Object @($pc.Keys) @($archive.Entries.FullName)) { throw 'Unexpected preview files.' }
} finally { $archive.Dispose() }
Copy-Item -LiteralPath (Join-Path $root 'android\build\outputs\apk\debug\psvrp-headset-debug.apk') -Destination $apk -Force
$records = foreach ($file in $zip,$apk) {
    $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $([IO.Path]::GetFileName($file))"
}
$records | Set-Content -LiteralPath (Join-Path $work 'SHA256SUMS') -Encoding ascii
& (Join-Path $PSScriptRoot 'check.ps1') -Directory $work
foreach ($file in @($zip,$apk,(Join-Path $work 'SHA256SUMS'))) {
    Copy-Item -LiteralPath $file -Destination $dest -Force
}
Write-Host "Local development builds in $dest"
$records
