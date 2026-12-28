#Requires -Version 7.4
# Opt-in developer probe only. The Tauri preview continues to own its core.
[CmdletBinding()]
param([switch]$Headset,[switch]$Verify,[switch]$Packed,[string]$ProjectWingman,[switch]$FollowGaze,
      [ValidateSet('d3d11','d3d12','vulkan')][string]$TextureApi,[switch]$FullRect,[switch]$Timing,[switch]$GpuQueue,
      [switch]$Integration,[switch]$Float16)
$ErrorActionPreference='Stop'
$repo=(Resolve-Path "$PSScriptRoot/../..").Path
$root="$repo/target/quad-lab"
if($GpuQueue){$Timing=$true}
if($Float16 -and !$Integration){
    throw 'Use -Float16 with -Integration -TextureApi d3d12 or vulkan and optionally -Packed.'
}
if($Integration -and ($TextureApi -notin 'd3d12','vulkan' -or $Timing -or $FullRect)){
    throw 'Use -Integration with -TextureApi d3d12 or vulkan and optionally -Packed.'
}
if($Timing -and ($TextureApi -notin 'd3d12','vulkan' -or $FullRect)){throw 'Use -Timing with -TextureApi d3d12 or vulkan.'}
if($FullRect -and (!$TextureApi -or !$Packed)){throw 'Use -FullRect with -TextureApi and -Packed.'}
if($TextureApi){
    if($Headset -or $Verify -or $ProjectWingman -or $FollowGaze){
        throw 'Texture verification requires a dedicated loopback session.'
    }
    $root="$repo/target/texture-lab"
    if($Integration){$root="$root/production"}
    $TextureApi=$TextureApi.ToLowerInvariant()
}
$preview=(Resolve-Path "$repo/dist/psvrp-core.exe").Path
$panelCore=Get-Process -Name psvrp-core | Where-Object Path -eq $preview
if(@($panelCore).Count -ne 1){throw 'Start dist\PSVRP.exe first.'}
if($Headset -and $Verify){throw 'Verification requires loopback capture.'}
if($Integration){$null=Get-Command ffmpeg -CommandType Application}
if($FollowGaze -and !$ProjectWingman){throw 'Use -FollowGaze with -Headset -ProjectWingman <path>.'}
if($ProjectWingman){
    if(!$Headset -or $Packed){throw 'Use -Headset -ProjectWingman <path to ProjectWingman.exe> alone.'}
    $launcher=Get-Item -LiteralPath $ProjectWingman
    $shipping=Join-Path $launcher.DirectoryName 'ProjectWingman/Binaries/Win64/ProjectWingman-Win64-Shipping.exe'
    if($launcher.Name -ne 'ProjectWingman.exe' -or !(Test-Path -LiteralPath $shipping -PathType Leaf)){
        throw 'Expected the installed ProjectWingman.exe launcher.'
    }
    if(Get-Process -Name ProjectWingman,ProjectWingman-Win64-Shipping -ErrorAction SilentlyContinue){
        throw 'Exit Project Wingman before testing.'
    }
}
if($Verify){$null=Get-Command ffmpeg -CommandType Application}
$files=if($TextureApi){'texture_probe.exe'}else{'layer/quad.json','layer/psvrp_quad.dll','probe.exe','verify.exe'}
if($Integration){$files=@($files)+@('verify.exe','psvrp_pro/openxr/psvrp_quad.dll','psvrp_pro/openxr/psvrp_quad.json')}
foreach($file in @('psvrp-core.exe','psvrp_pro/bin/win64/driver_psvrp_pro.dll')+$files){
    if(!(Test-Path "$root/$file")){throw "Missing $root/$file. Build the corresponding probe first."}
}
function Invoke-QuadControl([Diagnostics.Process]$Process,[string]$Operation='status') {
    if($Process.HasExited){throw 'Core exited.'}
    $pipe=[IO.Pipes.NamedPipeClientStream]::new('.', "PSVRP.Pro.Core.v1.$($Process.Id)",[IO.Pipes.PipeDirection]::InOut)
    try {
        $pipe.Connect(3000)
        $bytes=[Text.Encoding]::UTF8.GetBytes((@{op=$Operation}|ConvertTo-Json -Compress)+[char]10)
        $pipe.Write($bytes,0,$bytes.Length)
        $pipe.Flush()
        $reader=[IO.StreamReader]::new($pipe)
        $reply=$reader.ReadLineAsync().WaitAsync([TimeSpan]::FromSeconds(5)).GetAwaiter().GetResult()|ConvertFrom-Json
        if(!$reply.ok){throw $reply.error}
        $reply.status
    } finally {$pipe.Dispose()}
}
function Wait-QuadPhase([Diagnostics.Process]$Process,[string]$Phase,[int]$Seconds=20){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        $s=(Invoke-QuadControl $Process).stream
        if($s.phase -eq $Phase){return $s}
        if($s.error){throw $s.error}
        Start-Sleep -Milliseconds 180
    }while($timer.Elapsed.TotalSeconds -lt $Seconds)
    throw "Expected $Phase, got $($s.phase)"
}
function Start-QuadProgram([Diagnostics.ProcessStartInfo]$Info){
    $Info.CreateNoWindow=$true
    $Info.UseShellExecute=$false
    $Info.RedirectStandardOutput=$true
    $Info.RedirectStandardError=$true
    [Diagnostics.Process]::Start($Info)
}
function Complete-QuadProgram($Run,[string]$Label,[int]$Timeout){
    $p=$Run.process
    if(!$p.WaitForExit($Timeout)){throw "$Label timeout"}
    $stdout=$Run.stdout.GetAwaiter().GetResult()
    $stderr=$Run.stderr.GetAwaiter().GetResult()
    Set-Content -LiteralPath "$log/$Label.out" -Value $stdout -Encoding utf8
    Set-Content -LiteralPath "$log/$Label.err" -Value $stderr -Encoding utf8
    $stdout -split '\r?\n'|Where-Object {$_ -and $_ -notmatch '^(frame=|APP |PRESENT )'}|ForEach-Object {Write-Host $_}
    if($stderr){Write-Host $stderr}
    if($p.ExitCode){throw "$Label failed ($($p.ExitCode))"}
}
function Start-QuadTestProcess([Diagnostics.ProcessStartInfo]$Info){
    $p=Start-QuadProgram $Info
    @{process=$p;stdout=$p.StandardOutput.ReadToEndAsync();stderr=$p.StandardError.ReadToEndAsync()}
}
$saved=Invoke-QuadControl $panelCore
if($saved.video.legend_plus){
    throw 'The Quad Views streaming fixture requires the legacy HEVC host. This listener uses VID4 AADT. Use native/build-driver.ps1 -TestGpu for offline Quad Views checks.'
}
if(!$Headset){
    cargo build --manifest-path "$repo/Cargo.toml" --locked --offline --release --example check_video
    if($LASTEXITCODE){throw 'Build check_video failed.'}
}
if ($saved.stream.phase -ne 'listening' -or ($saved.uplink -and !$TextureApi) -or (Get-Process vrserver,vrmonitor,vrcompositor -ErrorAction SilentlyContinue)){
    throw 'Requires idle PSVRP listener, microphone off and SteamVR stopped.'
}
if(!$TextureApi -and !$saved.video.foveated){throw 'Enable and save foveated encoding before testing.'}
$log="$root/session-$(Get-Date -Format yyyyMMdd-HHmmssff)"
$private="$log/local"
$null=New-Item -Path "$private/openvr","$private/PSVRP-Pro" -ItemType Directory -Force
Write-Host "Log directory $log"
# Copy only the runtime path and saved video preferences. Audio stays disabled.
$paths=Get-Content "$env:LOCALAPPDATA/openvr/openvrpaths.vrpath" -Raw |ConvertFrom-Json
@{runtime=$paths.runtime}|ConvertTo-Json|Set-Content "$private/openvr/openvrpaths.vrpath" -Encoding utf8
# Only the production integration test exercises automatic registration.
$saved.video.quad_views=[bool]$Integration
if($TextureApi){
    # Ignore the desktop's saved profile. The loopback client uses PSP2 and
    # the private host must also decline audio for any other connection.
    $saved.video.foveated=$true
    $saved.video.scale=if($Integration){100}else{50}
    $saved.video.outer=33
    $saved.video.inner=100
    @{downlink=$false;uplink=$false;device_id=$null}|ConvertTo-Json|Set-Content "$private/PSVRP-Pro/audio-v1.json" -Encoding utf8
}
$saved.video|ConvertTo-Json -Depth 5|Set-Content "$private/PSVRP-Pro/video-v1.json" -Encoding utf8
$info=[Diagnostics.ProcessStartInfo]::new("$root/psvrp-core.exe",'serve --managed')
$info.Environment['LOCALAPPDATA']=(Resolve-Path $private).Path
if($Timing){$info.Environment['PSVRP_TIMING_PROBE']='1'}
$info.RedirectStandardInput=$true
$null=Invoke-QuadControl $panelCore stop_stream
try{
    $null=Wait-QuadPhase $panelCore idle
    $core=Start-QuadProgram $info
    try {
        $core.StandardInput.BaseStream.WriteByte(1)
        $core.StandardInput.BaseStream.Flush()
        $ready=$core.StandardOutput.ReadLineAsync().WaitAsync([TimeSpan]::FromSeconds(6)).GetAwaiter().GetResult()
        if($ready -notlike 'READY *'){throw 'Test core did not start.'}
        $listening=Wait-QuadPhase $core listening
        if($Headset){
            Write-Host "Connect the headset to $($listening.address)."
        }else{
            $check=[Diagnostics.ProcessStartInfo]::new("$repo/target/release/examples/check_video.exe")
            if($Timing){$check.ArgumentList.Add('--timing')}
            else {
                $check.ArgumentList.Add("$log/video.h265")
                $check.ArgumentList.Add("$log/metadata.csv")
            }
            $capture=Start-QuadTestProcess $check
        }
        $stream=Wait-QuadPhase $core streaming $(if($Headset){100}else{32})
        if(!$Headset -and $stream.peer -ne '127.0.0.1'){throw 'Unexpected non-loopback connection.'}
        $run=(Get-ChildItem "$private/PSVRP-Pro/steamvr" -Directory -Filter 'run-*'|Select-Object -First 1).FullName
        $registry="$run/openvrpaths.vrpath"
        $runtime=(Get-Content $registry -Raw|ConvertFrom-Json).runtime[0]
        $logPath="$run/logs/vrserver.txt"
        if(!(Select-String -LiteralPath $logPath -SimpleMatch 'PSVRP quad: D3D11 texture sets enabled')){
            throw 'Experimental HMD did not activate.'
        }
        $app=[Diagnostics.ProcessStartInfo]::new("$root/probe.exe")
        $app.Environment['VR_PATHREG_OVERRIDE']=$registry
        $app.Environment['VR_CONFIG_PATH']=(Get-Content $registry -Raw|ConvertFrom-Json).config[0]
        $app.Environment['VR_LOG_PATH']="$run/logs"
        $app.Environment['VR_OVERRIDE']=$runtime
        if($TextureApi){
            # Only integration uses the automatic layer. All texture tests use loopback.
            $app.FileName="$root/texture_probe.exe"
            if($Integration){$app.Environment['PSVRP_QUAD_INTEGRATION']='1'}
            if($Timing){$app.Environment['PSVRP_TIMING_PROBE']='1'}
            if($GpuQueue){$app.Environment['PSVRP_TIMING_QUEUE']='1'}
            $app.ArgumentList.Add("$runtime/bin/win64/openxr_loader.dll")
            $app.ArgumentList.Add($stream.server_pid.ToString())
            $app.ArgumentList.Add($TextureApi)
            if($FullRect){$app.ArgumentList.Add('--full-rect')}
            elseif($Packed){$app.ArgumentList.Add('--packed')}
            if($Float16){$app.ArgumentList.Add('--float16')}
            $probe=Start-QuadTestProcess $app
            try {
                Complete-QuadProgram $probe $TextureApi $(if($Timing -or $Integration){25000}else{13000})
                Complete-QuadProgram $capture 'client' $(if($Timing){28000}else{15000})
                if($Timing){
                    node "$PSScriptRoot/texture_probe/analyze.mjs" "$log/$TextureApi.out"
                    if($LASTEXITCODE){throw 'Timing analysis failed.'}
                }
            } finally {
                if(!$probe.process.HasExited){$probe.process.Kill()}
                Get-Content $logPath|Select-String 'PSVRP quad:|psvrp_pro:.*(swap |failed|HMD activated)'|
                    ForEach-Object Line|Set-Content "$log/driver.log"
            }
            if($Integration){
                if(!(Select-String -LiteralPath "$log/driver.log" -Pattern "attached=\d+ api=$TextureApi ")){
                    throw "No $TextureApi inset reached the production driver."
                }
                ffmpeg -loglevel error -i "$log/video.h265" -f rawvideo -pix_fmt rgb24 - |
                    & "$root/verify.exe" "$log/metadata.csv" | Tee-Object "$log/verified.log"
                if($LASTEXITCODE){throw 'HEVC synchronization check failed.'}
            }
            return
        }
        # Only the four-view test or game receives the explicit OpenXR layer.
        $app.Environment['XR_API_LAYER_PATH']=(Resolve-Path "$root/layer").Path
        $app.Environment['XR_ENABLE_API_LAYERS']='XR_APILAYER_PSVRP_quad_views'
        $app.Environment['PSVRP_QUAD_SERVER']=$stream.server_pid.ToString()
        $app.Environment['PSVRP_QUAD_TRACE']="$log/views.log"
        $app.Environment['PSVRP_QUAD_FOLLOW_GAZE']=if($FollowGaze){'1'}else{'0'}
        if($ProjectWingman){
            $app.FileName=$launcher.FullName
            $app.WorkingDirectory=$launcher.DirectoryName
            $app.UseShellExecute=$false
            $gameDir=New-Item -ItemType Directory -Path "$log/game"
            foreach($arg in '-vr','-hmd=OpenXR','-nosound','-NoSplash','-NoStartupMovies','-NoMovies',
                             '-NoSaveConfig',"-UserDir=$($gameDir.FullName)",'-unattended'){
                $app.ArgumentList.Add($arg)
            }
            Write-Host 'Project Wingman uses a temporary profile. Quit the game to finish the test.'
            $game=[Diagnostics.Process]::Start($app)
            while(!$game.WaitForExit(1000)){
                if((Invoke-QuadControl $core).stream.phase -ne 'streaming'){throw 'Headset disconnected.'}
            }
            if($game.ExitCode){throw "Project Wingman exited with $($game.ExitCode)."}
            if(!(Select-String -LiteralPath "$log/views.log" -Pattern 'xrEndFrame projections=\d+ views=4 ')){
                throw 'Game did not submit four views.'
            }
            if($FollowGaze){
                $last=Get-Content -LiteralPath "$log/views.log" | Where-Object {$_ -match 'insets published='} | Select-Object -Last 1
                if($last){Write-Host $last}
                if(!$last -or $last -notmatch 'changes_left=[1-9]\d* changes_right=[1-9]\d*'){
                    Write-Warning 'No movement confirmed in both insets. Check headset gaze permission and try looking around.'
                }
            }
        }else{
            $app.ArgumentList.Add("$runtime/bin/win64/openxr_loader.dll")
            if($Headset){$app.ArgumentList.Add('--headset')}
            if($Packed){$app.ArgumentList.Add('--packed')}
            $probe=Start-QuadTestProcess $app
            Complete-QuadProgram $probe 'xr' 41000
        }
        if(!$Headset){Complete-QuadProgram $capture 'client' 15000}
        $lines=Get-Content $logPath|Select-String 'PSVRP quad:|psvrp_pro:.*(swap |failed|HMD activated)'|ForEach-Object Line
        $lines|Set-Content "$log/driver.log"
        if(!($lines -match 'PSVRP quad: attached=')){throw 'No raw insets reached Direct Mode.'}
        $lines|Where-Object {$_ -match 'PSVRP quad: attached='}|Select-Object -Last 1
    }finally{
        try{
            if(!$core.HasExited){
                $null=Invoke-QuadControl $core stop_stream
                $null=Wait-QuadPhase $core idle 25
            }
        }finally{
            $core.StandardInput.Close()
            if($core.WaitForExit(12000)){$core.StandardError.ReadToEnd()|Set-Content "$log/core.log"}
        }
    }
}finally{
    if(!$panelCore.HasExited -and (Invoke-QuadControl $panelCore).stream.phase -eq 'idle'){
        $null=Invoke-QuadControl $panelCore start_stream
        $null=Wait-QuadPhase $panelCore listening
        Write-Host 'Preview listener restored.'
    }
}
if($Verify){
    ffmpeg -loglevel error -i "$log/video.h265" -f rawvideo -pix_fmt rgb24 - |
        & "$root/verify.exe" "$log/metadata.csv" | Tee-Object "$log/verified.log"
    if($LASTEXITCODE){throw 'HEVC synchronization check failed.'}
}
