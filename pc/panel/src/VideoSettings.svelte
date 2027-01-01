<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { msg } from "./i18n.ts";
  import { CircleAlert, Eye, Focus, Gauge, ScanLine } from "@lucide/svelte";
  import type { Snippet } from "svelte";
  import Help from "./Help.svelte";
  import {
    applyingVideo, codecFor, codecMode, sessionCodec, codecs, encoderPresets, gazeStatus, maxMbps, minMbps, picture, qualityLevels,
    type Snapshot, type Video,
  } from "./model";

  let {
    video, core, videoError, edit, commit, children,
  }: {
    children: Snippet;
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
  const syncResolution = $derived(video.sync_steamvr_resolution ?? true);
  const scale = $derived(active && core.phase === "streaming" ? stream?.steamvr_scale : null);
  const percent = $derived(scale && scale > 0 ? Math.round(scale * 100) : null);
  const preview = $derived(picture(quality, stream?.hfov_deg, stream?.last_hfov_deg));
  const live = $derived(current ? picture(current, stream?.hfov_deg, stream?.last_hfov_deg) : preview);
  const error = $derived(videoError || stream?.video_error);
  const applying = $derived(applyingVideo(core));
  const quadPending = $derived(active && active.quad_views !== video.quad_views);
  const encoderPending = $derived(active && (active.encoder ?? "auto") !== (video.encoder ?? "auto"));
  const mode = $derived(codecMode(video.codec));
  const family = $derived(mode.family);
  const fallback = $derived(core.phase === "streaming" && active && stream &&
    active.codec !== video.codec && active.codec === sessionCodec(video.codec, stream));
  const codecName = (value: Video["codec"]) => codecs.find(c => c.value === value)?.name;

  function editQuality(index: number) {
    const { size, outer } = qualityLevels[index];
    edit({ ...video, render_size: size, outer,
      codec: codecFor(family, mode.ten, mode.planar && size <= 3120) });
  }

  function editRate(mbps: number) {
    edit({ ...video, mbps });
  }

  function selectOption(choice: Partial<Pick<Video, "codec" | "preset" | "quad_views" | "encoder" | "sync_steamvr_resolution">>) {
    edit({ ...video, ...choice });
    commit();
  }
</script>

<section class="metrics" aria-label={active ? msg("live_session") : msg("preview_settings")}>
  <div class="headline">
    <div class="title-line">
      <ScanLine size={16}/>
      {#if active}
        <span>{msg("live_session")} · {current?.name} · {active.mbps} Mbps · {codecName(active.codec)} P{active.preset}</span>
      {:else}
        <span>{msg("preview_settings")}</span>
      {/if}
      <Help label={msg("video_metrics")} text={msg("ppd_info")}/>
    </div>
    {#if active && core.phase === "streaming"}
      <span class="gaze"><Eye size={16}/>{gazeStatus(stream)}</span>
    {/if}
  </div>
  <div class="stats">
    <div>
      <span>{msg(percent && percent !== 100 ? "base_per_eye" : "recommended_per_eye")}</span>
      <strong>{live.render}</strong>
    </div>
    <div>
      <span>{msg("color_area_per_eye")}</span>
      <strong>{live.color}</strong>
    </div>
    <div>
      <span>{msg("estimated_ppd")}</span>
      <strong>{live.ppd}</strong>
      <small>{live.source} {Number(live.degrees.toFixed(1))}°</small>
    </div>
  </div>
  {#if percent && percent !== 100}
    <div class="scale-note" role="status">
      <CircleAlert size={15}/>
      <span>{msg("steamvr_scale_notice", percent)}</span>
    </div>
  {/if}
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
      <div class="line sync-resolution">
        <div class="title-line">
          <span id="sync-resolution-label">{msg("sync_steamvr_resolution")}</span>
          <Help label={msg("sync_steamvr_resolution")} text={msg("sync_steamvr_resolution_help")}/>
        </div>
        <button class="switch" role="switch" aria-labelledby="sync-resolution-label"
          aria-checked={syncResolution} onclick={() => selectOption({ sync_steamvr_resolution: !syncResolution })}></button>
      </div>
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
        <Help label={msg("codec")} text={msg("codec_info")}/>
      </legend>
      <div class="choices">
        {#each codecs.filter(c => c.family === c.value) as codec}
          <label>
            <input type="radio" name="codec" value={codec.value} checked={family === codec.value}
              onchange={() => selectOption({ codec: codecFor(codec.family, mode.ten, mode.planar) })}/>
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
    {#if family !== "avc"}
      <div class="precision">
        <div class="heading">
          <span class="title-line">{msg("bit_depth")}
            <Help label={msg("bit_depth")} text={msg("depth_info")}/>
          </span>
          <select aria-label={msg("bit_depth")} value={mode.ten ? "10" : "8"}
            onchange={(event) => selectOption({ codec: codecFor(family, event.currentTarget.value === "10", mode.planar) })}>
            <option value="8">8-bit</option>
            <option value="10">10-bit</option>
          </select>
        </div>
        <div class="heading">
          <span class="title-line">{msg("chroma")}
            <Help label={msg("chroma")} text={msg("chroma_info")}/>
          </span>
          <select aria-label={msg("chroma")} value={mode.planar ? "444" : "420"}
            onchange={(event) => selectOption({ codec: codecFor(family, mode.ten, event.currentTarget.value === "444") })}>
            <option value="420">4:2:0</option>
            <option value="444" disabled={video.render_size > 3120}>
              {msg("packed_444")}{video.render_size > 3120 ? "（≤ 3120）" : msg("experimental_suffix")}
            </option>
          </select>
        </div>
      </div>
    {/if}
  </section>
</div>

<div class="advanced">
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
      {msg(quadPending ? (video.quad_views ? "quad_enable" : "quad_disable") : "applies_next_steamvr_launch")}
    </span>
    <button class="switch" role="switch" aria-labelledby="quad-label" aria-describedby="quad-note"
      aria-checked={video.quad_views} onclick={() => selectOption({ quad_views: !video.quad_views })}></button>
  </section>
  {@render children()}
</div>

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
    {msg("apply_next_session", msg(fallback ? "quality_level" : "quality_and_codec"))}
  {/if}
  {#if applying && !error}<strong>{msg("applying")}</strong>{/if}
  {#if fallback && active}
    <strong>{msg(active.encoder === "amf" ? "amf_format" : "headset_format", codecName(video.codec), codecName(active.codec))}</strong>
  {:else if (family === "av1" || family !== video.codec) && video.encoder === "amf"}
    <strong>{msg("amf_fallback")}</strong>
  {/if}
</div>
{#if error}<p class="invalid" role="alert"><CircleAlert size={16}/><Diagnostic raw={error} action={msg("cannot_save_video_settings_retry")}/></p>{/if}

<style>
  .metrics {
    --help-color: #c2d6f8;
    background: linear-gradient(110deg, light-dark(#102042, #202020), light-dark(#1c3a70, #232323) 68%, light-dark(#2956a3, #272727));
    color: white; padding: 16px clamp(20px, 2.6vw, 32px) 18px; border-radius: 17px;
    font-variant-numeric: tabular-nums;
  }
  .headline, .gaze, .heading, .line, .invalid {
    display: flex; align-items: center; gap: 8px;
  }
  .headline { justify-content: space-between; margin-bottom: 13px; flex-wrap: wrap }
  .headline .title-line { font-weight: 600 }
  .gaze { color: var(--help-color); font-size: 13px }
  .sync-resolution { margin-top: 12px; font-size: 13px }
  .sync-resolution .switch { margin: 0 }
  .scale-note { display: flex; align-items: center; gap: 7px; font-size: 13px; margin-top: 12px; color: #ffe2a9 }
  .scale-note :global(svg) { flex-shrink: 0 }
  .stats { display: grid; grid-template-columns: 1fr 1fr 1fr }
  .stats > div + div { border-left: 1px solid #ffffff2b; padding-left: clamp(16px,3vw,38px) }
  .stats span { display: block; color: var(--help-color); font-size: 13px; margin-bottom: 4px }
  .stats strong { font-size: clamp(18px, 2.3vw, 25px); font-weight: 600; line-height: 1.2 }
  .stats small { color: var(--help-color); margin-left: 10px; font-size: 12px; white-space: nowrap }
  .controls {
    --control-height: 54px; --row-gap: 14px;
  }
  .controls, .advanced {
    display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 14px; margin-top: 14px;
  }
  .controls .settings-card { padding-block: 16px 20px; margin: 0 }
  .quad {
    display: grid; grid-template-columns: auto 1fr auto; align-items: center;
    grid-template-areas: "label note toggle";
    gap: 4px 10px; padding-block: 8px; min-height: 50px;
  }
  .quad:only-child { grid-column: 1 / -1 }
  .quad:has(.mode) { grid-template-areas: "label mode toggle" "note note toggle" }
  .quad h3 { font-size: 14px }
  .quad .title-line { grid-area: label }
  .quad .switch { grid-area: toggle; margin: 0 }
  .quad .mode, #quad-note { color: var(--secondary); font-size: 12px }
  .quad .mode { grid-area: mode }
  #quad-note { grid-area: note }
  .quad .mode.matched, #quad-note.pending { color: var(--blue) }
  @container page (min-width: 781px) {
    .quad:not(:has(.mode)) #quad-note { justify-self: end }
  }
  @container page (max-width: 780px) {
    .quad { grid-template-areas: "label label toggle" "note note toggle"; padding-inline: 14px }
    .quad:has(.mode) { grid-template-areas: "label label toggle" "mode mode toggle" "note note toggle" }
  }
  .heading { justify-content: space-between; margin-bottom: var(--row-gap); flex-wrap: wrap }
  .heading .tile { width: 30px; height: 30px }
  .shading { font-size: 12px; color: var(--secondary) }
  .shading span { color: var(--strong); margin-left: 4px }
  .line { justify-content: space-between; gap: 10px }
  .line strong { font-weight: 600; color: var(--blue); font-variant-numeric: tabular-nums }
  input[type="range"] {
    display: block; width: 100%; margin: 0; height: 19px;
    accent-color: var(--blue); cursor: pointer;
  }
  input[type="range"]:focus-visible, input[type="radio"]:focus-visible + span {
    outline: 3px solid #6ca6ff; outline-offset: 2px;
  }
  .target { flex-wrap: wrap; row-gap: 4px }
  .target strong { white-space: nowrap }
  .target, legend { min-height: 22px }
  .controls p { margin-top: 6px; font-size: 12px }
  fieldset { margin: 0; padding: 0; border: none; min-width: 0 }
  .levels, fieldset:first-of-type {
    padding-bottom: var(--row-gap); border-bottom: 1px solid var(--divider); margin-bottom: var(--row-gap);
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
    border: 1px solid var(--control-border); border-radius: 10px; min-height: var(--control-height); font-weight: 600;
  }
  .choices small { font-size: 12px; font-weight: 400; color: var(--secondary) }
  .choices input:hover + span { background: var(--hover); border-color: var(--hover-border) }
  .choices input:checked + span { background: var(--blue-bg); border-color: light-dark(var(--blue), transparent); color: var(--blue) }
  .choices input:checked + span small { color: inherit }
  .levels { box-sizing: content-box; container-type: inline-size }
  .levels input { width: calc(87.5% + 16px); margin-inline: auto }
  datalist { display: grid; grid-template-columns: repeat(8, 1fr); margin-top: 6px }
  .precision {
    display: grid; grid-template-columns: 2fr 3fr; gap: 10px; margin-top: var(--row-gap);
  }
  .precision .heading { flex-direction: column; align-items: stretch; gap: 4px; min-width: 0 }
  .precision select { width: 100%; min-width: 0; text-overflow: ellipsis }
  @container page (max-width: 640px) {
    .precision:lang(en), .precision:lang(ja), .precision:lang(ko) { grid-template-columns: 1fr; gap: 0 }
    .precision .heading:not(:lang(zh)) { flex-direction: row; align-items: center }
    .precision select:not(:lang(zh)) { width: auto; max-width: 100% }
  }
  .heading select {
    font: inherit; font-size: 13px; color: inherit; background: var(--surface);
    border: 1px solid var(--control-border); border-radius: 8px; padding: 5px 7px; cursor: pointer;
  }
  datalist option { padding: 0; text-align: center; font-size: 12px; color: var(--secondary); white-space: normal; word-break: keep-all }
  datalist option.current { font-weight: 600; color: var(--blue) }
  @container (max-width: 464px) {
    .levels:not(:lang(zh)) input { width: 100% }
    datalist:not(:lang(zh)) { display: flex; justify-content: space-between }
    datalist:not(:lang(zh)) option:not(:first-child,:last-child) { display: none }
  }
  @container (max-width: 364px) {
    .levels input { width: 100% }
    datalist { display: flex; justify-content: space-between }
    datalist option:not(:first-child,:last-child) { display: none }
  }
  p.invalid { color: var(--danger); margin-top: 8px; overflow-wrap: anywhere }
  .next {
    display: flex; align-items: center; gap: 6px 16px; flex-wrap: wrap;
    color: var(--detail); margin-top: 14px; font-size: 13px;
  }
  .next strong { font-weight: 550; color: var(--blue) }
  @media (max-width: 820px) {
    .metrics { padding: 16px 18px }
    .controls, .advanced { gap: 12px; margin-top: 12px }
    .controls .settings-card { padding-inline: 14px }
    .stats small { margin-left: 0; display: block; margin-top: 3px }
  }
  @media (max-width: 700px) {
    .line { font-size: 13px; gap: 5px }
    .shading span { margin-left: 0 }
  }
  @media (max-width: 600px) {
    .controls, .advanced { grid-template-columns: 1fr }
    .stats { grid-template-columns: 1fr 1fr; gap: 14px }
    .stats > div:last-child { border: none; padding: 0; grid-column: 1 / -1 }
    .stats small { display: inline-block; margin-left: 10px }
  }
  @media (max-height: 640px) {
    .advanced { margin-top: 10px }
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
    .advanced { margin-top: 6px }
    .metrics { padding-block: 6px }
    .headline { margin-bottom: 5px }
    .controls { --row-gap: 5px }
    .controls .settings-card { padding-block: 8px }
    .next, datalist { margin-top: 4px }
  }
</style>
