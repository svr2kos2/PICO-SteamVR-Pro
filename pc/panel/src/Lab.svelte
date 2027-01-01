<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { msg } from "./i18n.ts";
  import { tick } from "svelte";
  import { FlaskConical, RotateCcw } from "@lucide/svelte";
  import { labDefaults, type Lab, type Snapshot } from "./model";

  let { core, settings, setLab, busy }: {
    core: Snapshot; settings: Lab; busy: boolean;
    setLab: (settings: Lab) => Promise<void>;
  } = $props();
  const features = $derived([
    [1, msg("constant_map"), msg("skip_opaque_mask_copies")],
    [2, msg("event_wake_alt"), msg("notify_core_when_encoding_completes")],
    [8, msg("fast_vulkan_composition"), msg("reduce_opaque_composition_cost")],
  ] as const);
  const stream = $derived(core.stream);
  const t = $derived(stream?.telemetry);
  const total = $derived(features.filter(([bit]) => settings.flags & bit).length + Number(!!settings.gaze_steps)
    + Number(!!(settings.flags & 16)));
  let error = $state("");
  let expanded = $state(false);
  async function toggle(event: MouseEvent & { currentTarget: HTMLButtonElement }) {
    const trigger = event.currentTarget;
    expanded = !expanded;
    if (expanded) {
      await tick();
      trigger.scrollIntoView({ block: "start" });
    }
  }

  async function update(change: Partial<Lab>) {
    error = "";
    try { await setLab({ ...settings, ...change }); }
    catch (e) { error = typeof e === "string" ? e : msg("failed_check_core"); }
  }
</script>

<button type="button" class="settings-card lab-toggle" aria-expanded={expanded}
  aria-controls={expanded ? "lab-settings" : undefined} onclick={toggle}>
  <FlaskConical size={17}/> {msg("stream_lab")}
  <small>{total ? total + msg("optimizations") : msg("optimizations_off")}</small>
  {#if t}<span>{t.fresh_fps.toFixed(1)} {msg("new_fps_reuse")} {t.reuse_pct.toFixed(1)}%</span>{/if}
  <b aria-hidden="true">{expanded ? "−" : "+"}</b>
</button>
{#if expanded}
  <section id="lab-settings" class="settings-card lab" aria-label={msg("stream_lab")}>
    {#if t}
      <dl>
        {#each [
          [msg("video_payload"), t.actual_mbps.toFixed(1) + " Mbps"],
          [msg("submitted_new"), t.xr_fps.toFixed(1) + " / " + t.fresh_fps.toFixed(1)],
          [msg("reuse_pose_errors"), t.reuse_pct.toFixed(1) + "% / " + t.pose_jitter_pct.toFixed(1) + "%"],
          [msg("decode_backlog_p95"), !t.fresh_fps ? "—" : t.backlog.toFixed(0) + msg("pairs")],
          [msg("composite_and_encode_p95"), t.encode_p95_ms.toFixed(2) + " ms"],
          [msg("tcp_round_trip"), t.tcp_rtt_ms == null ? "—" : t.tcp_rtt_ms.toFixed(2) + " ms"],
          [msg("tcp_retransmits"), t.tcp_retrans_bytes == null ? "—" : (t.tcp_retrans_bytes / 1024).toFixed(1) + " KiB"],
          [msg("tcp_in_flight"), t.tcp_in_flight == null ? "—" : (t.tcp_in_flight / 1024).toFixed(1) + " KiB"],
          [msg("receive_to_display_p95"), !t.fresh_fps ? "—" : t.receive_to_pred_p95_ms.toFixed(1) + " ms"],
          [msg("send_time_p95"), t.send_p95_ms.toFixed(2) + " ms"],
          [msg("receive_interval_p95"), !t.fresh_fps ? "—" : t.received_gap_p95_ms.toFixed(2) + " ms"],
          [msg("median_decode_l_r"), !t.fresh_fps ? "—" : t.decode_left_ms.toFixed(1) + " / " + t.decode_right_ms.toFixed(1) + " ms"],
          [msg("eye_dequeue_delta_p95"), !t.fresh_fps ? "—" : t.pair_gap_p95_ms.toFixed(2) + " ms"],
          [msg("stereo_decode_p95"), !t.fresh_fps ? "—" : t.decode_p95_ms.toFixed(2) + " ms"],
          [msg("receive_to_display"), !t.fresh_fps ? "—" : t.receive_to_pred_ms.toFixed(1) + " ms"],
          [msg("acquire_to_display"), !t.fresh_fps ? "—" : t.pick_to_pred_ms.toFixed(1) + " ms"],
          [msg("pose_to_display"), !t.fresh_fps ? "—" : t.pose_to_pred_ms.toFixed(1) + " ms"],
          [msg("arrival_phase"), t.phase_samples ? (t.phase_us / 1000).toFixed(2) + " ms" : "—"],
          [msg("phase_deviation_p90"), t.phase_samples ? (t.phase_spread_us / 1000).toFixed(2) + " ms" : "—"],
          [msg("fast_vulkan_composition"), t.opaque_pct == null ? "—" : t.opaque_pct.toFixed(1) + "%"],
        ] as item}
          <div><dt>{item[0]}</dt><dd>{item[1]}</dd></div>
        {/each}
      </dl>
      <p>{msg("last")} {t.samples} {msg("submissions_valid_phases")} {t.phase_samples} {msg("samples_positive_means_both_eyes_arrived_after")}</p>
    {:else}
      <p>{msg("waiting_for_stats_older_clients_use_compatibility")}</p>
    {/if}
    <fieldset disabled={busy}>
      <div class="options">
        {#each features as [bit, name, info]}
          <label class="toggle">
            <input type="checkbox" checked={!!(settings.flags & bit)}
              onchange={() => update({flags: settings.flags ^ bit})}/>
            <span>{name}<em>{info}</em></span>
          </label>
        {/each}
      </div>
      <div class="options">
        <label>{msg("gaze_hysteresis")}
          <select value={settings.gaze_steps} onchange={e => update({gaze_steps: +e.currentTarget.value})}>
            <option value={0}>{msg("disable")}</option><option value={1}>{msg("0_25_cells")}</option><option value={2}>{msg("0_5_cells")}</option>
          </select>
        </label>
        <label>{msg("video_transport")}
          <select value={settings.flags & 16} onchange={e => update({flags: (settings.flags & ~16) | +e.currentTarget.value})}>
            <option value={0}>{msg("tcp_full_frame")}</option><option value={16}>{msg("tcp_stereo_pipeline")}</option>
          </select>
        </label>
      </div>
      {#if settings.flags & 2}<p>{msg("event_wake")} {stream?.frame_event_active ? msg("enabled") : msg("driver_pending_or_polling")}</p>{/if}
      <div class="bottom">
        <p>{msg("changes_reset_when_the_core_restarts")}</p>
        <button type="button" onclick={() => update(labDefaults)}><RotateCcw size={14}/>{msg("restore_defaults")}</button>
      </div>
    </fieldset>
    {#if error}<p role="alert"><Diagnostic raw={error} action={msg("failed_check_core")}/></p>{/if}
  </section>
{/if}

<style>
  .lab {grid-column:1 / -1; padding-top:16px}
  .lab-toggle {
    display:grid; grid-template-columns:auto auto 1fr auto; justify-items:start;
    gap:4px 10px; min-height:50px; padding-block:8px; font-weight:600; scroll-margin-top:14px;
  }
  .lab-toggle:hover, .lab-toggle[aria-expanded=true] {border-color:var(--hover-border); background:var(--hover)}
  b, .bottom button {color:var(--blue)}
  .lab-toggle span, em, dt {font-size:12px; font-style:normal; color:var(--secondary); font-weight:400}
  .lab-toggle span {grid-column:1 / 4; font-variant-numeric:tabular-nums}
  small {background:var(--blue-bg); color:var(--blue-strong); padding:3px 9px; border-radius:9px}
  b {grid-column:4; grid-row:1; font-size:18px}
  .lab-toggle:has(span) b {grid-row:1 / 3}
  @container page (max-width:780px) {
    .lab-toggle {padding-inline:14px; column-gap:7px}
  }
  dl, .options {display:grid; grid-template-columns: repeat(auto-fit,minmax(168px,1fr)); gap:14px}
  dl {padding:16px; margin:0; background:var(--inset); border-radius:10px}
  dd {font-variant-numeric:tabular-nums; font-size:16px; font-weight:600; margin:4px 0 0}
  fieldset {border:none; padding:0; min-width:0; margin:0}
  .options {border-top:1px solid var(--border); padding-top:16px; margin:16px 0}
  .toggle, .bottom {display:flex; gap:9px; align-items:center}
  .toggle {cursor:pointer}
  .toggle input {width:17px; height:17px; accent-color:var(--blue); margin:0; flex-shrink:0}
  em {display:block; margin-top:3px}
  select {display:block; width:100%; margin-top:6px; background: var(--surface); border:1px solid var(--control-border); border-radius:7px; padding:7px}
  .bottom {justify-content:space-between; padding-bottom:16px}
  .bottom button {white-space:nowrap; padding:7px 10px; background:var(--blue-bg); border-radius:8px}
  .lab p[role=alert] {color:var(--danger); margin-bottom:12px}
</style>
