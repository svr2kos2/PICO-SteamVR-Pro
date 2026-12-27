<script lang="ts">
  import { CircleAlert, Check, Eye, Focus, Gauge, Info, ScanLine } from "@lucide/svelte";
  import {
    gazeStatus, picture, presets, sampling, validBitrate, validVideo, videoChanged,
    type Snapshot, type Video,
  } from "./model";

  let {
    video, stream, dirty, busy, saved, message, edit, save,
  }: {
    video: Video;
    stream: Snapshot["stream"];
    dirty: boolean;
    busy: boolean;
    saved: boolean;
    message: string;
    edit: (next: Video | null) => void;
    save: () => void;
  } = $props();

  const active = $derived(stream?.active_video);
  const live = $derived(picture(active ?? video, stream?.hfov_deg));
  const preview = $derived(picture(video, stream?.hfov_deg));
  const scale = $derived(video.scale / 2);
  const pending = $derived(active && videoChanged(active, video));
  const valid = $derived(validVideo(video));
  const rateValid = $derived(validBitrate(video.mbps));
  function patch(changes: Partial<Video>) {
    edit({ ...video, ...changes });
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
      <span>渲染分辨率 · 单眼</span>
      <strong>{live.render}</strong>
    </div>
    <div>
      <span>视频分辨率 · 双眼 {#if live.capped}<b>已达编码上限</b>{/if}</span>
      <strong>{live.video}</strong>
    </div>
    <div>
      <span>平均渲染 PPD · 估算</span>
      <strong>{live.ppd}</strong>
      <small>{live.measured ? "水平视场" : "参考视场"} {Number(live.degrees.toFixed(1))}°</small>
    </div>
  </div>
</section>

<div class="controls">
  <section class="settings-card">
    <h2><Focus size={18}/>渲染与眼动</h2>
    <div class="line">
      <label for="scale">渲染比例</label>
      <output for="scale">{scale}%</output>
    </div>
    <input id="scale" type="range" min="25" max="200" step="2.5" value={scale}
      aria-valuetext={scale + "%"} aria-describedby="scale-note" disabled={busy}
      oninput={(e) => patch({ scale: e.currentTarget.valueAsNumber * 2 })}/>
    <p id="scale-note">
      <span>100% = 3840 × 3552 / 眼</span>
      <span class={{ highlighted: preview.capped }}>双眼编码上限 7680 × 3552</span>
    </p>
    <p class="tip">
      <Eye size={15}/>
      <span>串流时眼动追踪和 OpenVR 眼动输出常开。头显授权后，支持眼动的 SteamVR 应用可获取视线方向。</span>
    </p>
    <div class={["line toggle", { muted: !video.foveated }]}>
      <span id="quad-label">OpenXR 四视图</span>
      <button class="switch" role="switch" aria-labelledby="quad-label"
        aria-describedby={video.quad_views ? "quad-note quad-help" : "quad-note"}
        aria-checked={video.quad_views} disabled={busy || !video.foveated}
        onclick={() => patch({ quad_views: !video.quad_views })}></button>
    </div>
    <p id="quad-note">
      {#if !video.foveated}
        请先开启注视点编码。
      {:else}
        有眼动数据时跟随视线，否则固定在中心。
      {/if}
      支持使用 D3D11、D3D12 或 Vulkan 的兼容 OpenXR 应用。普通双眼和 OpenVR 游戏不会转换为四视图。
    </p>
    {#if video.quad_views}
      <p id="quad-help" class="tip">
        <Info size={15}/>
        <span>将 SteamVR 设为 OpenXR 运行时，串流后用 OpenXR 模式启动游戏。只为当前用户临时注册 64 位 OpenXR 隐式层，请勿与其他四视图层同时启用。</span>
      </p>
    {/if}
  </section>

  <section class="settings-card">
    <h2><Gauge size={18}/>视频编码</h2>
    <div class="line">
      <span id="quality-label">编码质量</span>
      <div class="presets" role="group" aria-labelledby="quality-label">
        {#each presets as option}
          <button aria-pressed={option.id === video.preset} disabled={busy}
            onclick={() => patch({ preset: option.id })}>{option.label}</button>
        {/each}
      </div>
    </div>
    <div class="line bitrate">
      <label for="rate">目标码率</label>
      <span>
        <input type="number" id="rate" min="10" max="500" step="1" aria-invalid={!rateValid}
          value={Number.isFinite(video.mbps) ? video.mbps : ""} disabled={busy}
          oninput={(e) => patch({ mbps: e.currentTarget.valueAsNumber })}/>
        Mbps
      </span>
    </div>
    <input aria-label="码率滑块" type="range" min="10" max="500" step="1"
      value={rateValid ? video.mbps : 10} disabled={busy}
      oninput={(e) => patch({ mbps: e.currentTarget.valueAsNumber })}/>
    {#if !rateValid}
      <p class="invalid" role="alert">请输入 10 至 500 之间的整数。</p>
    {:else}
      <p>码率越高，需要的网络带宽越大。</p>
    {/if}
    <div class="line toggle">
      <span id="focus-label">注视点编码</span>
      <button class="switch" role="switch" aria-labelledby="focus-label" aria-describedby="focus-note"
        aria-checked={video.foveated} disabled={busy}
        onclick={() => patch({ foveated: !video.foveated, quad_views: false })}></button>
    </div>
    <p id="focus-note">开启后高清区跟随视线，眼动失效时回到画面中心。</p>
    <div class="sampling">
      {#each sampling as item}
        <div class={{ muted: !video.foveated }}>
          <div class="line">
            <label for={item.key}>{item.title}</label>
            <output for={item.key}>{video[item.key]}%</output>
          </div>
          <input type="range" id={item.key} min={item.min} max={item.max} step="1"
            value={video[item.key]} aria-valuetext={video[item.key] + "%"}
            disabled={busy || !video.foveated}
            oninput={(e) => patch({ [item.key]: e.currentTarget.valueAsNumber })}/>
        </div>
      {/each}
    </div>
  </section>
</div>

<div class="next">
  {#if pending}
    <strong>{dirty ? "更改预览" : "下次新会话生效"}</strong>
    {#if active?.quad_views !== video.quad_views}
      <span>OpenXR 四视图{video.quad_views ? "开启" : "关闭"}</span>
    {/if}
    <span>单眼 {preview.render}　视频 {preview.video}　渲染约 {preview.ppd} PPD</span>
  {/if}
  <span>串流时修改并保存设置后，请停止串流并重新连接，SteamVR 将自动重启。</span>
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
  .stats b { display: inline-block; font-size: 11px; font-weight: 500; color: #ffe2ad; white-space: nowrap }
  .stats strong { font-size: clamp(18px, 2.5vw, 27px); font-weight: 600; line-height: 1.2 }
  .stats small { color: #c0d8ff; margin-left: 10px; font-size: 12px; white-space: nowrap }
  .controls { display: grid; grid-template-columns: 1fr 1fr; gap: 18px; margin-top: 18px }
  .controls .settings-card { padding: 21px 25px 23px; min-width: 0 }
  h2 { font-size: 16px; margin: 0 0 19px }
  h2 :global(svg) { color: var(--blue) }
  .line { justify-content: space-between; gap: 10px }
  output { font-weight: 600; color: var(--blue); font-variant-numeric: tabular-nums }
  #scale-note { display: flex; justify-content: space-between; flex-wrap: wrap; gap: 2px 10px }
  .highlighted { color: var(--blue) }
  input[type="range"] {
    display: block; width: 100%; margin: 7px 0 0; height: 19px;
    accent-color: var(--blue); cursor: pointer;
  }
  input:focus-visible { outline: 3px solid #6ca6ff; outline-offset: 3px }
  .toggle { margin-top: 15px }
  .controls p { margin-top: 6px; font-size: 12px }
  .sampling { display: grid; grid-template-columns: 1fr 1fr; gap: 22px; margin-top: 14px }
  .sampling label { font-size: 13px }
  .controls p.tip {
    display: flex; gap: 8px; margin-top: 12px; padding: 9px 12px; border-radius: 9px;
    color: #395686; background: #f0f5ff;
  }
  .tip :global(svg) { color: var(--blue); margin-top: 2px }
  .muted, .muted output { color: var(--secondary) }
  input[type="range"]:disabled { cursor: default }
  .presets {
    display: grid; grid-template-columns: repeat(3, 1fr); padding: 4px;
    width: 70%; border-radius: 10px; background: #eef2f9;
  }
  .presets button { height: 32px; border-radius: 7px; color: #526079 }
  .presets button[aria-pressed="true"] {
    background: white; font-weight: 600; color: var(--blue);
    box-shadow: 0 1px 4px #1e376d20;
  }
  .bitrate { margin-top: 14px }
  .bitrate span { color: var(--secondary); font-size: 13px }
  input[type="number"] {
    font: inherit; font-size: 14px; text-align: right; max-width: 79px;
    padding: 7px 5px 7px 9px; border-radius: 8px; border: 1px solid #c9d2e2;
    color: #15203a; background: white;
  }
  input[aria-invalid="true"] { border-color: #c1402e }
  .controls p.invalid { color: #ae3e29 }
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
    .sampling { gap: 14px }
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
    .controls { margin-top: 14px }
    .controls .settings-card { padding-block: 15px }
    h2 { margin-bottom: 12px }
    .sampling, .bitrate, .next, .toggle { margin-top: 10px }
    .actions { margin-top: 12px }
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
    .toggle { margin-top: 6px }
    .controls p { margin-top: 4px }
    .sampling, .bitrate, .next { margin-top: 8px }
  }
</style>
