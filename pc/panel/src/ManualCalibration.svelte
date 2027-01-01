<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { msg, quantity } from "./i18n.ts";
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
  const disabled = $derived(busy || alignment.external_active || alignment.current?.external || confirming || session?.measuring);
  const device = $derived(targets.find(t => t.serial === (session?.serial ?? serial)));
  const nextStep = $derived.by(() => {
    if (!session || !device?.valid) return msg("restore_headset_and_device_tracking");
    if (session.measuring) return msg("preparing_keep_device_steady");
    if (session.fitted || !session.ready) return msg("steady_offset");
    if (session.points.length >= 128) return msg("128_sample_limit_delete_a_sample_first");
    if (session.fit) return msg("resample_large_residuals_before_applying_apply_immediately");
    return session.points.length < 3 ? msg("align_to_the_object_sample_at_least") : msg("fit_more");
  });
  const setupHelp = $derived(msg("start_from_current_transform_without_an_anchor"));
  const sampleHelp = $derived(msg("use_passthrough_hold_still_and_align_the"));

  $effect(() => {
    if (session) serial = session.serial;
  });

  function deviceName(t: ManualTarget) {
    const kind = t.tracker ? "Tracker" : t.role === "left" ? msg("left_controller") : t.role === "right" ? msg("right_controller") : msg("hand_controller");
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
      {#if session?.fitted}
        <span class="tile"><LoaderCircle class="spin" size={16}/></span>
        <h3 id="manual-title" role="status">{msg("confirming_fit")}</h3>
      {:else}
        <span class="tile"><Crosshair size={16}/></span>
        <h3 id="manual-title">{msg("multi_point_calibration")}</h3>
        <Help label={msg("multi_point_calibration")} text={session ? sampleHelp : setupHelp}/>
      {/if}
    </div>
    {#if !session}
      <select aria-label={msg("lighthouse_sampling_device")} disabled={disabled || !targets.length}
        bind:value={() => device?.serial ?? "", value => serial = value}>
        <option value="">{targets.length ? msg("select_lighthouse_device") : msg("waiting_for_controller_or_tracker")}</option>
        {#each targets as target (target.serial)}
          <option value={target.serial}>{deviceName(target)} · {target.valid ? msg("located_alt") : msg("not_located")}</option>
        {/each}
      </select>
      <button class="secondary" disabled={disabled || !alignment.can_manual || !device?.valid}
        onclick={() => send({ action: "start", serial })}>
        <Crosshair size={16}/>{msg("start_calibration")}
      </button>
    {:else}
      <span class="device">{device ? deviceName(device) : session.serial}</span>
      {#if confirming}
        <span>{msg("discard")} {session.points.length} {quantity(session.points.length, "one_sample", "samples")}</span>
        <button class="link" disabled={busy} onclick={() => ending = null}>{msg("continue_calibration")}</button>
        <button class="secondary" disabled={busy} onclick={() => send({ action: "end", id: session.id })}>{msg("confirm_discard")}</button>
      {:else}
        <button class="secondary" disabled={busy} data-tooltip={msg("restore_previous_transform_and_unlock_controller")}
          onclick={() => !session.fitted && session.points.length
            ? ending = session.id : send({ action: "end", id: session.id })}>
          {msg("cancel_calibration")}
        </button>
      {/if}
    {/if}
  </div>
  {#if !session}
    {#if alignment.external_active || alignment.current?.external}
      <p>{msg("remove_external_transform_to_restart")}</p>
    {:else if device && !device.valid}
      <p>{msg("keep_headset_and_device_tracked")}</p>
    {:else if !alignment.can_manual && device}
      <p>{msg("checking_room_and_transform")}</p>
    {/if}
  {:else if session.fitted}
    {#if error || session.message}
      <p class="warning" role="alert"><Diagnostic raw={error || session.message} action={error ? msg("alignment_incomplete_refresh") : nextStep}/></p>
    {:else if !device?.valid}
      <p role="status">{msg("waiting_for_tracking_recovery")}</p>
    {/if}
  {:else}
    {#if session.measuring}
      <p role="status">{device?.valid ? msg("preparing_keep_device_steady") : msg("waiting_for_tracking_recovery")}</p>
    {/if}
    <div class="workspace">
      <div class="controls">
        <div class="line">
          <strong>{msg("offset_from_start_mm")}</strong>
          <button class="link" disabled={disabled || !session.ready}
            data-tooltip={msg("place_origin_0_5_m_ahead_of")} onclick={() => send({ action: "center", id: session.id })}>
            <Locate size={15}/>{msg("bring_in_front")}
          </button>
          <button class="link" disabled={disabled} data-tooltip={msg("clear_adjustments_and_return_to_start")}
            onclick={() => send({ action: "offset", id: session.id, offset_mm: [0, 0, 0] })}>
            <RotateCcw size={14}/>{msg("zero")}
          </button>
        </div>
        {#each ["X", "Y", "Z"] as axis, i}
          {const mm = $derived(session.offset_mm[i])}
          <div class="axis">
            <label for={"manual-" + axis}>{axis}</label>
            {#each [-100, -10, -1, 0, 1, 10, 100] as step}
              {#if step === 0}
                <input id={"manual-" + axis} type="number" min="-50000" max="50000" required step="any"
                  aria-label={axis + msg("axis_offset_mm")} value={Number(mm.toFixed(2))} disabled={disabled}
                  onkeydown={e => { if (e.key === "Enter") e.currentTarget.blur(); }}
                  onchange={e => commit(e.currentTarget, i)}/>
              {:else}
                <button class="secondary" disabled={disabled || Math.abs(mm + step) > 50000}
                  aria-label={axis + msg("axis") + (step < 0 ? msg("decrease") : msg("increase")) + Math.abs(step) + msg("mm")}
                  onclick={() => offset(i, mm + step)}>{step < 0 ? "−" : "+"}{Math.abs(step)}</button>
              {/if}
            {/each}
          </div>
        {/each}
        <div class="line sample">
          <span>{msg("pico_space_x_right_y_up_z")}</span>
          <button class="primary" disabled={disabled || !session.ready || session.points.length >= 128}
            onclick={() => send({ action: "sample", id: session.id })}><Crosshair size={16}/>{msg("sample")}</button>
        </div>
      </div>
      <div>
        <div class="line summary">
          <strong>{msg("samples_alt")} {session.points.length}</strong>
          {#if session.fit}
            <span>{msg("rms")} {session.fit.rms_mm.toFixed(1)} mm</span>
            <span>{msg("max")} {session.fit.max_mm.toFixed(1)} mm</span>
          {/if}
        </div>
        {#if session.points.length}
          <div class="points">
            <table aria-label={msg("calibration_samples")}>
              <thead><tr>
                <th scope="col">{msg("index")}</th>
                <th scope="col">{msg("coordinates")}</th>
                {#each ["X", "Y", "Z"] as axis}<th scope="col">{axis} (m)</th>{/each}
                <th scope="col">{msg("residual")}</th>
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
                      <button aria-label={msg("delete_sample") + n} disabled={disabled}
                        onclick={() => send({ action: "remove", id: session.id, index: n - 1 })}><Trash2 size={15}/></button>
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {:else if !session.measuring}
          <p>{msg("align_to_the_object_sample_at_least")}</p>
        {/if}
      </div>
    </div>
    {#if error}
      <p class="warning" role="alert"><Diagnostic raw={error} action={msg("alignment_incomplete_refresh")}/></p>
    {:else if session.message}
      <p role="status"><Diagnostic raw={session.message} action={nextStep}/></p>
    {:else if !session.ready && !session.measuring}
      <p role="status">{device?.valid ? msg("waiting_for_preview_offset_confirmation") : msg("restore_headset_and_device_tracking")}</p>
    {:else if session.points.length >= 128}
      <p role="status">{msg("128_sample_limit_delete_a_sample_first")}</p>
    {/if}
    {#if session.fit}
      <div class="result">
        <PoseRow source={msg("fit_result_m")} matrix={session.fit.transform}/>
      </div>
      <div class="line">
        <p class="title-line">{msg("apply_to_finish_calibration")}
          <Help label={msg("fit_result")} text={msg("resample_large_residuals_before_applying_apply_immediately")}/>
        </p>
        <button class="primary" disabled={disabled || !session.ready}
          onclick={() => send({ action: "apply", id: session.id })}>{msg("apply_fit")}</button>
      </div>
    {/if}
  {/if}
</section>

<style>
  .manual { font-size: 13px; font-variant-numeric: tabular-nums; overflow-wrap: anywhere }
  .line { display: flex; gap: 6px 12px; align-items: center; flex-wrap: wrap }
  .line > :first-child, .device { margin-right: auto }
  .device, .summary span, .sample span, thead, td div:first-child { color: var(--secondary) }
  p.warning { color: var(--warning) }
  select, input { border: 1px solid var(--control-border); border-radius: 8px; color: inherit; background: var(--surface); min-width: 0; font: inherit }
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
  thead { position: sticky; top: 0; background: var(--surface) }
  th, td { padding: 5px 4px; line-height: 1.5; font-weight: 500 }
  tbody tr { border-top: 1px solid var(--border) }
  td button { padding: 6px; color: var(--secondary) }
  td button:hover:enabled { color: var(--danger); background: var(--danger-bg) }
  .result { margin: 12px 0; background: var(--inset-bg); border-radius: 9px; overflow: auto }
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
