<script lang="ts">
  import { CircleAlert, Check, Eye, Focus, Gauge, ScanLine } from "@lucide/svelte";
  import {
    gazeStatus, maxMbps, minMbps, picture, validBitrate, validVideo, videoChanged,
    type Snapshot, type Video,
  } from "./model";

  let {
    video, core, dirty, busy, saved, message, edit, save, vrsError, toggleVrs,
  }: {
    video: Video;
    core: Snapshot;
    dirty: boolean;
    busy: boolean;
    saved: boolean;
    message: string;
    edit: (next: Video | null) => void;
    save: () => void;
    vrsError: string;
    toggleVrs: () => void;
  } = $props();

  const stream = $derived(core.stream);
  const active = $derived(stream?.active_video);
  const live = $derived(picture(stream?.hfov_deg));
  const pending = $derived(active && videoChanged(active, video));
  const valid = $derived(validVideo(video));
  const rateValid = $derived(validBitrate(video.mbps));
  function editRate(mbps: number) {
    edit({ ...video, mbps });
  }
</script>

<section class="metrics" aria-label={active ? "当前会话" : "参数预览"}>
  <div class="headline">
    <div><ScanLine size={16}/>{active ? "当前会话" : "参数预览"}</div>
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
    <div class="line">
      <span>注视点编码</span>
      <strong>AADT</strong>
    </div>
    <p>在头显授权眼动后，高清区跟随视线。眼动失效时，高清区回到画面中心。</p>
    <div class="line">
      <span>双眼投影</span>
      <strong>OpenXR 单层</strong>
    </div>
    <p>游戏按普通双眼渲染，头显将两眼画面展开后交给 OpenXR 处理旋转重投影。</p>
    <div class="line">
      <span id="vrs-label">外围 VRS</span>
      <button class="switch" role="switch" aria-labelledby="vrs-label" aria-describedby="vrs-note"
        aria-checked={core.peripheral_vrs} disabled={busy} onclick={toggleVrs}></button>
    </div>
    <p id="vrs-note" role="status">
      {#if core.phase === "streaming" && stream?.vrs_supported === false}
        当前头显不支持外围 VRS，本次串流全画面逐像素着色。开关仅保存偏好。
      {:else}
        高清区逐像素着色，外围每 2×2 像素共享一次着色。切换后自动保存，立即生效。
      {/if}
    </p>
    {#if vrsError}<p class="invalid" role="alert">{vrsError}</p>{/if}
  </section>

  <section class="settings-card">
    <h2><Gauge size={18}/>视频编码</h2>
    <div class="line">
      <span>编码方式</span>
      <strong>双路 AVC · P1</strong>
    </div>
    <div class="line bitrate">
      <label for="rate">目标码率</label>
      <span>
        <input type="number" id="rate" min={minMbps} max={maxMbps} step="1" aria-invalid={!rateValid}
          aria-describedby="rate-note" value={Number.isFinite(video.mbps) ? video.mbps : ""} disabled={busy}
          oninput={(e) => editRate(e.currentTarget.valueAsNumber)}/>
        Mbps
      </span>
    </div>
    <input aria-label="码率滑块" type="range" min={minMbps} max={maxMbps} step="1"
      value={rateValid ? video.mbps : minMbps} disabled={busy}
      oninput={(e) => editRate(e.currentTarget.valueAsNumber)}/>
    {#if !rateValid}
      <p id="rate-note" class="invalid" role="alert">请输入 {minMbps} 至 {maxMbps} 之间的整数。</p>
    {:else}
      <p id="rate-note">左右眼平分总码率，每眼目标 {video.mbps / 2} Mbps。</p>
    {/if}
    {#if active}
      <div class="line">
        <span>当前会话目标</span>
        <strong>{active.mbps} Mbps</strong>
      </div>
    {/if}
  </section>
</div>

<div class="next">
  {#if pending && valid}
    <strong>{dirty ? "更改预览" : "下次新会话生效"} · {video.mbps} Mbps</strong>
  {/if}
  <span>串流时保存码率后请停止串流并重新连接，SteamVR 将自动重启。</span>
</div>

<div class="actions">
  <span role="status" class={{ success: saved }}>
    {#if message}
      {#if saved}<Check size={16}/>{:else}<CircleAlert size={16}/>{/if}
      {message}
    {/if}
  </span>
  <button class="secondary" disabled={!dirty || busy} onclick={() => edit(null)}>还原</button>
  <button class="primary" disabled={!dirty || busy || !valid} onclick={save}>保存设置</button>
</div>

<style>
  .metrics {
    background: linear-gradient(107deg,#102042 3%,#1e3c72 74%,#274f93);
    color: white; padding: 18px 26px 20px; border-radius: 17px;
    font-variant-numeric: tabular-nums;
  }
  .headline, .headline div, .headline span, h2, .line, .bitrate span {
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
  .controls p + .line { margin-top: 15px }
  .controls p { margin-top: 6px; font-size: 12px }
  input[type="range"]:disabled { cursor: default }
  .bitrate { margin-top: 14px }
  .bitrate span { color: var(--secondary); font-size: 13px }
  input[type="number"] {
    font: inherit; font-size: 14px; text-align: right; max-width: 79px;
    padding: 7px 5px 7px 9px; border-radius: 8px; border: 1px solid #c9d2e2;
    color: #15203a; background: white;
  }
  input[aria-invalid="true"] { border-color: #c1402e }
  .controls p.invalid { color: #ae3e29; overflow-wrap: anywhere }
  .next {
    display: flex; align-items: center; gap: 6px 16px; flex-wrap: wrap;
    color: #54637e; margin-top: 14px; font-size: 13px;
  }
  .next strong { font-weight: 550; color: var(--blue) }
  .next span { font-variant-numeric: tabular-nums }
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
  @media (max-height: 740px) {
    .metrics { padding-block: 10px }
    .headline { margin-bottom: 8px }
    .controls { margin-top: 12px }
    .controls .settings-card { padding-block: 12px }
    .controls p { margin-top: 4px; line-height: 1.45 }
    h2 { margin-bottom: 10px }
    .bitrate, .next, .controls p + .line { margin-top: 8px }
    .actions { margin-top: 9px }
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
    .bitrate, .next { margin-top: 8px }
  }
</style>
