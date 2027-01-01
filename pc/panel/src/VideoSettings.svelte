<script lang="ts">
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

  function selectOption(choice: Pick<Video, "codec"> | Pick<Video, "preset"> | Pick<Video, "quad_views"> | Pick<Video, "encoder">) {
    edit({ ...video, ...choice });
    commit();
  }
</script>

<section class="metrics" aria-label={active ? "当前会话" : "参数预览"}>
  <div class="headline">
    <div class="title-line">
      <ScanLine size={16}/>
      {#if active}
        <span>当前会话 · {current?.name} · {active.mbps} Mbps · {codecName(active.codec)} P{active.preset}</span>
      {:else}
        <span>参数预览</span>
      {/if}
      <Help label="画面指标" text="连接前显示所选参数，连接后显示当前会话的实际参数。单眼分辨率是 SteamVR 推荐值，游戏可自行调整。PPD 按推荐宽度和单眼水平视场估算。断开后沿用上次视场，首次连接前参考值为 95°。四视图游戏单独渲染底图和高清区，尺寸与此处的参考值不同。"/>
    </div>
    {#if active && core.phase === "streaming"}
      <span class="gaze"><Eye size={16}/>{gazeStatus(stream)}</span>
    {/if}
  </div>
  <div class="stats">
    <div>
      <span>单眼推荐分辨率</span>
      <strong>{live.render}</strong>
    </div>
    <div>
      <span>单眼有效彩色区</span>
      <strong>{live.color}</strong>
    </div>
    <div>
      <span>估算 PPD</span>
      <strong>{live.ppd}</strong>
      <small>{live.source} {Number(live.degrees.toFixed(1))}°</small>
    </div>
  </div>
</section>

<div class="controls">
  <section class="settings-card">
    <div class="heading">
      <h2 class="card-title"><span class="tile"><Focus size={18}/></span>画质与码率</h2>
      <span class="shading">外围着色 <span>{core.phase === "streaming" ? (stream?.vrs_supported ? "VRS 2 × 2" : "逐像素") : "自动"}</span></span>
    </div>
    <div class="line target">
      <div class="title-line">
        <label for="quality">画质档位</label>
        <Help label="画质档位" text="松开滑块后自动保存，换档不改变码率。部分游戏会沿用原渲染尺寸。支持 VRS 时，外围每 2 × 2 像素共享一次着色。"/>
      </div>
      <strong>{quality.name} · {preview.render}</strong>
    </div>
    <div class="slider levels">
      <input id="quality" type="range" min="0" max={qualityLevels.length - 1} step="1"
        list="levels" value={level} aria-valuetext={`${quality.name}，单眼 ${preview.render}`}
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
        <label for="rate">目标码率</label>
        <Help label="目标码率" text="左右眼平分总码率。实际传输量随画面内容变化。串流时可以实时调整码率。"/>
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
        <span id="rate-note">每眼目标 {video.mbps / 2} Mbps</span>
        <span>{maxMbps}</span>
      </p>
    </div>
  </section>

  <section class="settings-card">
    <div class="heading">
      <h2 class="card-title"><span class="tile"><Gauge size={18}/></span>视频编码</h2>
      <div class="title-line">
        <select aria-label="硬件编码器" value={video.encoder ?? "auto"}
          onchange={(event) => selectOption({ encoder: event.currentTarget.value as Video["encoder"] })}>
          <option value="auto">自动选择</option>
          <option value="nvenc">NVIDIA NVENC</option>
          <option value="amf">AMD AMF（实验）</option>
        </select>
        <Help label="硬件编码器" text="自动模式优先尝试 NVIDIA，其次是 AMD。选中的显卡同时负责 SteamVR 合成与双眼编码。指定厂商时不会切换到其他厂商。更改后下次启动 SteamVR 生效。"/>
      </div>
    </div>
    <fieldset aria-labelledby="codec-label">
      <legend class="title-line">
        <span id="codec-label">编码格式</span>
        <Help label="编码格式" text="AV1、10-bit 与全色度打包需要支持对应格式的 NVIDIA 显卡和头显双路低延迟硬解。头显不支持所选格式时优先回退到 HEVC，其次为 AVC，保留原偏好。切换格式会重启解码器。"/>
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
        <span id="preset-label">编码质量</span>
        <Help label="编码质量" text="编码预设独立于画质档位和码率，串流中可实时调整。较高的预设可能增加编码耗时。"/>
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
          <span class="title-line">色深
            <Help label="色深" text="10-bit 可以减少渐变色带，使用 BT.709 SDR。两种色深均可独立选择色度采样。"/>
          </span>
          <select aria-label="色深" value={mode.ten ? "10" : "8"}
            onchange={(event) => selectOption({ codec: codecFor(family, event.currentTarget.value === "10", mode.planar) })}>
            <option value="8">8-bit</option>
            <option value="10">10-bit</option>
          </select>
        </div>
        <div class="heading">
          <span class="title-line">色度采样
            <Help label="色度采样" text="全色度模式将 Y、Cb、Cr 分区打包到亮度平面，保留每个彩色像素的色度。编码和解码开销更高，超过 3120 档时切回 4:2:0，保留色深。"/>
          </span>
          <select aria-label="色度采样" value={mode.planar ? "444" : "420"}
            onchange={(event) => selectOption({ codec: codecFor(family, mode.ten, event.currentTarget.value === "444") })}>
            <option value="420">4:2:0</option>
            <option value="444" disabled={video.render_size > 3120}>
              4:4:4 打包{video.render_size > 3120 ? "（≤ 3120）" : "（实验）"}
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
      <h3 id="quad-label">OpenXR 四视图</h3>
      <Help label="OpenXR 四视图" text="在支持的游戏中单独渲染注视区域，降低外围渲染负载。请将 SteamVR 设为默认 OpenXR 运行时，串流开始后再启动游戏。会话期间会临时注册四视图层，请避免同时启用其他四视图层。"/>
    </div>
    {#if active && core.phase === "streaming"}
      <span class={["mode", { matched: stream?.quad_mode === "fixed" || stream?.quad_mode === "gaze" }]}>
        {stream?.quad_mode === "gaze" ? "四视图 · 眼动跟随" : stream?.quad_mode === "fixed" ? "四视图 · 固定中心" : "普通双眼"}
      </span>
    {/if}
    <span id="quad-note" class={{ pending: quadPending }}>
      下次启动 SteamVR 时{quadPending ? (video.quad_views ? "开启" : "关闭") : "生效"}
    </span>
    <button class="switch" role="switch" aria-labelledby="quad-label" aria-describedby="quad-note"
      aria-checked={video.quad_views} onclick={() => selectOption({ quad_views: !video.quad_views })}></button>
  </section>
  {@render children()}
</div>

<div class="next" role="status">
  {#if active && core.phase === "streaming" && stream?.encoder_active}
    <strong>正在使用 {stream.encoder_active === "amf" ? "AMD AMF（实验）" : "NVIDIA NVENC"}</strong>
  {/if}
  {#if encoderPending}<strong>下次启动 SteamVR 时切换编码器</strong>{/if}
  {#if core.phase === "reconnecting"}
    <span>自动保存，等待头显重新连接</span>
  {:else if !active}
    自动保存，下次串流生效
  {:else if stream?.dynamic_supported}
    切换画质或编码格式可能短暂黑屏
  {:else}
    {fallback ? "画质档位" : "画质档位与编码格式"}下次新会话生效
  {/if}
  {#if applying && !error}<strong>正在应用…</strong>{/if}
  {#if fallback && active}
    <strong>{active.encoder === "amf" ? "AMF 暂不支持" : "头显不支持"} {codecName(video.codec)}，本次使用 {codecName(active.codec)}</strong>
  {:else if (family === "av1" || family !== video.codec) && video.encoder === "amf"}
    <strong>AMF 暂不支持所选格式，连接时将根据头显能力选择 HEVC 或 AVC</strong>
  {/if}
</div>
{#if error}<p class="invalid" role="alert"><CircleAlert size={16}/>{error}</p>{/if}

<style>
  .metrics {
    --help-color: #c2d6f8;
    background: linear-gradient(110deg, #102042, #1c3a70 68%, #2956a3);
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
  .shading span { color: #334662; margin-left: 4px }
  .line { justify-content: space-between; gap: 10px }
  .line strong { font-weight: 600; color: var(--blue); font-variant-numeric: tabular-nums }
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
  .precision {
    display: grid; grid-template-columns: 2fr 3fr; gap: 10px; margin-top: var(--row-gap);
  }
  .precision .heading { flex-direction: column; align-items: stretch; gap: 4px; min-width: 0 }
  .precision select { width: 100%; min-width: 0; text-overflow: ellipsis }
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
