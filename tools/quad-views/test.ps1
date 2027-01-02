#Requires -Version 7.4
# Opt-in developer probe only. The Tauri preview continues to own its core.
[CmdletBinding()]
param([switch]$Headset,[switch]$Verify,[switch]$Packed,[string]$ProjectWingman,[switch]$FollowGaze,
      [ValidateSet('d3d11','d3d12','vulkan')][string]$TextureApi,[switch]$FullRect,[switch]$Timing,[switch]$GpuQueue,
      [switch]$Integration,[switch]$Float16,[switch]$SubmittedFov,
      [ValidateSet(1728,1920,2208,2592,3120,3480,4320,5184)][int]$RenderSize=2592,
      [ValidateSet(1728,1920,2208,2592,3120,3480,4320,5184)][int]$SwitchTo,
      [ValidateSet('avc','hevc')][string]$Codec='avc')
$ErrorActionPreference='Stop'
$repo=(Resolve-Path "$PSScriptRoot/../..").Path
$root="$repo/target/quad-lab"
if($GpuQueue){$Timing=$true}
if($Float16 -and !$Integration){
    throw 'Use -Float16 with -Integration -TextureApi d3d12 or vulkan and optionally -Packed.'
}
if($Integration -and (!$TextureApi -or $Timing -or $FullRect -or ($TextureApi -eq 'd3d11' -and $Float16))){
    throw 'Use -Integration with -TextureApi d3d11, d3d12 or vulkan. Float16 requires d3d12 or vulkan.'
}
if($SwitchTo -and (!$Integration -or $SwitchTo -eq $RenderSize)){
    throw 'Use -SwitchTo with -Integration and a different initial -RenderSize.'
}
if($Timing -and ($TextureApi -notin 'd3d12','vulkan' -or $FullRect)){throw 'Use -Timing with -TextureApi d3d12 or vulkan.'}
if($FullRect -and (!$TextureApi -or !$Packed)){throw 'Use -FullRect with -TextureApi and -Packed.'}
$production11=$Integration -and $TextureApi -eq 'd3d11'
if($SubmittedFov -and !$Integration){throw 'Use -SubmittedFov with -Integration.'}
if($TextureApi){
    if($Headset -or $Verify -or $ProjectWingman -or $FollowGaze){
        throw 'Texture verification requires a dedicated loopback session.'
    }
    if(!$production11){$root="$repo/target/texture-lab"}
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
$files=if($production11){'probe.exe'}elseif($TextureApi){'texture_probe.exe'}else{'layer/quad.json','layer/psvrp_quad.dll','probe.exe','verify.exe'}
if($Integration){$files=@($files)+@('verify.exe','psvrp_pro/openxr/psvrp_quad.dll','psvrp_pro/openxr/psvrp_quad.json')}
foreach($file in @('psvrp-core.exe','psvrp_pro/bin/win64/driver_psvrp_pro.dll')+$files){
    if(!(Test-Path "$root/$file")){throw "Missing $root/$file. Build the corresponding probe first."}
}
function Test-QuadVideo {
    $side=if($SwitchTo){$SwitchTo}else{$RenderSize}
    $verifyArgs=@()
    if($SubmittedFov){$verifyArgs+='--submitted-fov'}
    ffmpeg -nostdin -loglevel error -xerror -i "$log/video.$ext" -i "$log/video.right.$ext" -filter_complex 'hstack=inputs=2,scale=1024:512:flags=area' -fps_mode passthrough -f rawvideo -pix_fmt rgb24 - |
        & "$root/verify.exe" "$log/metadata.csv" $side @verifyArgs | Tee-Object "$log/verified.log"
    if($LASTEXITCODE){throw 'VID4 synchronization check failed.'}
}
function Invoke-QuadControl([Diagnostics.Process]$Process,[string]$Operation='status',$Video=$null) {
    if($Process.HasExited){throw 'Core exited.'}
    $pipe=[IO.Pipes.NamedPipeClientStream]::new('.', "PSVRP.Pro.Core.v1.$($Process.Id)",[IO.Pipes.PipeDirection]::InOut)
    try {
        $pipe.Connect(3000)
        $request=@{op=$Operation}
        if($Video){foreach($field in $Video.PSObject.Properties){$request[$field.Name]=$field.Value}}
        $bytes=[Text.Encoding]::UTF8.GetBytes(($request|ConvertTo-Json -Compress)+[char]10)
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
function Wait-QuadTracking($Process,$Run){
    # The D3D11 probe also requests a fixed frustum with a live gaze source.
    $modes=if($production11 -and !$SubmittedFov){@('gaze','fixed','gaze')}else{,'gaze'}
    $timer=[Diagnostics.Stopwatch]::StartNew()
    foreach($mode in $modes){
        while($true){
            if($Run.process.WaitForExit(50)){
                if($Run.process.ExitCode){return} # Print diagnostic output in Complete-QuadProgram.
                throw "Missing Quad Views mode: $mode"
            }
            if($timer.Elapsed.TotalSeconds -ge 20){throw "Timeout waiting for Quad Views mode: $mode"}
            if((Invoke-QuadControl $Process).stream.quad_mode -eq $mode){
                Write-Host "PC reported Quad Views mode: $mode"
                break
            }
        }
    }
}
# The first application keeps its original swapchains through CFG1/RDY1.
# Require more than a single, possibly stale, frame in each confirmed tier.
function Wait-QuadTier($Probe,[int]$Side){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    $first=$null
    while($timer.Elapsed.TotalSeconds -lt 10 -and !$Probe.process.WaitForExit(40)){
        $s=(Invoke-QuadControl $core).stream
        if($s.phase -ne 'streaming' -or $s.server_pid -ne $stream.server_pid){throw 'SteamVR or stream changed during switch.'}
        if($s.video_error){throw $s.video_error}
        if($s.active_video.render_size -eq $Side -and $s.quad_mode -eq 'gaze'){
            $first ??= $s.frames
            if($s.frames -ge $first+24){
                Write-Host "SteamVR $($s.server_pid), app $($Probe.process.Id), active R=$Side, gaze frames $first..$($s.frames)"
                return
            }
        }else{$first=$null}
    }
    throw "Missing live gaze frames at R=$Side while the original app was running."
}
function Test-QuadTier($Probe,[string]$Label,[int]$Side){
    $s=(Invoke-QuadControl $core).stream
    if($s.phase -ne 'streaming' -or $s.server_pid -ne $stream.server_pid -or $s.active_video.render_size -ne $SwitchTo){
        throw 'Expected the same SteamVR session with the new video tier.'
    }
    $density=if($Side -lt 3000){0.6}else{0.4}
    $wide=[int](8*[Math]::Round($Side*$density/8))
    $detail=[int]($Side/3)
    $views=Get-Content -LiteralPath "$log/$Label.out"
    $offset=0
    foreach($i in 0..3){
        $size=if($i -lt 2){$wide}else{$detail}
        if(!($views -contains "view=$i size=$($size)x$size offset=$offset,0")){
            throw "Unexpected OpenXR recommendation at R=$Side for view $i."
        }
        if($Packed){$offset+=$size}
    }
    $matchesForApp=Select-String -LiteralPath $logPath -Pattern "attached=\d+ api=$TextureApi .*pid=$($Probe.process.Id)\b"
    if(!$matchesForApp -or ($matchesForApp -notmatch "\brender=$Side\b")){
        throw "Expected all driver matches at R=$Side for $Label (pid $($Probe.process.Id))."
    }
    Write-Host "SteamVR $($s.server_pid), app $($Probe.process.Id), verified R=$Side, wide=$wide detail=$detail"
}
function Invoke-QuadProbe($Info,[string]$Label,[int]$Timeout){
    if($SubmittedFov){$Info.ArgumentList.Add('--submitted-fov')}
    if($SwitchTo){
        if(!$stream.dynamic_supported){throw 'Loopback did not negotiate dynamic video.'}
        $before=Start-QuadTestProcess $Info
        try{
            Wait-QuadTier $before $RenderSize
            $next=$saved.video.PSObject.Copy()
            $next.render_size=$SwitchTo
            $null=Invoke-QuadControl $core set_video $next
            Wait-QuadTier $before $SwitchTo
            Complete-QuadProgram $before 'before' $Timeout
            Test-QuadTier $before 'before' $RenderSize
        }finally{
            if(!$before.process.HasExited){$before.process.Kill()}
        }
    }
    if($production11 -and !$SubmittedFov){$Info.ArgumentList.Add('--toggle')}
    $probe=Start-QuadTestProcess $Info
    try{
        if($Integration){Wait-QuadTracking $core $probe}
        Complete-QuadProgram $probe $Label $Timeout
        if($SwitchTo){Test-QuadTier $probe $Label $SwitchTo}
    }finally{
        if(!$probe.process.HasExited){$probe.process.Kill()}
    }
}
$saved=Invoke-QuadControl $panelCore
if(!$Headset){
    cargo build --manifest-path "$repo/Cargo.toml" --locked --offline --release --example check_video
    if($LASTEXITCODE){throw 'Build check_video failed.'}
}
if ($saved.stream.phase -ne 'listening' -or (Get-Process vrserver,vrmonitor,vrcompositor -ErrorAction SilentlyContinue)){
    throw 'Requires idle PSVRP listener and SteamVR stopped.'
}
$log="$root/session-$(Get-Date -Format yyyyMMdd-HHmmssff)"
$private="$log/local"
$null=New-Item -Path "$private/openvr","$private/PSVRP-Pro" -ItemType Directory -Force
Write-Host "Log directory $log"
# Copy only the runtime path and saved video preferences. Audio stays disabled.
$paths=Get-Content "$env:LOCALAPPDATA/openvr/openvrpaths.vrpath" -Raw |ConvertFrom-Json
@{runtime=$paths.runtime}|ConvertTo-Json|Set-Content "$private/openvr/openvrpaths.vrpath" -Encoding utf8
# Only the production integration test exercises automatic registration.
$saved.video.quad_views=[bool]$Integration
if(!$Headset){
    $saved.video.render_size=$RenderSize
    $saved.video.codec=$Codec
    $saved.video.mbps=180
    $saved.video.preset=1
}
$ext=if($Codec -eq 'avc'){'h264'}else{'h265'}
@{share_inputs=$false;private_steamvr=$true}|ConvertTo-Json|Set-Content "$private/PSVRP-Pro/settings-v1.json" -Encoding utf8
@{downlink=$false;uplink=$false;device_id=$null;output_id=$null;mic_source='UNPROCESSED'}|ConvertTo-Json|Set-Content "$private/PSVRP-Pro/audio-v1.json" -Encoding utf8
$saved.video|ConvertTo-Json -Depth 5|Set-Content "$private/PSVRP-Pro/video-v1.json" -Encoding utf8
$info=[Diagnostics.ProcessStartInfo]::new("$root/psvrp-core.exe",'serve --managed')
$info.Environment['LOCALAPPDATA']=(Resolve-Path $private).Path
if($Timing){$info.Environment['PSVRP_TIMING_PROBE']='1'}
$info.RedirectStandardInput=$true
# Match the panel's managed startup. Keep the job open until the isolated core stops.
if (-not ('QuadProbeJob' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class QuadProbeJob {
    [DllImport("kernel32.dll", EntryPoint="CreateJobObjectW", ExactSpelling=true, CharSet=CharSet.Unicode, SetLastError=true)]
    public static extern SafeFileHandle Create(IntPtr attributes, string name);
    [DllImport("kernel32.dll", EntryPoint="AssignProcessToJobObject", SetLastError=true)]
    public static extern bool Assign(SafeFileHandle job, SafeProcessHandle process);
}
"@
}
$nonce=[Security.Cryptography.RandomNumberGenerator]::GetBytes(16)
$token=[Convert]::ToHexString($nonce).ToLowerInvariant()
$job=[QuadProbeJob]::Create([IntPtr]::Zero,"Local\PSVRP.Pro.Core.Job.$token")
if($job.IsInvalid){throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error())}
$null=Invoke-QuadControl $panelCore stop_stream
try{
    $null=Wait-QuadPhase $panelCore idle
    $core=Start-QuadProgram $info
    try {
        if(![QuadProbeJob]::Assign($job,$core.SafeHandle)){
            throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error())
        }
        $core.StandardInput.BaseStream.Write([byte[]](@(2)+$nonce+@(0)),0,18)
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
                if($SwitchTo){
                    $check.ArgumentList.Add('--switch')
                    $check.ArgumentList.Add($SwitchTo.ToString())
                }
                $check.ArgumentList.Add("$log/video.$ext")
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
        if($TextureApi -and !$production11){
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
            try {
                Invoke-QuadProbe $app $TextureApi $(if($Timing -or $Integration){25000}else{13000})
                Complete-QuadProgram $capture 'client' $(if($Timing){28000}else{15000})
                if($Timing){
                    node "$PSScriptRoot/texture_probe/analyze.mjs" "$log/$TextureApi.out"
                    if($LASTEXITCODE){throw 'Timing analysis failed.'}
                }
            } finally {
                Get-Content $logPath|Select-String 'PSVRP quad:|psvrp_pro:.*(swap |failed|HMD activated)'|
                    ForEach-Object Line|Set-Content "$log/driver.log"
            }
            if($Integration){
                if(!(Select-String -LiteralPath "$log/driver.log" -Pattern "attached=\d+ api=$TextureApi ")){
                    throw "No $TextureApi inset reached the production driver."
                }
                Test-QuadVideo
            }
            return
        }
        # Only the four-view test or game receives the explicit OpenXR layer.
        if(!$production11){
            $app.Environment['XR_API_LAYER_PATH']=(Resolve-Path "$root/layer").Path
            $app.Environment['XR_ENABLE_API_LAYERS']='XR_APILAYER_PSVRP_quad_views'
            $app.Environment['PSVRP_QUAD_SERVER']=$stream.server_pid.ToString()
            $app.Environment['PSVRP_QUAD_TRACE']="$log/views.log"
            $app.Environment['PSVRP_QUAD_FOLLOW_GAZE']=if($FollowGaze){'1'}else{'0'}
        }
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
            Invoke-QuadProbe $app 'xr' 41000
        }
        if(!$Headset){Complete-QuadProgram $capture 'client' 15000}
        $lines=Get-Content $logPath|Select-String 'PSVRP quad:|psvrp_pro:.*(swap |failed|HMD activated)'|ForEach-Object Line
        $lines|Set-Content "$log/driver.log"
        if(!($lines -match 'PSVRP quad: attached=')){throw 'No raw insets reached Direct Mode.'}
        $lines|Where-Object {$_ -match 'PSVRP quad: attached='}|Select-Object -Last 1
    }finally{
        try{
            if(!$core.HasExited){
                try {
                    $null=Invoke-QuadControl $core stop_stream
                    $null=Wait-QuadPhase $core idle 25
                } finally {
                    $null=Invoke-QuadControl $core panel_owner ([pscustomobject]@{nonce=$token;action='stop'})
                }
            }
        }finally{
            $core.StandardInput.Close()
            if(!$core.WaitForExit(12000)){$core.Kill();$core.WaitForExit()}
            $core.StandardError.ReadToEnd()|Set-Content "$log/core.log"
        }
    }
}finally{
    $job.Dispose()
    if(!$panelCore.HasExited -and (Invoke-QuadControl $panelCore).stream.phase -eq 'idle'){
        $null=Invoke-QuadControl $panelCore start_stream
        $null=Wait-QuadPhase $panelCore listening
        Write-Host 'Preview listener restored.'
    }
}
if($Verify -or $production11){Test-QuadVideo}
