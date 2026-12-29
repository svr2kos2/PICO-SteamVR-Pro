<script lang="ts">
  import { Crosshair, LoaderCircle, Locate, RotateCcw, Trash2 } from "@lucide/svelte";
  import { positionPreview, type Alignment, type AlignmentChange, type ManualChange, type ManualTarget } from "./model";
  import PoseRow from "./PoseRow.svelte";
  import Help from "./Help.svelte";

  let { alignment, busy, edit, error }: {
    alignment: Alignment;
    busy: boolean;
    edit: (change: AlignmentChange) => Promise<boolean>;
    error: string;
  } = $props();

  const targets = $derived(alignment.targets ?? []);
  const session = $derived(alignment.manual);
  let serial = $state("");
  let ending = $state<number | null>(null);
  const confirming = $derived(ending !== null && ending === session?.id);
  const disabled = $derived(busy || confirming || session?.measuring);
  const device = $derived(targets.find(t => t.serial === (session?.serial ?? serial)));
  const setupHelp = "从当前变换开始，无需锚点。手追接管时也能选择已定位的实体手柄。校准期间会锁定所选实体手柄，应用或取消后自动解除。微调会临时移动全部 Lighthouse 设备。";
  const sampleHelp = "打开透视，保持设备静止，调整偏移让模型或十字标记对准实物。至少选 3 个分散且不共线的位置。应用或取消后会自动解除手柄锁定。";

  // An import uses a device chosen by the core. Keep the user's own choice
  // across imports, temporary tracking loss, and completed calibrations.
  $effect(() => {
    if (session && !session.importing) serial = session.serial;
  });

  function deviceName(t: ManualTarget) {
    const kind = t.tracker ? "Tracker" : t.role === "left" ? "左手柄" : t.role === "right" ? "右手柄" : "手柄";
    return kind + " · " + t.serial;
  }

  function send(change: ManualChange) {
    return edit({ command: "manual_calibration", args: { change } });
  }

  function offset(axis: number, mm: number) {
    if (!session || disabled || Math.abs(mm) > 50000 || !Number.isFinite(mm)) return;
    const offset_mm: [number, number, number] = [...session.offset_mm];
    offset_mm[axis] = mm;
    return send({ action: "offset", id: session.id, offset_mm });
  }

  async function commit(input: HTMLInputElement, axis: number) {
    if (!input.reportValidity() || !await offset(axis, input.valueAsNumber)) {
      // A failed edit must not leave an unsent value beside the sample button.
      if (session) input.value = String(session.offset_mm[axis]);
    }
  }
</script>

<section class="manual" aria-labelledby="manual-title">
  <div class={["line", { setup: !session }]}>
    <div class="card-title">
      {#if session?.importing || session?.fitted}
        <span class="tile"><LoaderCircle class="spin" size={16}/></span>
        <h3 id="manual-title" role="status">{session.importing ? "正在导入 Space Calibrator，请放稳设备" : "正在确认拟合"}</h3>
      {:else}
        <span class="tile"><Crosshair size={16}/></span>
        <h3 id="manual-title">手动多点校准</h3>
        <Help label="手动多点校准" text={session ? sampleHelp : setupHelp}/>
      {/if}
    </div>
    {#if !session}
      <select aria-label="Lighthouse 采样设备" disabled={disabled || !targets.length}
        bind:value={() => device?.serial ?? "", value => serial = value}>
        <option value="">{targets.length ? "选择 Lighthouse 设备" : "等待手柄或 Tracker 上线"}</option>
        {#each targets as target (target.serial)}
          <option value={target.serial}>{deviceName(target)} · {target.valid ? "已定位" : "未定位"}</option>
        {/each}
      </select>
      <button class="secondary" disabled={disabled || !alignment.can_manual || !device?.valid}
        onclick={() => send({ action: "start", serial })}>
        <Crosshair size={16}/>开始校准
      </button>
    {:else}
      <span class="device">{device ? deviceName(device) : session.serial}</span>
      {#if confirming}
        <span>放弃 {session.points.length} 个采样点？</span>
        <button class="link" disabled={busy} onclick={() => ending = null}>继续校准</button>
        <button class="secondary" disabled={busy} onclick={() => send({ action: "end", id: session.id })}>确认放弃</button>
      {:else}
        <button class="secondary" disabled={busy} title="恢复之前的变换并解除实体手柄锁定"
          onclick={() => !session.fitted && !session.importing && session.points.length
            ? ending = session.id : send({ action: "end", id: session.id })}>
          {session.importing ? "取消导入" : "取消校准"}
        </button>
      {/if}
    {/if}
  </div>
  {#if !session}
    {#if device && !device.valid}
      <p>请保持头显和实体设备可追踪</p>
    {:else if !alignment.can_manual && device}
      <p>等待确认房间和当前变换</p>
    {/if}
  {:else if session.importing || session.fitted}
    {#if error || session.message}
      <p class="warning" role="alert">{error || session.message}</p>
    {:else if !device?.valid}
      <p role="status">等待头显和采样设备恢复追踪</p>
    {/if}
  {:else}
    {#if session.measuring}
      <p role="status">{device?.valid ? "正在准备校准，请放稳设备" : "等待头显和采样设备恢复追踪"}</p>
    {/if}
    <div class="workspace">
      <div class="controls">
        <div class="line">
          <strong>相对起点的偏移 · mm</strong>
          <button class="link" disabled={disabled || !session.ready}
            title="将设备原点移到头显正前方 0.5 米" onclick={() => send({ action: "center", id: session.id })}>
            <Locate size={15}/>移到眼前
          </button>
          <button class="link" disabled={disabled} title="清除本轮微调，回到起点"
            onclick={() => send({ action: "offset", id: session.id, offset_mm: [0, 0, 0] })}>
            <RotateCcw size={14}/>归零
          </button>
        </div>
        {#each ["X", "Y", "Z"] as axis, i}
          {const mm = $derived(session.offset_mm[i])}
          <div class="axis">
            <label for={"manual-" + axis}>{axis}</label>
            {#each [-100, -10, -1, 0, 1, 10, 100] as step}
              {#if step === 0}
                <input id={"manual-" + axis} type="number" min="-50000" max="50000" required step="any"
                  aria-label={axis + " 轴偏移（毫米）"} value={Number(mm.toFixed(2))} disabled={disabled}
                  onkeydown={e => { if (e.key === "Enter") e.currentTarget.blur(); }}
                  onchange={e => commit(e.currentTarget, i)}/>
              {:else}
                <button class="secondary" disabled={disabled || Math.abs(mm + step) > 50000}
                  aria-label={axis + " 轴" + (step < 0 ? "减" : "加") + Math.abs(step) + " 毫米"}
                  onclick={() => offset(i, mm + step)}>{step < 0 ? "−" : "+"}{Math.abs(step)}</button>
              {/if}
            {/each}
          </div>
        {/each}
        <div class="line sample">
          <span>PICO 固定坐标 · +X 右，+Y 上，−Z 前</span>
          <button class="primary" disabled={disabled || !session.ready || session.points.length >= 128}
            onclick={() => send({ action: "sample", id: session.id })}><Crosshair size={16}/>采样</button>
        </div>
      </div>
      <div>
        <div class="line summary">
          <strong>采样点 · {session.points.length}</strong>
          {#if session.fit}
            <span>均方根 {session.fit.rms_mm.toFixed(1)} mm</span>
            <span>最大 {session.fit.max_mm.toFixed(1)} mm</span>
          {/if}
        </div>
        {#if session.points.length}
          <div class="points">
            <table aria-label="手动校准采样点">
              <thead><tr>
                <th scope="col">序号</th>
                <th scope="col">坐标系</th>
                {#each ["X", "Y", "Z"] as axis}<th scope="col">{axis} (m)</th>{/each}
                <th scope="col">残差</th>
                <th scope="col"></th>
              </tr></thead>
              <tbody>
                {#each session.points.slice().reverse() as point, i}
                  {const n = $derived(session.points.length - i)}
                  <tr>
                    <th scope="row">{n}</th>
                    <td><div>Lighthouse</div><div>PICO</div></td>
                    {const target = $derived(positionPreview(point.target_m))}
                    {#each positionPreview(point.source_m) as source, axis}
                      <td><div>{source}</div><div>{target[axis]}</div></td>
                    {/each}
                    <td>{point.error_mm == null ? "—" : point.error_mm.toFixed(1) + " mm"}</td>
                    <td>
                      <button aria-label={"删除采样点 " + n} disabled={disabled}
                        onclick={() => send({ action: "remove", id: session.id, index: n - 1 })}><Trash2 size={15}/></button>
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {:else if !session.measuring}
          <p>对准实物，采集至少 3 个分散且不共线的点。</p>
        {/if}
      </div>
    </div>
    {#if error}
      <p class="warning" role="alert">{error}</p>
    {:else if session.message}
      <p role="status">{session.message}</p>
    {:else if !session.ready && !session.measuring}
      <p role="status">{device?.valid ? "等待驱动确认预览偏移。" : "等待头显和采样设备恢复追踪。"}</p>
    {:else if session.points.length >= 128}
      <p role="status">已达 128 点上限，请先删除采样点。</p>
    {/if}
    {#if session.fit}
      <div class="result">
        <PoseRow source="拟合结果（米）" matrix={session.fit.transform}/>
      </div>
      <div class="line">
        <p class="title-line">应用后结束校准
          <Help label="拟合结果" text="应用前可删除残差较大的点并重新采样。应用后立即使用拟合结果，自动解除手柄锁定。需要下次恢复时，可另存到锚点。"/>
        </p>
        <button class="primary" disabled={disabled || !session.ready}
          onclick={() => send({ action: "apply", id: session.id })}>应用拟合</button>
      </div>
    {/if}
  {/if}
</section>

<style>
  .manual { font-size: 13px; font-variant-numeric: tabular-nums; overflow-wrap: anywhere }
  .line { display: flex; gap: 6px 12px; align-items: center; flex-wrap: wrap }
  .line > :first-child, .device { margin-right: auto }
  .device, .summary span, .sample span, thead, td div:first-child { color: var(--secondary) }
  p.warning { color: #965208 }
  select, input { border: 1px solid #c9d2e2; border-radius: 8px; color: inherit; background: white; min-width: 0; font: inherit }
  select { max-width: 100%; padding: 8px; text-overflow: ellipsis }
  .setup > select { flex: 1; width: 100%; max-width: 310px }
  button { min-height: 34px; padding: 7px 14px; border-radius: 9px; gap: 5px; white-space: nowrap }
  button:disabled, select:disabled, input:disabled { opacity: .5 }
  .workspace { margin-top: 12px; border-top: 1px solid var(--border); padding-top: 12px; display: grid; gap: 12px 24px; grid-template-columns: minmax(355px, .9fr) 1fr }
  .workspace > div { min-width: 0 }
  .link { font-size: 13px; padding-inline: 0 }
  .axis { display: grid; grid-template-columns: 16px repeat(3, 1fr) 2fr repeat(3, 1fr); align-items: center; gap: 5px; margin-top: 6px }
  label, strong { font-weight: 600 }
  .axis button, input { padding: 5px 0; height: 35px; text-align: center }
  input:focus { outline: 2px solid #6ca6ff; outline-offset: 1px }
  input::-webkit-inner-spin-button { appearance: none }
  .sample { margin-top: 10px }
  .summary { min-height: 34px }
  .points { overflow: auto; max-height: 184px }
  table { border-collapse: collapse; width: 100%; font-size: 12px; text-align: left }
  thead { position: sticky; top: 0; background: white }
  th, td { padding: 5px 4px; line-height: 1.5; font-weight: 500 }
  tbody tr { border-top: 1px solid var(--border) }
  td button { padding: 6px; color: var(--secondary) }
  td button:hover:enabled { color: #ad4037; background: #fff0ed }
  .result { margin: 12px 0; background: #f5f8ff; border-radius: 9px; overflow: auto }
  .result + .line p { flex: 1; margin-top: 0 }
  @media (max-width: 915px) {
    .workspace { grid-template-columns: 1fr }
  }
  @media (max-width: 590px) {
    .line.setup { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 10px }
    .line.setup .card-title { grid-column: 1 / -1 }
    .setup button { justify-self: end }
  }
</style>
