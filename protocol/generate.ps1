#Requires -Version 7.3
# Only for regenerating reference data. Builds use the checked-in packets.
$ErrorActionPreference = 'Stop'
$dir = Join-Path $PSScriptRoot 'fixtures'
[IO.Directory]::CreateDirectory($dir) | Out-Null
function Write-Packet([string] $Name, [byte[]] $Bytes) {
    $hex = [Convert]::ToHexString($Bytes).ToLowerInvariant()
    $lines = for ($i = 0; $i -lt $hex.Length; $i += 64) {
        $hex.Substring($i, [Math]::Min(64, $hex.Length - $i))
    }
    [IO.File]::WriteAllText((Join-Path $dir "$Name.hex"), ($lines -join [char]10) + [char]10)
}
function ConvertTo-NetworkBytes($Value) {
    [byte[]]$b = [BitConverter]::GetBytes($Value)
    if ([BitConverter]::IsLittleEndian) { [Array]::Reverse($b) }
    $b
}
function Get-Floats([float[]] $Values) {
    foreach ($v in $Values) { ConvertTo-NetworkBytes $v }
}
function Get-Ints([int[]] $Values) {
    foreach ($v in $Values) { ConvertTo-NetworkBytes $v }
}

$source = Join-Path ([IO.Path]::GetTempPath()) ("psvrp-"+[guid]::NewGuid().ToString('N')+".h265")
try {
    # One independent stereo access unit. Left eye blue, right eye orange.
    & ffmpeg -nostdin -hide_banner -loglevel error -f lavfi -i 'color=0x19486A:s=3840x1776:r=90,drawbox=x=1920:y=0:w=1920:h=1776:color=0xCD6332:t=fill' -frames:v 1 -c:v libx265 -preset ultrafast -x265-params 'log-level=error:info=0:pools=2:frame-threads=1:repeat-headers=1' -f hevc $source
    if ($LASTEXITCODE -ne 0) { throw 'HEVC reference generation failed' }
    $video = [IO.File]::ReadAllBytes($source)
} finally {
    if (Test-Path -LiteralPath $source) { Remove-Item -LiteralPath $source }
}
$raw = [byte[]]::new(1920 * 888 * 2)
$raw[0] = 255
$stream = [IO.MemoryStream]::new()
$z = [IO.Compression.ZLibStream]::new($stream, [IO.Compression.CompressionLevel]::Optimal, $true)
try { $z.Write($raw,0,$raw.Length) } finally { $z.Dispose() }
$aux = $stream.ToArray()
$stream.Dispose()
$ascii = [Text.Encoding]::ASCII
$pose = [byte[]]@(
    ConvertTo-NetworkBytes 1L
    ConvertTo-NetworkBytes 1000000000L
)
$location = [byte[]](Get-Floats @(0,1.6,0, 0,0,0,1, 0.064))
Write-Packet pvs9 @(
    $ascii.GetBytes('PVS9')
    foreach ($v in 3840,1776,90,2) { ConvertTo-NetworkBytes ([int16]$v) }
    Get-Floats @(0,0.064)
    Get-Ints @(0)
)
Write-Packet xrf2 @(
    $ascii.GetBytes('XRF2')
    foreach ($x in -0.032,0.032) { Get-Floats @(-1,1,1,-1, $x,0,0, 0,0,0,1) }
)
Write-Packet pos1 ($ascii.GetBytes('POS1') + $pose + $location)
# PSPI/J. Serial 7 selects rotation, AI and crown. The sample acknowledges
# that request after a quarter turn counter-clockwise with the crown held.
Write-Packet xhc1 @(
    $ascii.GetBytes('XHC1')
    Get-Ints @((7 -shl 6) -bor 19)
)
Write-Packet xhi1 @(
    $ascii.GetBytes('XHI1')
    Get-Ints @(0x327, 11, 3)
    ConvertTo-NetworkBytes (-1257L)
    ConvertTo-NetworkBytes 42L
    Get-Ints @(1, 2, 0, 0, 0x0007d303)
)
# PSPK/L. The home-menu setting is independent of the original five options.
Write-Packet xhc2 @(
    $ascii.GetBytes('XHC2')
    Get-Ints @((7 -shl 6) -bor 35)
)
Write-Packet xhi2 @(
    $ascii.GetBytes('XHI2')
    Get-Ints @(0x327, 11, 3)
    ConvertTo-NetworkBytes (-1257L)
    ConvertTo-NetworkBytes 42L
    Get-Ints @(1, 2, 0, 0, 0x0007d303, 0x3d55)
    [byte[]](1..16)
)
Write-Packet frm9 @(
    $ascii.GetBytes('FRM9')
    ConvertTo-NetworkBytes 1L
    $pose
    Get-Ints @($video.Length)
    $location
    Get-Ints @(0,0, 0,0, 1440,1332,1440,1332, 256, 0,0,0,0, 0,$aux.Length)
    $aux
    $video
)
