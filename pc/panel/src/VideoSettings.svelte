<script lang="ts">
  import { CircleAlert, Eye, Focus, Gauge, ScanLine } from "@lucide/svelte";
  import {
    applyingVideo, gazeStatus, maxMbps, minMbps, picture, qualityLevels,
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

  function editQuality(index: number) {
    const { size, outer } = qualityLevels[index];
    edit({ ...video, render_size: size, outer });
  }

  function editRate(mbps: number) {
    edit({ ...video, mbps });
  }
</script>

<section class="metrics" aria-label={active ? "当前会话" : "参数预览"}>
  <div class="headline">
    <div>
      <ScanLine size={16}/>
      {#if active}
        当前会话 · {current?.name} · {active.mbps} Mbps
      {:else}
        参数预览
      {/if}
    </div>
    {#if active}
      <span><Eye size={16}/>{gazeStatus(stream)}</span>
    {:else}
      <span>连接头显后显示实际会话参数</span>
    {/if}
  </div>
  <div class="stats">
    <div>
      <span>推荐渲染 · 单眼</span>
      <strong>{live.render}</strong>
    </div>
    <div>
      <span>有效彩色区 · 单眼</span>
      <strong>{live.color}</strong>
    </div>
    <div>
      <span>参考 PPD · 估算</span>
      <strong>{live.ppd}</strong>
      <small>{live.measured ? "水平视场" : "参考视场"} {Number(live.degrees.toFixed(1))}°</small>
    </div>
  </div>
</section>

<div class="controls">
  <section class="settings-card">
    <h2><Focus size={18}/>渲染与眼动</h2>
    <div class="line target">
      <label for="quality">画质档位</label>
      <strong>{quality.name} · {preview.render}</strong>
    </div>
    <div class="levels">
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
    <div class="line">
      <span>注视点编码</span>
      <strong>AADT</strong>
    </div>
    <p>授权后高清区跟随视线，眼动失效时居中。</p>
    <div class="line">
      <span>外围着色</span>
      <strong>{core.phase === "streaming" ? (stream?.vrs_supported ? "VRS 2 × 2" : "逐像素") : "自动"}</strong>
    </div>
  </section>

  <section class="settings-card">
    <h2><Gauge size={18}/>视频编码</h2>
    <div class="line target">
      <label for="rate">目标码率</label>
      <strong>{video.mbps} Mbps</strong>
    </div>
    <input id="rate" type="range" min={minMbps} max={maxMbps} step="1" value={video.mbps}
      aria-describedby="rate-note" aria-valuetext={`${video.mbps} Mbps`}
      oninput={(e) => editRate(e.currentTarget.valueAsNumber)} onchange={commit}
      onpointerup={commit} onpointercancel={commit}/>
    <p class="line">
      <span>{minMbps}</span>
      <span id="rate-note">每眼目标 {video.mbps / 2} Mbps</span>
      <span>{maxMbps}</span>
    </p>
    <div class="line">
      <span>编码方式</span>
      <strong>双路 AVC · P1</strong>
    </div>
    <div class="line">
      <span>双眼投影</span>
      <strong>OpenXR 单层</strong>
    </div>
    <p>OpenXR 为双眼画面做旋转重投影。</p>
  </section>
</div>

<div class="next" role="status">
  {#if !active}
    松开滑块后自动保存，下次串流时生效。
  {:else if core.phase === "reconnecting"}
    正在等待头显重新连接。松开滑块后自动保存。
  {:else if stream?.dynamic_supported}
    松开滑块后自动应用。切换画质可能短暂黑屏，部分游戏会沿用原渲染尺寸。
  {:else}
    当前头显仅支持实时调整码率。画质将在下次新会话生效。
  {/if}
  {#if applying && !error}<strong>正在应用…</strong>{/if}
</div>
{#if error}<p class="invalid" role="alert"><CircleAlert size={16}/>{error}</p>{/if}

<style>
  .metrics {
    background: linear-gradient(107deg,#102042 3%,#1e3c72 74%,#274f93);
    color: white; padding: 18px 26px 20px; border-radius: 17px;
    font-variant-numeric: tabular-nums;
  }
  .headline, .headline div, .headline span, h2, .line, .invalid {
    display: flex; align-items: center; gap: 8px;
  }
  .headline { justify-content: space-between; margin-bottom: 16px }
  .headline div { font-weight: 600 }
  .headline span { color: #c0d8ff; font-size: 13px }
  .stats { display: grid; grid-template-columns: 1fr 1fr 1fr }
  .stats > div + div { border-left: 1px solid #ffffff2b; padding-left: clamp(16px,3vw,38px) }
  .stats span { display: block; color: #c0d8ff; font-size: 13px; margin-bottom: 4px }
  .stats strong { font-size: clamp(18px, 2.5vw, 27px); font-weight: 600; line-height: 1.2 }
  .stats small { color: #c0d8ff; margin-left: 10px; font-size: 12px; white-space: nowrap }
  .controls { display: grid; grid-template-columns: 1fr 1fr; gap: 18px; margin-top: 18px }
  .controls .settings-card { padding: 21px 25px 23px; min-width: 0 }
  h2 { font-size: 16px; margin: 0 0 19px }
  h2 :global(svg) { color: var(--blue) }
  .line { justify-content: space-between; gap: 10px }
  .line strong { font-weight: 600; color: var(--blue); font-variant-numeric: tabular-nums }
  input[type="range"] {
    display: block; width: 100%; margin: 7px 0 0; height: 19px;
    accent-color: var(--blue); cursor: pointer;
  }
  input:focus-visible { outline: 3px solid #6ca6ff; outline-offset: 3px }
  .target { min-height: 26px }
  .controls p + .line, .levels + .line, .line + .line { margin-top: 15px }
  .controls p { margin-top: 6px; font-size: 12px }
  .levels { container-type: inline-size }
  .levels input { width: calc(87.5% + 16px); margin-inline: auto }
  datalist { display: grid; grid-template-columns: repeat(8, 1fr); margin-top: 6px }
  option { padding: 0; text-align: center; font-size: 12px; color: var(--secondary) }
  option.current { font-weight: 600; color: var(--blue) }
  @container (max-width: 364px) {
    .levels input { width: 100% }
    datalist { display: flex; justify-content: space-between }
    option:not(:first-child,:last-child) { display: none }
  }
  p.invalid { color: #ae3e29; margin-top: 8px; overflow-wrap: anywhere }
  .next {
    display: flex; align-items: center; gap: 6px 16px; flex-wrap: wrap;
    color: #54637e; margin-top: 14px; font-size: 13px;
  }
  .next strong { font-weight: 550; color: var(--blue) }
  @media (max-width: 820px) {
    .metrics { padding: 16px 18px }
    .controls .settings-card { padding: 18px 16px }
    .controls { gap: 12px }
    .stats small { margin-left: 0; display: block; margin-top: 3px }
  }
  @media (max-width: 600px) {
    .controls { grid-template-columns: 1fr }
    .stats { grid-template-columns: 1fr 1fr; gap: 14px }
    .stats > div:last-child { border: none; padding: 0; grid-column: 1 / -1 }
    .stats small { display: inline-block; margin-left: 10px }
    .headline { flex-wrap: wrap }
  }
  @media (max-height: 640px) {
    .metrics { padding-block: 10px }
    .headline { margin-bottom: 8px }
    .controls { margin-top: 12px }
    .controls .settings-card { padding-block: 12px }
    .controls p { margin-top: 4px; line-height: 1.45 }
    h2 { margin-bottom: 10px }
    .next, .controls p + .line, .levels + .line, .line + .line { margin-top: 8px }
  }
  @media (max-height: 600px) {
    .metrics { padding: 10px 16px }
    .headline { margin-bottom: 8px; font-size: 13px }
    .stats span { margin-bottom: 2px; font-size: 12px }
    .stats strong { font-size: 17px }
    .stats small { display: inline; margin-left: 6px; font-size: 11px }
    .controls { margin-top: 10px }
    .controls .settings-card { padding: 11px 14px 12px }
    h2 { font-size: 15px; margin-bottom: 9px }
    input[type="range"] { margin-top: 3px }
    .controls p { margin-top: 4px }
  }
  @media (max-height: 540px) {
    .metrics { padding-block: 6px }
    .headline { margin-bottom: 5px }
    .controls .settings-card { padding-block: 8px }
    .next, .controls p + .line, .levels + .line, .line + .line, datalist { margin-top: 4px }
    h2 { margin-bottom: 5px }
  }
</style>
