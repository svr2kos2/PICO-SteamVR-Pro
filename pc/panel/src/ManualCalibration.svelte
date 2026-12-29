<script lang="ts">
  import { Crosshair, Locate, RotateCcw, Trash2 } from "@lucide/svelte";
  import { positionPreview, type Alignment, type AlignmentChange, type ManualChange, type ManualTarget } from "./model";
  import PoseRow from "./PoseRow.svelte";

  let { alignment, busy, manageable, edit, error }: {
    alignment: Alignment;
    busy: boolean;
    manageable: boolean;
    edit: (change: AlignmentChange) => Promise<boolean>;
    error: string;
  } = $props();

  const targets = $derived(alignment.targets ?? []);
  const session = $derived(alignment.manual);
  let serial = $state("");
  let origin = $state("current");
  let ending = $state(false);
  const disabled = $derived(busy || !manageable || ending || session?.measuring);
  const device = $derived(targets.find(t => t.serial === (session?.serial ?? serial)));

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

<section class="settings-card manual" aria-labelledby="manual-title">
  <div class={["line", { setup: !session }]}>
    <h3 id="manual-title">手动多点校准</h3>
    {#if !session}
      <select aria-label="Lighthouse 采样设备" disabled={disabled || !targets.length} bind:value={serial}>
        <option value="">{targets.length ? "选择 Lighthouse 设备" : "等待手柄或 Tracker 上线"}</option>
        {#each targets as target (target.serial)}
          <option value={target.serial}>{deviceName(target)} · {target.valid ? "已定位" : "未定位"}</option>
        {/each}
      </select>
      <label class="origin">起点
        <select disabled={disabled} bind:value={origin}>
          <option value="current">当前对齐</option>
          <option value="saved">Space Calibrator 档案</option>
        </select>
      </label>
      <button class="secondary" disabled={disabled || !alignment.can_manual || !device?.valid}
        onclick={() => send(origin === "saved" ? { action: "start", serial, saved: true } : { action: "start", serial })}>
        <Crosshair size={16}/>开始校准
      </button>
    {:else}
      <span class="device">{device ? deviceName(device) : session.serial}</span>
      {#if ending}
        <span>放弃 {session.points.length} 个采样点？</span>
        <button class="link" disabled={busy} onclick={() => ending = false}>取消</button>
        <button class="secondary" disabled={busy} onclick={() => send({ action: "end", id: session.id })}>确认结束</button>
      {:else}
        <button class="secondary" disabled={busy}
          onclick={() => session.points.length ? ending = true : send({ action: "end", id: session.id })}>结束校准</button>
      {/if}
    {/if}
  </div>
  {#if !session}
    <p>外部粗校可保持生效，关闭持续校准，缩放设为 1。开始时请将设备放稳。微调会临时移动全部 Lighthouse 设备。</p>
    {#if origin === "saved"}
      <p>从 Space Calibrator 保存的静态档案开始微调。请确认档案适用于当前房间和地图。</p>
    {/if}
    {#if device && !device.valid}
      <p>请保持头显和设备可追踪。使用融合手柄时，请切换到实体手柄。</p>
    {:else if manageable && !alignment.can_manual && device}
      <p>等待定位代理确认房间、设备和当前对齐。</p>
    {/if}
  {:else}
    {#if session.measuring}
      <p role="status">正在读取粗校偏移，请将设备放稳，保持头显和设备可追踪。</p>
    {:else}
      <p>起点 · {session.saved ? "Space Calibrator 档案" : session.external ? "当前外部粗校" : "当前对齐"}{#if !session.fitted}　「归零」清除本轮微调，回到起点。{/if}</p>
    {/if}
    {#if session.external}
      <p class="warning">请保持外部粗校生效。保存完整拟合结果后，先撤销外部偏移，再恢复自动对齐，避免重复应用。</p>
    {/if}
    {#if !session.fitted && !session.measuring}
      <p>打开透视，保持设备静止，调整偏移让模型或十字标记对准实物。从不同方向确认后点「采样」。至少选 3 个分散且不共线的位置。</p>
    {/if}
    <div class={["workspace", { fitted: session.fitted }]}>
      {#if !session.fitted}
        <div class="controls">
          <div class="line">
            <strong>相对起点的偏移 · mm</strong>
            <button class="link" disabled={disabled || !session.ready}
              title="将设备原点移到头显正前方 0.5 米" onclick={() => send({ action: "center", id: session.id })}>
              <Locate size={15}/>移到眼前
            </button>
            <button class="link" disabled={disabled}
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
      {/if}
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
                {#if !session.fitted}<th scope="col"></th>{/if}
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
                    {#if !session.fitted}
                      <td>
                        <button aria-label={"删除采样点 " + n} disabled={disabled}
                          onclick={() => send({ action: "remove", id: session.id, index: n - 1 })}><Trash2 size={15}/></button>
                      </td>
                    {/if}
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {:else if !session.measuring}
          <p>还没有采样点。若设备模型离得太远，可先移到眼前，再调整偏移。</p>
        {/if}
      </div>
    </div>
    {#if error}
      <p class="warning" role="alert">{error}</p>
    {:else if session.message}
      <p role="status">{session.message}</p>
    {:else if !session.ready && !session.measuring}
      <p role="status">{device?.valid ? "等待驱动确认预览偏移。" : "等待头显和采样设备恢复追踪。"}</p>
    {:else if session.points.length >= 128 && !session.fitted}
      <p role="status">已达到 128 个采样点的上限。删除一个点后可继续采样。</p>
    {/if}
    {#if session.fit}
      <div class="result">
        <PoseRow source="拟合结果（米）" matrix={session.fit.transform}/>
      </div>
      <div class="line">
        {#if session.fitted}
          <p>如需保留拟合结果，请在下方添加、绑定或更新锚点。</p>
          <button class="secondary" disabled={disabled} onclick={() => send({ action: "adjust", id: session.id })}>继续调整</button>
        {:else}
          <p>应用前可删除残差较大的点，重新采样。拟合结果不会自动保存。</p>
          <button class="primary" disabled={disabled || !session.ready}
            onclick={() => send({ action: "apply", id: session.id })}>应用拟合</button>
        {/if}
      </div>
    {/if}
  {/if}
</section>

<style>
  .manual { padding-block: 17px; font-size: 13px; font-variant-numeric: tabular-nums; overflow-wrap: anywhere }
  .line { display: flex; gap: 6px 12px; align-items: center; flex-wrap: wrap }
  .line > :first-child, .device { margin-right: auto }
  .device, .summary span, .sample span, thead, td div:first-child { color: var(--secondary) }
  p.warning { color: #965208 }
  select, input { border: 1px solid #c9d2e2; border-radius: 8px; color: inherit; background: white; min-width: 0; font: inherit }
  select { max-width: 100%; padding: 8px; text-overflow: ellipsis }
  .setup > select { width: min(100%, 310px) }
  .origin { display: flex; gap: 8px; align-items: center }
  button { min-height: 34px; padding: 7px 14px; border-radius: 9px; gap: 5px; white-space: nowrap }
  button:disabled, select:disabled, input:disabled { opacity: .5 }
  .workspace { margin-top: 12px; border-top: 1px solid var(--border); padding-top: 12px }
  .workspace:not(.fitted) { display: grid; gap: 12px 24px; grid-template-columns: minmax(355px, .9fr) 1fr }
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
    .line.setup { display: grid; grid-template-columns: 1fr auto; gap: 10px }
    .origin { grid-column: 2; grid-row: 1 }
    .setup button { justify-self: end }
    .workspace:not(.fitted) { grid-template-columns: 1fr }
  }
</style>
