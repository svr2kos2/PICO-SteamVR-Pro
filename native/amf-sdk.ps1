#Requires -Version 7.3
# AMD AMF v1.4.36. Fetch only the headers used by this driver and the license.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Directory, [switch]$Offline)
$ErrorActionPreference = 'Stop'
$base = 'https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/AMF/16f7d73e0b45c473e903e46981ed0b91efc4c091'
$missing = foreach ($line in Get-Content -LiteralPath "$PSScriptRoot\amf-sdk.sha256") {
    if ($line -cnotmatch '^([0-9A-F]{64})  (LICENSE\.txt|(?:components|core)/\w+\.h)$') {
        throw 'Invalid AMF SDK manifest entry.'
    }
    $hash, $name = $Matches[1], $Matches[2]
    $path = Join-Path $Directory $name
    if ((Test-Path -LiteralPath $path) -and (Get-FileHash -LiteralPath $path).Hash -eq $hash) { continue }
    if ($Offline) { throw "Missing or invalid cached AMF SDK file: $path" }
    $url = if ($name -eq 'LICENSE.txt') { "$base/$name" } else { "$base/amf/public/include/$name" }
    [PSCustomObject]@{ Path = $path; Url = $url; Hash = $hash }
}
if (!$missing) { return }
$missing | ForEach-Object -ThrottleLimit 6 -Parallel {
    $ErrorActionPreference = 'Stop'
    [IO.Directory]::CreateDirectory((Split-Path -Parent $_.Path)) | Out-Null
    $tmp = "$($_.Path).$PID.tmp"
    try {
        Invoke-WebRequest -Uri $_.Url -OutFile $tmp -MaximumRetryCount 2
        if ((Get-FileHash -LiteralPath $tmp).Hash -ne $_.Hash) { throw "Wrong SHA-256 for $($_.Path)" }
        Move-Item -LiteralPath $tmp -Destination $_.Path -Force
    } finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
    }
}
# Errors in parallel runspaces are non-terminating in the calling pipeline.
foreach ($item in $missing) {
    if ((Get-FileHash -LiteralPath $item.Path).Hash -ne $item.Hash) { throw "Invalid AMF header: $($item.Path)" }
}
