<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { msg } from "./i18n.ts";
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
  const channels = [["upper", msg("upper_face")], ["lower", msg("lower_face")], ["gaze", msg("gaze")]] as const;
  const gazeControls = [
    ["gain_x", msg("horizontal_gain")], ["gain_up", msg("up_gain")], ["gain_down", msg("down_gain")],
    ["yaw_offset", msg("horizontal_offset")], ["pitch_offset", msg("vertical_offset")],
  ] as const;
  const expressionControls = [
    ["jaw_gain", msg("mouth_gain")], ["smile_gain", msg("smile_gain")], ["smoothing_ms", msg("smoothing")],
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
        <h2 id="face-label">{msg("face_tracking")}</h2>
        <Help label={msg("face_tracking")} text={msg("allow_face_recording_and_eye_permissions_mic")}/>
      </div>
      <p id="face-status" role="status">{faceStatus(report)}</p>
    </div>
    <button class="switch" role="switch" aria-labelledby="face-label" aria-describedby="face-status"
      disabled={busy} aria-checked={settings.enabled} onclick={() => save({ enabled: !settings.enabled })}></button>
  </div>
  {#if error}
    <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={error} action={msg("face_settings_unchanged_refresh")}/></div>
  {/if}
  {#if live}
    <div class="channels" role="status" aria-label={msg("tracking_data")}>
      {#each channels as [key, name]}
        <span class={["badge", { online: report[key] }]}><i class="dot"></i>{name}{report[key] ? msg("valid") : msg("missing")}</span>
      {/each}
      {#if (native || eyeOnly) && report.eye_active !== null}
        <span class="badge">{msg("vrchat_eyes")}{report.eye_active ? msg("activated") : msg("not_active")}</span>
      {/if}
      {#if native && report.face_active !== null}
        <span class="badge">{msg("vrchat_face")}{report.face_active ? msg("activated") : msg("not_active")}</span>
      {/if}
    </div>
  {/if}
  <div class="options">
    <label class="route">{msg("output")}
      <select aria-label={msg("face_output")} value={settings.output} disabled={busy} onchange={e => outputChanged(e.currentTarget)}>
        <option value="vrchat">{msg("vrchat_direct_osc")}</option>
        <option value="paused">{msg("pause_output_preview_only")}</option>
        <option value="external">{msg("external_vrcft")}</option>
      </select>
      <ChevronDown size={15}/>
    </label>
    {#if settings.output === "vrchat" && !parameters && !eyeOnly}
      <div class="title-line">
        <span id="direct-label">{msg("separate_gaze")}</span>
        <Help label={msg("separate_gaze")} text={msg("native_face_avatars_only_send_head_relative")}/>
        <button class="switch" role="switch" aria-labelledby="direct-label" aria-checked={settings.direct_gaze}
          disabled={busy} onclick={() => save({ direct_gaze: !settings.direct_gaze })}></button>
      </div>
    {/if}
    <button class="link" aria-expanded={expanded} onclick={() => expanded = !expanded}>
      {msg("calibration_and_preview")}<ChevronDown size={15}/>
    </button>
  </div>
  {#if external}
    <p class="hint">{msg("run_vrcft_with_the_pico_1_0")}</p>
  {:else if parameters}
    <p class="hint">{msg("prefer_avatar_gaze_and_eyelid_shapes_missing")}</p>
  {:else if native && !settings.direct_gaze}
    <p class="hint">{msg("native_avatars_use_eyelook_only_vrchat_may")}</p>
  {/if}
  {#if expanded}
    <div class="calibration">
      <FacePreview {live} {report}/>
      <div class="controls">
        <div class="row">
          <div class="title-line">
            <strong>{msg("gaze_calibration")}</strong>
            <Help label={msg("gaze_calibration")} text={msg("positive_is_right_or_down_face_output")}/>
          </div>
          <button class="link" disabled={busy} onclick={reset}><RotateCcw size={14}/>{msg("reset_calibration")}</button>
        </div>
        {#each gazeControls as [key, name] (key)}
          {@render slider(key, name)}
        {/each}
        {#if !external}
          <div class="row expression">
            <strong>{msg("expression_calibration")}</strong>
            <div class="title-line">
              <span id="wink-label">{msg("hold_wink")}</span>
              <Help label={msg("hold_wink")} text={msg("keep_a_wink_during_brief_false_half")}/>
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
