<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { msg } from "./i18n.ts";
  import { CircleAlert, Eye, Focus, Gauge, ScanLine } from "@lucide/svelte";
  import Help from "./Help.svelte";
  import {
    applyingVideo, codecs, encoderPresets, gazeStatus, maxMbps, minMbps, picture, qualityLevels,
    type Snapshot, type Video,
  } from "./model";

  let {
    video, core, videoError, edit, commit,
  }: {
    video: Video;
    core: Snapshot;
    videoError: string;
    edit: (next: Video) => void;
    commit: () => void;
  } = $props();

  const stream = $derived(core.stream);
  const active = $derived(stream?.active_video);
  const level = $derived(qualityLevels.findIndex(q => q.size === video.render_size));
  const quality = $derived(qualityLevels[level]);
  const current = $derived(qualityLevels.find(q => q.size === active?.render_size));
  const preview = $derived(picture(quality, stream?.hfov_deg));
  const live = $derived(current ? picture(current, stream?.hfov_deg) : preview);
  const error = $derived(videoError || stream?.video_error);
  const applying = $derived(applyingVideo(core));
  const quadPending = $derived(active && active.quad_views !== video.quad_views);
  const encoderPending = $derived(active && (active.encoder ?? "auto") !== (video.encoder ?? "auto"));
  const fallback = $derived(core.phase === "streaming" && active?.codec === "avc" &&
    !stream?.hevc_supported && video.codec === "hevc");

  function editQuality(index: number) {
    const { size, outer } = qualityLevels[index];
    edit({ ...video, render_size: size, outer });
  }

  function editRate(mbps: number) {
    edit({ ...video, mbps });
  }

  function selectOption(choice: Pick<Video, "codec"> | Pick<Video, "preset"> | Pick<Video, "quad_views"> | Pick<Video, "encoder">) {
    edit({ ...video, ...choice });
    commit();
  }
</script>

<section class="metrics" aria-label={active ? msg("live_session") : msg("preview_settings")}>
  <div class="headline">
    <div class="title-line">
      <ScanLine size={16}/>
      {#if active}
        <span>{msg("live_session_alt")} {current?.name} · {active.mbps} Mbps · {active.codec.toUpperCase()} P{active.preset}</span>
      {:else}
        <span>{msg("preview_settings")}</span>
      {/if}
      <Help label={msg("video_metrics")} text={msg("shows_selected_values_before_connection_and_actual")}/>
    </div>
    {#if active && core.phase === "streaming"}
      <span class="gaze"><Eye size={16}/>{gazeStatus(stream)}</span>
    {/if}
  </div>
  <div class="stats">
    <div>
      <span>{msg("recommended_per_eye")}</span>
      <strong>{live.render}</strong>
    </div>
    <div>
      <span>{msg("color_area_per_eye")}</span>
      <strong>{live.color}</strong>
    </div>
    <div>
      <span>{msg("estimated_ppd")}</span>
      <strong>{live.ppd}</strong>
      <small>{live.measured ? msg("horizontal_fov") : msg("reference_fov")} {Number(live.degrees.toFixed(1))}°</small>
    </div>
  </div>
</section>

<div class="controls">
  <section class="settings-card">
    <div class="heading">
      <h2 class="card-title"><span class="tile"><Focus size={18}/></span>{msg("quality_and_bitrate")}</h2>
      <span class="shading">{msg("peripheral_shading")} <span>{core.phase === "streaming" ? (stream?.vrs_supported ? "VRS 2 × 2" : msg("per_pixel")) : msg("auto")}</span></span>
    </div>
    <div class="line target">
      <div class="title-line">
        <label for="quality">{msg("quality_level")}</label>
        <Help label={msg("quality_level")} text={msg("release_to_save_bitrate_stays_fixed_some")}/>
      </div>
      <strong>{quality.name} · {preview.render}</strong>
    </div>
    <div class="slider levels">
      <input id="quality" type="range" min="0" max={qualityLevels.length - 1} step="1"
        list="levels" value={level} aria-valuetext={msg("0_1_per_eye", quality.name, preview.render)}
        oninput={(e) => editQuality(e.currentTarget.valueAsNumber)} onchange={commit}
        onpointerup={commit} onpointercancel={commit}/>
      <datalist id="levels">
        {#each qualityLevels as q, i}
          <option value={i} class={{ current: i === level }}>{q.name}</option>
        {/each}
      </datalist>
    </div>
    <div class="line target">
      <div class="title-line">
        <label for="rate">{msg("target_bitrate")}</label>
        <Help label={msg("target_bitrate")} text={msg("split_evenly_per_eye_traffic_varies_with")}/>
      </div>
      <strong>{video.mbps} Mbps</strong>
    </div>
    <div class="slider">
      <input id="rate" type="range" min={minMbps} max={maxMbps} step="1" value={video.mbps}
        aria-describedby="rate-note" aria-valuetext={`${video.mbps} Mbps`}
        oninput={(e) => editRate(e.currentTarget.valueAsNumber)} onchange={commit}
        onpointerup={commit} onpointercancel={commit}/>
      <p class="line">
        <span>{minMbps}</span>
        <span id="rate-note">{msg("target_per_eye")} {video.mbps / 2} Mbps</span>
        <span>{maxMbps}</span>
      </p>
    </div>
  </section>

  <section class="settings-card">
    <div class="heading">
      <h2 class="card-title"><span class="tile"><Gauge size={18}/></span>{msg("video_encoding")}</h2>
      <div class="title-line">
        <select aria-label={msg("hardware_encoder")} value={video.encoder ?? "auto"}
          onchange={(event) => selectOption({ encoder: event.currentTarget.value as Video["encoder"] })}>
          <option value="auto">{msg("automatic_selection")}</option>
          <option value="nvenc">NVIDIA NVENC</option>
          <option value="amf">{msg("amd_amf_experimental")}</option>
        </select>
        <Help label={msg("hardware_encoder")} text={msg("auto_tries_nvidia_then_amd_for_composition")}/>
      </div>
    </div>
    <fieldset aria-labelledby="codec-label">
      <legend class="title-line">
        <span id="codec-label">{msg("codec")}</span>
        <Help label={msg("codec")} text={msg("unsupported_hevc_falls_back_to_avc_without")}/>
      </legend>
      <div class="choices">
        {#each codecs as codec}
          <label>
            <input type="radio" name="codec" value={codec.value} checked={video.codec === codec.value}
              onchange={() => selectOption({ codec: codec.value })}/>
            <span>{codec.name} <small>{codec.detail}</small></span>
          </label>
        {/each}
      </div>
    </fieldset>
    <fieldset aria-labelledby="preset-label">
      <legend class="title-line">
        <span id="preset-label">{msg("quality")}</span>
        <Help label={msg("quality")} text={msg("adjust_live_independently_of_quality_and_bitrate")}/>
      </legend>
      <div class="choices">
        {#each encoderPresets as preset}
          <label>
            <input type="radio" name="preset" value={preset.value} checked={video.preset === preset.value}
              onchange={() => selectOption({ preset: preset.value })}/>
            <span>{preset.name} <small>{preset.detail}</small></span>
          </label>
        {/each}
      </div>
    </fieldset>
  </section>
</div>

<section class="settings-card quad">
  <div class="title-line">
    <h3 id="quad-label">{msg("openxr_quad_views")}</h3>
    <Help label={msg("openxr_quad_views")} text={msg("render_focus_separately_in_supported_games_set")}/>
  </div>
  {#if active && core.phase === "streaming"}
    <span class={["mode", { matched: stream?.quad_mode === "fixed" || stream?.quad_mode === "gaze" }]}>
      {stream?.quad_mode === "gaze" ? msg("quad_gaze") : stream?.quad_mode === "fixed" ? msg("quad_fixed") : msg("stereo")}
    </span>
  {/if}
  <span id="quad-note" class={{ pending: quadPending }}>
    {quadPending ? (video.quad_views ? msg("quad_enable") : msg("quad_disable")) : msg("applies_next_steamvr_launch")}
  </span>
  <button class="switch" role="switch" aria-labelledby="quad-label" aria-describedby="quad-note"
    aria-checked={video.quad_views} onclick={() => selectOption({ quad_views: !video.quad_views })}></button>
</section>

<div class="next" role="status">
  {#if active && core.phase === "streaming" && stream?.encoder_active}
    <strong>{msg("in_use_now")} {stream.encoder_active === "amf" ? msg("amd_amf_experimental") : "NVIDIA NVENC"}</strong>
  {/if}
  {#if encoderPending}<strong>{msg("encoder_switches_next_steamvr_launch")}</strong>{/if}
  {#if core.phase === "reconnecting"}
    <span>{msg("saved_waiting_for_headset")}</span>
  {:else if !active}
    {msg("autosaved_next_stream")}
  {:else if stream?.dynamic_supported}
    {msg("changing_quality_or_codec_may_briefly_blank")}
  {:else}
    {msg("apply_next_session", fallback ? msg("quality_level") : msg("quality_and_codec"))}
  {/if}
  {#if applying && !error}<strong>{msg("applying")}</strong>{/if}
  {#if fallback}<strong>{msg("hevc_unsupported_using_avc")}</strong>{/if}
</div>
{#if error}<p class="invalid" role="alert"><CircleAlert size={16}/><Diagnostic raw={error} action={msg("cannot_save_video_settings_retry")}/></p>{/if}

<style>
  .metrics {
    --help-color: #c2d6f8;
    background: var(--console);
    color: white; padding: 16px clamp(20px, 2.6vw, 32px) 18px; border-radius: 17px;
    font-variant-numeric: tabular-nums;
  }
  .headline, .gaze, .heading, .line, .invalid {
    display: flex; align-items: center; gap: 8px;
  }
  .headline { justify-content: space-between; margin-bottom: 13px; flex-wrap: wrap }
  .headline .title-line { font-weight: 600 }
  .gaze { color: #c2d6f8; font-size: 13px }
  .stats { display: grid; grid-template-columns: 1fr 1fr 1fr }
  .stats > div + div { border-left: 1px solid #ffffff2b; padding-left: clamp(16px,3vw,38px) }
  .stats span { display: block; color: #c2d6f8; font-size: 13px; margin-bottom: 4px }
  .stats strong { font-size: clamp(18px, 2.3vw, 25px); font-weight: 600; line-height: 1.2 }
  .stats small { color: #c2d6f8; margin-left: 10px; font-size: 12px; white-space: nowrap }
  .controls {
    --control-height: 54px; --row-gap: 14px;
    display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 14px; margin-top: 14px;
  }
  .controls .settings-card { padding-block: 16px 20px; margin: 0 }
  .quad {
    display: flex; align-items: center; gap: 10px; padding-block: 12px; margin-top: 14px;
    font-size: 13px;
  }
  .quad h3 { font-size: 14px }
  .quad .switch { margin-left: 0 }
  .quad .mode, #quad-note { color: var(--secondary) }
  #quad-note { margin-left: auto }
  .quad .mode.matched, #quad-note.pending { color: var(--blue) }
  .heading { justify-content: space-between; margin-bottom: var(--row-gap); flex-wrap: wrap }
  .heading .tile { width: 30px; height: 30px }
  .shading { font-size: 12px; color: var(--secondary) }
  .shading span { color: #334662; margin-left: 4px }
  .line { justify-content: space-between; gap: 10px }
  .line strong { font-weight: 600; color: var(--blue); font-variant-numeric: tabular-nums }
  .target strong, .target label { white-space: nowrap }
  .line.target { flex-wrap: wrap; row-gap: 3px }
  input[type="range"] {
    display: block; width: 100%; margin: 0; height: 19px;
    accent-color: var(--blue); cursor: pointer;
  }
  input[type="range"]:focus-visible, input[type="radio"]:focus-visible + span {
    outline: 3px solid #6ca6ff; outline-offset: 2px;
  }
  .target, legend { min-height: 22px }
  .controls p { margin-top: 6px; font-size: 12px }
  fieldset { margin: 0; padding: 0; border: none; min-width: 0 }
  .levels, fieldset:first-of-type {
    padding-bottom: var(--row-gap); border-bottom: 1px solid #e8ecf4; margin-bottom: var(--row-gap);
  }
  legend { padding: 0 }
  .slider, .choices { display: flex; margin-top: 7px }
  .slider { flex-direction: column; justify-content: center; min-height: var(--control-height) }
  .choices { gap: 8px }
  .choices label { position: relative; flex: 1 }
  .choices input {
    position: absolute; inset: 0; width: 100%; height: 100%; margin: 0;
    opacity: 0; cursor: pointer;
  }
  .choices span {
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 2px;
    border: 1px solid #d4ddea; border-radius: 10px; min-height: var(--control-height); font-weight: 600;
  }
  .choices small { font-size: 12px; font-weight: 400; color: var(--secondary) }
  .choices input:hover + span { background: #f4f7ff; border-color: #9db7f4 }
  .choices input:checked + span { background: #edf3ff; border-color: var(--blue); color: var(--blue) }
  .choices input:checked + span small { color: inherit }
  .levels { box-sizing: content-box; container-type: inline-size }
  .levels input { width: calc(87.5% + 16px); margin-inline: auto }
  datalist { display: grid; grid-template-columns: repeat(8, 1fr); margin-top: 6px }
  .heading select {
    font: inherit; font-size: 13px; color: inherit; background: white;
    border: 1px solid #d4ddea; border-radius: 8px; padding: 5px 7px; cursor: pointer;
  }
  datalist option { padding: 0; text-align: center; font-size: 12px; color: var(--secondary) }
  datalist option.current { font-weight: 600; color: var(--blue) }
  @container (max-width: 364px) {
    .levels input { width: 100% }
    datalist { display: flex; justify-content: space-between }
    datalist option:not(:first-child,:last-child) { display: none }
  }
  p.invalid { color: #ae3e29; margin-top: 8px; overflow-wrap: anywhere }
  .next {
    display: flex; align-items: center; gap: 6px 16px; flex-wrap: wrap;
    color: #54637e; margin-top: 14px; font-size: 13px;
  }
  .next strong { font-weight: 550; color: var(--blue) }
  @media (max-width: 820px) {
    .metrics { padding: 16px 18px }
    .controls { gap: 12px; margin-top: 12px }
    .controls .settings-card { padding-inline: 14px }
    .stats small { margin-left: 0; display: block; margin-top: 3px }
  }
  @media (max-width: 700px) {
    .quad { font-size: 12px; padding-inline: 14px }
    .line { font-size: 13px; gap: 5px }
    .shading span { margin-left: 0 }
  }
  @media (max-width: 600px) {
    .quad { flex-wrap: wrap }
    .quad .switch { margin-left: auto }
    #quad-note { order: 1; width: 100% }
    .controls { grid-template-columns: 1fr }
    .stats { grid-template-columns: 1fr 1fr; gap: 14px }
    .stats > div:last-child { border: none; padding: 0; grid-column: 1 / -1 }
    .stats small { display: inline-block; margin-left: 10px }
  }
  @media (max-height: 640px) {
    .quad { padding-block: 7px; margin-top: 10px }
    .metrics { padding-block: 10px }
    .headline { margin-bottom: 8px }
    .controls { --row-gap: 9px; margin-top: 12px }
    .controls .settings-card { padding-block: 12px }
    .controls p { margin-top: 4px; line-height: 1.45 }
    .next { margin-top: 8px }
  }
  @media (max-height: 600px) {
    .metrics { padding: 10px 16px }
    .headline { font-size: 13px }
    .stats span { margin-bottom: 2px; font-size: 12px }
    .stats strong { font-size: 17px }
    .stats small { display: inline; margin-left: 6px; font-size: 11px }
    .controls { --control-height: 47px; margin-top: 10px }
    .heading .tile { width: 26px; height: 26px }
    .card-title { font-size: 15px }
    .slider, .choices { margin-top: 3px }
    .choices { gap: 5px }
    .choices span { gap: 0 }
  }
  @media (max-height: 540px) {
    .quad { padding-block: 4px; margin-top: 6px }
    .metrics { padding-block: 6px }
    .headline { margin-bottom: 5px }
    .controls { --row-gap: 5px }
    .controls .settings-card { padding-block: 8px }
    .next, datalist { margin-top: 4px }
  }
</style>
