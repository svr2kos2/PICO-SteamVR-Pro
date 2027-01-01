<script lang="ts">
  import { ChevronDown, CircleAlert, RotateCcw, ScanFace } from "@lucide/svelte";
  import { faceStatus, type FaceChange, type FaceReport, type FaceSettings } from "./model";
  import FacePreview from "./FacePreview.svelte";
  import Help from "./Help.svelte";

  let { report, busy, error, edit }: {
    report: FaceReport;
    busy: boolean;
    error: string;
    edit: (change: FaceChange) => Promise<boolean>;
  } = $props();

  const settings = $derived(report.settings);
  const external = $derived(settings.output === "external");
  const live = $derived(settings.enabled && report.state === "tracking");
  const native = $derived(live && settings.output === "vrchat" && report.route === "native");
  const parameters = $derived(live && settings.output === "vrchat" && report.route === "parameters");
  const eyeOnly = $derived(live && settings.output === "vrchat" && report.route === "eyes");
  const channels = [["upper", "上半脸"], ["lower", "下半脸"], ["gaze", "视线"]] as const;
  const gazeControls = [
    ["gain_x", "水平倍率"], ["gain_up", "上视倍率"], ["gain_down", "下视倍率"],
    ["yaw_offset", "水平偏移"], ["pitch_offset", "垂直偏移"],
  ] as const;
  const expressionControls = [
    ["jaw_gain", "张嘴倍率"], ["smile_gain", "微笑倍率"], ["smoothing_ms", "表情平滑"],
  ] as const;
  type Key = typeof gazeControls[number][0] | typeof expressionControls[number][0];
  let expanded = $state(false);
  let draft = $state<{ key: Key; value: number } | null>(null);

  function save(patch: Partial<FaceSettings>) {
    void edit({ command: "set_face", args: { settings: { ...settings, ...patch } } });
  }

  function outputChanged(select: HTMLSelectElement) {
    const output = select.value as FaceSettings["output"];
    select.value = settings.output;
    if (output !== settings.output) save({ output });
  }

  function commit(key: Key, input: HTMLInputElement) {
    const value = input.valueAsNumber;
    input.value = String(settings[key]);
    draft = null;
    if (value !== settings[key]) save({ [key]: value });
  }

  function label(key: Key, value: number) {
    if (key === "smoothing_ms") return value + " ms";
    if (key.endsWith("_offset")) return (value > 0 ? "+" : "") + (value / 10).toFixed(1) + "°";
    return (value / 100).toFixed(2) + "×";
  }

  function reset() {
    save({
      gain_x: 100, gain_up: 100, gain_down: 100, pitch_offset: 0, yaw_offset: 0,
      ...(!external && { jaw_gain: 100, smile_gain: 100, wink_latch: true, smoothing_ms: 0 }),
    });
  }
</script>

{#snippet slider(key: Key, name: string)}
  {const angle = $derived(key.endsWith("_offset"))}
  {const value = $derived(draft?.key === key ? draft.value : settings[key])}
  <label class="slider">
    {name}
    <input type="range" aria-label={name} aria-valuetext={label(key, value)} min={angle ? -300 : 0}
      max={key === "smoothing_ms" ? 100 : 300} value={value} disabled={busy}
      oninput={e => draft = { key, value: e.currentTarget.valueAsNumber }}
      onchange={e => commit(key, e.currentTarget)} onpointercancel={() => draft = null}/>
    <span>{label(key, value)}</span>
  </label>
{/snippet}

<section class="settings-card face" aria-labelledby="face-label">
  <div class="option">
    <span class="tile"><ScanFace size={18}/></span>
    <div>
      <div class="title-line">
        <h2 id="face-label">面部追踪</h2>
        <Help label="面部追踪" text="首次使用请按头显系统提示授予面部追踪、录音和眼动权限。麦克风回传需单独开启。面部数据在局域网中明文传输，请仅连接可信电脑。暂停输出可继续本地预览，关闭此开关则同时停止采集和输出。"/>
      </div>
      <p id="face-status" role="status">{faceStatus(report)}</p>
    </div>
    <button class="switch" role="switch" aria-labelledby="face-label" aria-describedby="face-status"
      disabled={busy} aria-checked={settings.enabled} onclick={() => save({ enabled: !settings.enabled })}></button>
  </div>
  {#if error}
    <div class="notice" role="alert"><CircleAlert size={17}/>{error}</div>
  {/if}
  {#if live}
    <div class="channels" role="status" aria-label="追踪数据">
      {#each channels as [key, name]}
        <span class={["badge", { online: report[key] }]}><i class="dot"></i>{name}{report[key] ? "有效" : "无数据"}</span>
      {/each}
      {#if (native || eyeOnly) && report.eye_active !== null}
        <span class="badge">VRChat 眼动{report.eye_active ? "已激活" : "未激活"}</span>
      {/if}
      {#if native && report.face_active !== null}
        <span class="badge">VRChat 面捕{report.face_active ? "已激活" : "未激活"}</span>
      {/if}
    </div>
  {/if}
  <div class="options">
    <label class="route">输出
      <select aria-label="面捕输出" value={settings.output} disabled={busy} onchange={e => outputChanged(e.currentTarget)}>
        <option value="vrchat">VRChat 直连 OSC</option>
        <option value="paused">暂停输出 · 仅预览</option>
        <option value="external">外部 VRCFT</option>
      </select>
      <ChevronDown size={15}/>
    </label>
    {#if settings.output === "vrchat" && !parameters && !eyeOnly}
      <div class="title-line">
        <span id="direct-label">独立视线</span>
        <Help label="独立视线" text="仅对支持原生面捕的 avatar 生效。开启后额外发送相对头部的视线角度，关闭后仅用面部包中的 EyeLook 权重，可比较眼球骨骼和形态键的效果。"/>
        <button class="switch" role="switch" aria-labelledby="direct-label" aria-checked={settings.direct_gaze}
          disabled={busy} onclick={() => save({ direct_gaze: !settings.direct_gaze })}></button>
      </div>
    {/if}
    <button class="link" aria-expanded={expanded} onclick={() => expanded = !expanded}>
      校准与预览<ChevronDown size={15}/>
    </button>
  </div>
  {#if external}
    <p class="hint">请单独启动 VRCFT 并加载 PICO 1.0.1 模块。表情由外部模块校准，本机预览仅供参考。</p>
  {:else if parameters}
    <p class="hint">优先使用 avatar 的视线和眼睑形态键。缺少相应参数时，自动补发独立眼动或合并眨眼。</p>
  {:else if native && !settings.direct_gaze}
    <p class="hint">支持原生面捕的 avatar 仅使用 EyeLook 形态键权重。切换后，VRChat 可能需要约 10 秒释放独立视线。</p>
  {/if}
  {#if expanded}
    <div class="calibration">
      <FacePreview {live} {report}/>
      <div class="controls">
        <div class="row">
          <div class="title-line">
            <strong>视线校准</strong>
            <Help label="视线校准" text="水平正值向右，垂直正值向下。只调整面捕输出，不改变注视点编码和 SteamVR 中的视线。"/>
          </div>
          <button class="link" disabled={busy} onclick={reset}><RotateCcw size={14}/>恢复校准</button>
        </div>
        {#each gazeControls as [key, name] (key)}
          {@render slider(key, name)}
        {/each}
        {#if !external}
          <div class="row expression">
            <strong>表情校准</strong>
            <div class="title-line">
              <span id="wink-label">单眼眨眼保持</span>
              <Help label="单眼眨眼保持" text="单眼闭合后，若双眼短暂被误判为同时半闭，维持上一帧的眨眼状态。表情平滑不影响眼睑与视线。"/>
              <button class="switch" role="switch" aria-labelledby="wink-label" aria-checked={settings.wink_latch}
                disabled={busy} onclick={() => save({ wink_latch: !settings.wink_latch })}></button>
            </div>
          </div>
          {#each expressionControls as [key, name] (key)}
            {@render slider(key, name)}
          {/each}
        {/if}
      </div>
    </div>
  {/if}
</section>

<style>
  .channels, .options, .route { display: flex; align-items: center }
  .channels { gap: 8px 16px; flex-wrap: wrap; margin: -5px 0 15px 44px }
  .options, .calibration { border-top: 1px solid var(--border) }
  .options { flex-wrap: wrap; gap: 8px 24px; padding: 12px 0 }
  .route { gap: 12px; position: relative }
  select {
    appearance: none; padding: 7px 32px 7px 12px; font-size: 13px;
    background: white; border: 1px solid #c9d2e2; border-radius: 9px;
  }
  .route :global(svg) { position: absolute; right: 11px; pointer-events: none }
  .switch { margin-left: auto }
  .title-line .switch { margin-left: 4px }
  .link, .expression .title-line { margin-left: auto }
  .link[aria-expanded="true"] :global(svg) { transform: rotate(180deg) }
  .link:disabled, select:disabled { opacity: .55 }
  .face .hint { margin: -3px 0 14px }
  .calibration {
    display: grid; align-items: center; grid-template-columns: minmax(190px, 34%) 1fr;
    gap: var(--card-pad); padding: 16px 0;
  }
  .controls .link, .expression .title-line, .slider { font-size: 13px }
  .expression { margin: 10px 0 6px; padding-top: 12px; border-top: 1px solid var(--border) }
  .row { flex-wrap: wrap }
  .slider {
    display: grid; grid-template-columns: 56px minmax(60px, 1fr) 56px; align-items: center;
    gap: 8px; padding: 5px 0; color: #425575;
  }
  .slider span { text-align: right; font-variant-numeric: tabular-nums }
  input { width: 100%; margin: 0; accent-color: var(--blue); cursor: pointer }
  @media(max-width: 575px) { .calibration { grid-template-columns: 1fr } }
</style>
