[CmdletBinding()]
param(
    [switch]$Offline,
    [switch]$LegendPlus,
    [switch]$Release,
    [ValidateRange(1, 65535)][int]$ProbePort = 37695,
    [ValidateRange(1, 65535)][int]$AudioProbePort,
    [switch]$ProbeOnly
)

$ErrorActionPreference = 'Stop'

# Use the caller's toolchain or a standard Studio installation. Keep all
# environment overrides local, including when invoked via another .ps1 file.
$oldJava = $env:JAVA_HOME
$oldSdk = $env:ANDROID_HOME
try {
    if (!$env:JAVA_HOME) { $env:JAVA_HOME = Join-Path $env:ProgramFiles 'Android\Android Studio\jbr' }
    if (!$env:ANDROID_HOME) { $env:ANDROID_HOME = Join-Path $env:LOCALAPPDATA 'Android\Sdk' }
    if (!(Test-Path -LiteralPath "$env:JAVA_HOME\bin\javac.exe")) { throw 'Set JAVA_HOME to a JDK 21 installation.' }
    if (!(Test-Path -LiteralPath "$env:ANDROID_HOME\platforms\android-35\android.jar")) {
        throw 'Set ANDROID_HOME to an Android SDK containing platform 35.'
    }

    $gradleHome = if ($env:GRADLE_USER_HOME) { $env:GRADLE_USER_HOME } else { Join-Path $HOME '.gradle' }
    $gradle = if ($env:GRADLE_HOME) {
        Join-Path $env:GRADLE_HOME 'bin\gradle.bat'
    } else {
        Get-ChildItem -Path "$gradleHome\wrapper\dists\gradle-8.13-bin\*\gradle-8.13\bin\gradle.bat" -File -ErrorAction SilentlyContinue |
            Select-Object -ExpandProperty FullName -First 1
    }
    if (!$gradle) { $gradle = Get-Command gradle.bat -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -First 1 }
    if (!$gradle -or !(Test-Path -LiteralPath $gradle)) {
        throw 'Install Gradle 8.13 and set GRADLE_HOME to its extracted directory.'
    }

    $variant = if ($Release) { 'Release' } else { 'Debug' }
    $options = @('-p', $PSScriptRoot, '--console=plain')
    if ($Offline) { $options += '--offline' }
    if ($LegendPlus) { $options += '-PlegendPlus=true' }
    if (!$ProbeOnly) {
        & $gradle @options "test$($variant)UnitTest" "assemble$variant"
        if ($LASTEXITCODE) { throw 'Headset tests or APK build failed.' }
        $output = Join-Path $PSScriptRoot "build\outputs\apk\$variant"
        $meta = Get-Content -LiteralPath (Join-Path $output 'output-metadata.json') -Raw | ConvertFrom-Json
        $appId = if ($LegendPlus) { 'dev.svr2k.psvrp.legend' } else { 'dev.svr2k.psvrp.headset' }
        if ($meta.applicationId -ne $appId -or $meta.elements.Count -ne 1) {
            throw 'Expected one PSVRP headset APK.'
        }
        $apk = Join-Path $output $meta.elements[0].outputFile
        $archive = [IO.Compression.ZipFile]::OpenRead($apk)
        try {
            foreach ($name in 'libopenxr_loader.so','libpsvrp_headset.so') {
                $entry = $archive.GetEntry("lib/arm64-v8a/$name")
                if (!$entry -or !$entry.Length) { throw "Missing arm64 OpenXR library $name" }
            }
        } finally { $archive.Dispose() }
        Get-FileHash -LiteralPath $apk -Algorithm SHA256
    }
    $probes = @()
    if ($PSBoundParameters.ContainsKey('ProbePort') -or ($ProbeOnly -and !$AudioProbePort)) {
        $probes += "-PprobePort=$ProbePort"
    }
    if ($AudioProbePort) { $probes += "-PaudioProbePort=$AudioProbePort" }
    if ($probes.Count -gt 0) {
        & $gradle @options "test$($variant)UnitTest" @probes
        if ($LASTEXITCODE) { throw 'Headset TCP probe failed.' }
    }
} finally {
    $env:JAVA_HOME = $oldJava
    $env:ANDROID_HOME = $oldSdk
}
