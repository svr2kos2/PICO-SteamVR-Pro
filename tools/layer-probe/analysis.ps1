#Requires -Version 7.4
<#
.SYNOPSIS
Measure the layer probe chart in one or more Windows PNG captures.
.EXAMPLE
.\analysis.ps1 -Path @('base.png','layers.png') | ConvertTo-Json -Depth 6
.EXAMPLE
(Get-ChildItem *.png | .\analysis.ps1) | Select-Object Path,Valid,Reason,ScaleX,Nyquist
.NOTES
The fit uses PNG code values. Compare against the low band and a matched
single-layer control. A resolved pattern in a mirror proves nothing about
the final physical display. Pixel coordinates start at the upper left edge.

Valid checks marker geometry and the 3-cycle reference. ModeId decodes the
ticks above the chart and may be null if that region is cropped or unclear.
ScaleX and ScaleY give local pixels per tangent-plane unit at chart center.
Each band's Contrast is fitted sinusoid amplitude divided by mean brightness.
PhaseDeg uses cos(2*pi*f*q.x + phase). RmsContrast includes off-frequency
energy. Reject bands with Resolvable=false even if R2 is high, since a
sampled alias can fit the expected frequency exactly.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position=0, ValueFromPipeline, ValueFromPipelineByPropertyName)]
    [Alias('FullName')]
    [string[]] $Path
)

begin {
    $ErrorActionPreference = 'Stop'
    if (-not ('Psvrp.LayerChart' -as [type])) {
        Add-Type -Path (Join-Path $PSScriptRoot 'analysis.cs')
    }
}
process {
    foreach ($file in $Path) {
        $bmp = $null
        try {
            $source = (Resolve-Path -LiteralPath $file).ProviderPath
            $bmp = [Drawing.Bitmap]::new($source)
            $box = [Drawing.Rectangle]::new(0, 0, $bmp.Width, $bmp.Height)
            $locked = $bmp.LockBits($box, [Drawing.Imaging.ImageLockMode]::ReadOnly,
                [Drawing.Imaging.PixelFormat]::Format24bppRgb)
            try {
                $stride = [Math]::Abs($locked.Stride)
                $pixels = [byte[]]::new($stride * $bmp.Height)
                if ($locked.Stride -gt 0) {
                    [Runtime.InteropServices.Marshal]::Copy($locked.Scan0, $pixels, 0, $pixels.Length)
                } else {
                    for ($row = 0; $row -lt $bmp.Height; $row++) {
                        $ptr = [IntPtr]::Add($locked.Scan0, $row * $locked.Stride)
                        [Runtime.InteropServices.Marshal]::Copy($ptr, $pixels, $row * $stride, $stride)
                    }
                }
            } finally {
                $bmp.UnlockBits($locked)
            }
            [Psvrp.LayerChart]::Measure($source, $bmp.Width, $bmp.Height, $stride, $pixels)
        } catch {
            [Psvrp.LayerChart]::Failure($file, $_.Exception.GetBaseException().Message)
        } finally {
            if ($null -ne $bmp) { $bmp.Dispose() }
        }
    }
}
