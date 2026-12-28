function Get-SceneSdkFiles([string]$Cache, [string]$Source, [hashtable]$Files) {
    [IO.Directory]::CreateDirectory($Cache) | Out-Null
    foreach ($file in $Files.Keys) {
        $path=Join-Path $Cache (Split-Path -Leaf $file)
        if ((Test-Path -LiteralPath $path) -and (Get-FileHash -LiteralPath $path).Hash -eq $Files[$file]) { continue }
        if ($Offline) { throw "Missing or invalid cached SDK file: $path" }
        $tmp="$path.$PID.tmp"
        try {
            Invoke-WebRequest -Uri "https://raw.githubusercontent.com/$Source/$file" -OutFile $tmp
            if ((Get-FileHash -LiteralPath $tmp).Hash -ne $Files[$file]) { throw "Wrong SHA-256: $file" }
            Move-Item -LiteralPath $tmp -Destination $path -Force
        } finally {
            if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
        }
    }
}
function Get-OpenVrSdk([string]$sdk) {
    Get-SceneSdkFiles $sdk 'ValveSoftware/openvr/v2.18.4' @{
        'headers/openvr.h'='8A60C7FCA0541B5819DA9B0ECDBAEC9CB99A471887B652B62F034B96746B5FA9'
        'lib/win64/openvr_api.lib'='A0BF57C5920F569E8D21AB3E5BC95BAC4B73E2016217F8B5B93495A2A7197BBB'
        'bin/win64/openvr_api.dll'='5D2AB20DB40A68D5042AE52B1CAAEABE55E9DF09FFE9445AE07E1A3969EF7135'
        'LICENSE'='F56FF606104D4EF18E617921A75C73AD73B5A1A1D70C69590C29DE16919E04AD'
    }
}
