#Requires -Version 7.3
# Read-only output checks. No Windows applications are launched.
[CmdletBinding()]
param(
    [string]$Directory = (Join-Path (Split-Path -Parent $PSScriptRoot) 'dist'),
    [string]$ApkPath,
    [string]$InputApkPath,
    [switch]$Distribution,
    [switch]$AndroidOnly
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Test-NoBuildPath([byte[]]$Bytes, [string]$Name) {
    $data = [Text.Encoding]::Latin1.GetString($Bytes)
    foreach ($dir in @($HOME,$env:CARGO_HOME,$env:RUSTUP_HOME,$root)) {
        if (!$dir) { continue }
        foreach ($value in @($dir,$dir.Replace('\','/'))) {
            foreach ($encoding in @([Text.Encoding]::UTF8,[Text.Encoding]::Unicode)) {
                $pattern = [Text.Encoding]::Latin1.GetString($encoding.GetBytes($value))
                if ($data.Contains($pattern,[StringComparison]::OrdinalIgnoreCase)) {
                    throw "Build path found in $Name. Rebuild with .\build.ps1."
                }
            }
        }
    }
}

function Test-Win64Application([byte[]]$Bytes, [string]$Name) {
    if ($Bytes.Length -lt 64 -or [BitConverter]::ToUInt16($Bytes,0) -ne 0x5a4d) {
        throw "Missing DOS header in $Name."
    }
    $pe = [BitConverter]::ToInt32($Bytes,60)
    if ($pe -lt 64 -or $pe -gt $Bytes.Length-94 -or
        [BitConverter]::ToUInt32($Bytes,$pe) -ne 0x4550 -or
        [BitConverter]::ToUInt16($Bytes,$pe+4) -ne 0x8664 -or
        [BitConverter]::ToUInt16($Bytes,$pe+24) -ne 0x20b -or
        ([BitConverter]::ToUInt16($Bytes,$pe+22) -band 0x2002) -ne $(if ($Name.EndsWith('.dll')) { 0x2002 } else { 2 })) {
        throw "Expected an x64 executable in $Name."
    }
    if ($Name -eq 'PSVRP.exe' -and [BitConverter]::ToUInt16($Bytes,$pe+92) -ne 2) {
        throw 'PSVRP.exe must use the Windows GUI subsystem.'
    }
}

function Test-Desktop {
    . "$PSScriptRoot\layout.ps1"
    Test-PreviewTree $Directory
    $manifest = Get-Content -LiteralPath (Join-Path $Directory 'psvrp_pro\driver.vrdrivermanifest') -Raw | ConvertFrom-Json
    if ($manifest.name -cne 'psvrp_pro' -or !$manifest.redirectsDisplay) { throw 'Invalid HMD manifest.' }
    $layer = (Get-Content -LiteralPath (Join-Path $Directory 'psvrp_pro\openxr\psvrp_quad.json') -Raw | ConvertFrom-Json).api_layer
    if ($layer.name -cne 'XR_APILAYER_PSVRP_auto_quad_views' -or $layer.library_path -cne '.\psvrp_quad.dll' -or
        $layer.disable_environment -cne 'PSVRP_DISABLE_QUAD_VIEWS') { throw 'Invalid OpenXR manifest.' }
    $entries = $previewFiles.Keys | Where-Object { $_ -match '\.(exe|dll)$' } | ForEach-Object { Get-Item -LiteralPath (Join-Path $Directory $_) }
    foreach ($entry in $entries) {
        if ($entry.PSIsContainer -or ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Expected a regular executable at $($entry.FullName)."
        }
        $bytes = [IO.File]::ReadAllBytes($entry.FullName)
        Test-Win64Application $bytes $entry.Name
        Test-NoBuildPath $bytes $entry.Name
        $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
        Write-Host "OK $($entry.Name)  SHA256 $hash"
    }
}

function Test-AndroidApk([string]$Path, [switch]$InputComponent) {
    $archive = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $Path).Path)
    try {
        $items = @($archive.Entries.FullName)
        if (!$archive.GetEntry('assets/NOTICE.txt').Length) { throw 'Missing Android notices.' }
        if ($InputComponent) {
            # Just the accessibility XML and compiled resources. Release builds shorten XML paths.
            $xml = @($items -match '^res/(xml/crown_service|[^/]+)\.xml$')
            $extra = $items | Where-Object {
                $_ -notin $xml -and $_ -notin 'assets/NOTICE.txt','AndroidManifest.xml','resources.arsc','kotlin-tooling-metadata.json' -and
                $_ -notmatch '^classes\d*\.dex$|^kotlin/.+\.kotlin_builtins$|^META-INF/.+\.(properties|textproto|MF|SF|RSA|DSA|EC)$'
            }
            if ($extra) { throw "Unexpected input APK contents: $extra" }
            if ($xml.Count -ne 1 -or !$archive.GetEntry('resources.arsc').Length) { throw 'Incomplete input APK resources.' }
        } else {
            $assets = @($items | Where-Object { $_ -like 'assets/*' })
            # The launcher's offline decoder diagnostic reads all four fixtures.
            $samples = @('assets/NOTICE.txt','assets/pvs9.hex','assets/xrf2.hex','assets/pos1.hex','assets/frm9.hex')
            if ($items -ccontains 'assets/input.apk') {
                $embedded = $archive.GetEntry('assets/input.apk')
                if (!$embedded.Length) { throw 'Empty input component.' }
                if ($InputApkPath) {
                    $stream = $embedded.Open()
                    try { $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) }
                    finally { $stream.Dispose() }
                    if ($hash -ne (Get-FileHash -LiteralPath $InputApkPath).Hash) {
                        throw 'Embedded input APK differs from the checked component.'
                    }
                }
                $samples += 'assets/input.apk'
            }
            if ($assets -like 'assets/dexopt/*') {
                foreach ($file in 'assets/dexopt/baseline.prof','assets/dexopt/baseline.profm') {
                    if (!$archive.GetEntry($file).Length) { throw "Missing or empty $file" }
                    $samples += $file
                }
            }
            if ($assets -like 'assets/preview/*') {
                if ($Distribution) { throw 'Distribution APK contains a local SteamVR render model.' }
                $samples += 'assets/preview/station.mesh','assets/preview/station.png'
                $mesh = $archive.GetEntry('assets/preview/station.mesh')
                if (!$mesh.Length -or $mesh.Length % (3*8*4) -or !$archive.GetEntry('assets/preview/station.png').Length) {
                    throw 'Incomplete SteamVR station render model.'
                }
            }
            if (Compare-Object $samples $assets -CaseSensitive) { throw 'Unexpected APK assets.' }
        }
        if (!$archive.GetEntry('AndroidManifest.xml').Length -or !$archive.GetEntry('classes.dex').Length) { throw 'Incomplete APK.' }
        if ($items -match '\.(key|keystore|pfx|p12|dpapi|jks|py|pem|der)$') { throw 'Private or unrelated file in APK.' }
        foreach ($entry in $archive.Entries) {
            if ($entry.FullName -notlike '*.dex') { continue }
            $stream = $entry.Open()
            $memory = [IO.MemoryStream]::new()
            try {
                $stream.CopyTo($memory)
                Test-NoBuildPath $memory.ToArray() $entry.FullName
            } finally { $stream.Dispose(); $memory.Dispose() }
        }
        Write-Host "OK $Path"
    } finally { $archive.Dispose() }
}

if (($Distribution -or $AndroidOnly) -and (!$ApkPath -or !$InputApkPath)) { throw 'Supply both APKs for verification.' }
if (!$AndroidOnly) { Test-Desktop }
if ($ApkPath) { Test-AndroidApk $ApkPath }
if ($InputApkPath) { Test-AndroidApk $InputApkPath -InputComponent }
