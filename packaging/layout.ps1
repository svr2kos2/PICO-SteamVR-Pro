# Explicit local build outputs. Never follow links or copy a whole SDK tree.
$previewFiles = [ordered]@{
    'psvrp-core.exe' = 'target\release\psvrp-core.exe'
    'PSVRP.exe' = 'pc\panel\src-tauri\target\release\PSVRP.exe'
}
$previewDirs = @('psvrp_pro','psvrp_pro\bin','psvrp_pro\bin\win64','psvrp_pro\resources','psvrp_pro\resources\settings')
$previewDirs += 'psvrp_pro\openxr'
$previewDirs += 'psvrp_lighthouse','psvrp_lighthouse\bin','psvrp_lighthouse\bin\win64','psvrp_lighthouse\resources','psvrp_lighthouse\resources\settings'
foreach ($name in 'alignment-agent.exe','psvrp-dashboard.exe','openvr_api.dll','OpenVR-LICENSE.txt','driver.vrdrivermanifest','resources\settings\default.vrsettings','bin\win64\driver_psvrp_lighthouse.dll') {
    $previewFiles["psvrp_lighthouse\$name"]="target\native\psvrp_lighthouse\$name"
}
$previewDirs += 'psvrp_pro\resources\input','psvrp_pro\resources\rendermodels','psvrp_pro\resources\rendermodels\psvrp_pro_hidden'
foreach ($name in 'hmd_profile','laser','left_profile','menu','right_profile','left_vrchat','right_vrchat') {
    $previewFiles["psvrp_pro\resources\input\$name.json"]="target\native\psvrp_pro\resources\input\$name.json"
}
foreach ($name in 'psvrp_pro_hidden.obj','hidden.mtl','hidden.png') {
    $previewFiles["psvrp_pro\resources\rendermodels\psvrp_pro_hidden\$name"]="target\native\psvrp_pro\resources\rendermodels\psvrp_pro_hidden\$name"
}
foreach ($name in 'psvrp_quad.dll','psvrp_quad.json') {
    $previewFiles["psvrp_pro\openxr\$name"]="target\native\psvrp_pro\openxr\$name"
}
foreach ($name in 'driver.vrdrivermanifest','resources\settings\default.vrsettings','bin\win64\driver_psvrp_pro.dll','OpenVR-LICENSE.txt','NVENC-header-LICENSE.txt','AMF-header-LICENSE.txt') {
    $previewFiles["psvrp_pro\$name"]="target\native\psvrp_pro\$name"
}

function Test-PreviewTree([string]$Folder, [switch]$Preflight) {
    $base=Get-Item -LiteralPath $Folder -Force
    if (!$base.PSIsContainer -or ($base.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Expected a regular directory at $Folder."
    }
    $seen=0
    foreach ($dir in (@('') + $previewDirs)) {
        $path=Join-Path $base.FullName $dir
        if (!(Test-Path -LiteralPath $path -PathType Container)) { continue }
        foreach ($item in Get-ChildItem -LiteralPath $path -Force) {
            $name=[IO.Path]::GetRelativePath($base.FullName,$item.FullName)
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                ($item.PSIsContainer -and $name -cnotin $previewDirs) -or
                (!$item.PSIsContainer -and $name -cnotin $previewFiles.Keys)) {
                throw "Unexpected item in preview directory: $name"
            }
            if ($item.PSIsContainer) { continue }
            $seen++
            if ($Preflight) {
                try { [IO.File]::Open($item.FullName, 'Open', 'ReadWrite', 'None').Dispose() }
                catch { throw "Cannot update $name. Quit PSVRP and its SteamVR session. $($_.Exception.Message)" }
            }
        }
    }
    if (!$Preflight -and $seen -ne $previewFiles.Count) { throw 'Missing desktop files or SteamVR driver.' }
}
