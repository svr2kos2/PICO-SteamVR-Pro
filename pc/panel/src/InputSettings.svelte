<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { dashboard } from "./dashboard";
  import { invoke } from "@tauri-apps/api/core";
  import { displayModule, targetName } from "./gestureLabels";
  import { msg } from "./i18n.ts";
  import { ChevronDown, CircleAlert, ExternalLink, FileUp, Gamepad2, Hand, RotateCcw, Settings2, Trash2 } from "@lucide/svelte";
  import {
    currentFusionSources, fusionNote, fusionOptions, gestureKinds, type DialChange, type FaceChange, type GestureChange, type Snapshot,
  } from "./model";
  import GestureSettings from "./GestureSettings.svelte";
  import GestureTargets from "./GestureTargets.svelte";
  import Help from "./Help.svelte";
  import DialSettings from "./DialSettings.svelte";
  import FaceSettings from "./FaceSettings.svelte";

  let { core, busy, error, edit, dialError, faceError, showSection, fusionError, setFusion }: {
    core: Snapshot;
    busy: boolean;
    error: string;
    dialError: string;
    faceError: string;
    showSection: (section: "passthrough") => void;
    fusionError: string;
    setFusion: (preset: string) => Promise<void>;
    edit: (change: GestureChange | DialChange | FaceChange) => Promise<boolean>;
  } = $props();

  const stream = $derived(core.phase === "streaming" ? core.stream : null);
  const fusion = $derived(fusionNote(core));
  const presets = $derived(fusionOptions(core));
  const activeInputs = $derived(currentFusionSources(core));
  const fusionHelp = $derived(
    msg("use_personal_steamvr_enable_pico_hands_and") +
    msg("presets_match_one_model_auto_checks_presets") +
    msg("pick_up_a_controller_for_dashboard_laser")
  );
  const gestureHints: Record<string, string> = $derived({
    "psvrp.pinch": msg("pinch_info"),
    "psvrp.index": msg("look_and_pinch_thumb_and_index_to"),
    "psvrp.swipes": msg("extend_left_index_and_middle_fingers_only"),
    "psvrp.middle": msg("extend_index_and_pinch_middle_finger_with") +
      msg("pinch_at_center_down_or_forward_pushes") +
      msg("vrchat_uses_left_move_and_right_rotate"),
  });
  const modules = $derived(core.gestures?.modules.map(displayModule) ?? []);
  const names = $derived(new Map(core.gestures?.destinations.map(d => [d.id, targetName(d)])));
  const sources = $derived.by(() => {
    const ports = new Map<string, string>();
    for (const m of modules) {
      for (const output of m.outputs) {
        for (const target of output.targets) {
          if (target.startsWith("module:")) ports.set(target, m.name + " · " + output.name);
        }
      }
    }
    return ports;
  });
  let confirming = $state<{ remove: string } | "reset" | null>(null);
  let bindings = $state<"idle" | "opening" | "failed">("idle");
  async function openBindings() {
    confirming = null;
    bindings = "opening";
    try {
      await invoke("open_steamvr_bindings");
      bindings = "idle";
    } catch {
      bindings = "failed";
    }
  }
  let configuring = $state("");
  let compatibility = $state(false);
  const configured = $derived(modules.find(m => m.id === configuring));
  let editing = $state<{ id: string; output: string } | null>(null);
  const selected = $derived(modules.find(m => m.id === editing?.id));
  const output = $derived(selected?.outputs.find(o => o.id === editing?.output));
</script>

  <section class="settings-card fusion" aria-labelledby="fusion-label">
    <div class="option">
      <span class="tile"><Gamepad2 size={18}/></span>
      <div class="fusion-info">
        <div class="title-line">
          <h2 id="fusion-label">{msg("auto_controller_fusion")}</h2>
          <Help label={msg("auto_controller_fusion")} text={fusionHelp}/>
        </div>
        <div id="fusion-note">
          {#if presets.unavailable}
            <p role="status">{msg("preset_missing_select_another")}</p>
          {/if}
          {#if core.private_steamvr}
            <p>{msg("disable_private_steamvr_in_settings")}</p>
          {:else if !fusion && !presets.unavailable}
            <p>{msg("applies_next_steamvr_launch")}</p>
          {/if}
          {#if fusion}<p role="status">{fusion}</p>{/if}
          {#if activeInputs.length}
            <div class="fusion-sources" role="status" aria-label={msg("current_input_source")}>
              <span>{msg("current_input")}</span>
              {#each activeInputs as input (input.hand)}
                <span class={["badge", { online: input.tracked }]}>
                  <i class="dot"></i>{input.hand} · {input.source}
                </span>
              {/each}
            </div>
          {/if}
        </div>
      </div>
        <div class="preset">
          <select aria-labelledby="fusion-label" aria-describedby="fusion-note" value={core.fusion_preset}
            disabled={busy || (core.private_steamvr && core.fusion_preset === "off")}
            onchange={(e) => {
              const next = e.currentTarget.value;
              // Keep the last saved value visible until the core confirms the change.
              e.currentTarget.value = core.fusion_preset ?? "";
              if (next !== core.fusion_preset) void setFusion(next);
            }}>
            {#each presets.names as [id, name] (id)}
              <option value={id} disabled={(core.private_steamvr && id !== "off") || (presets.unavailable && id === core.fusion_preset)}>{name}</option>
            {/each}
          </select>
          <ChevronDown size={15}/>
        </div>
    </div>
    {#if fusionError}
      <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={fusionError} action={msg("settings_unconfirmed_refresh")}/></div>
    {/if}
  </section>

{#if core.face}
  <FaceSettings report={core.face} error={faceError} {busy} {edit} />
{/if}

{#if core.dial && core.capture}
  <DialSettings dial={core.dial} capture={core.capture} passthrough={core.passthrough}
    setup={core.headset_setup} input={stream?.headset_input} streaming={!!stream} {busy} {edit} {showSection} error={dialError} />
{/if}

<div class="toolbar">
  <div class="card-title">
    <span class="tile"><Hand size={18}/></span>
    <h2 id="gestures-label">{msg("gesture_modules")}</h2>
    <Help label={msg("gesture_modules")} text={msg("imported_wasm_modules_start_disabled_assign_compatible")}/>
  </div>
  {#if core.gestures}
    <button class="link" disabled={busy} onclick={() => confirming = "reset"}>
      <RotateCcw size={15}/>{msg("restore_defaults")}
    </button>
    {#if !dashboard}
      <div class="module-actions">
        <button class="secondary" disabled={busy || bindings === "opening"} onclick={openBindings}>
          <ExternalLink size={16}/>{msg("steamvr_bindings")}
        </button>
        <button class="primary" disabled={busy} onclick={() => {
          confirming = null;
          edit({ command: "import_gesture" });
        }}><FileUp size={16}/>{msg("import_module")}</button>
      </div>
    {/if}
  {/if}
</div>

{#if bindings === "failed"}
  <div class="notice" role="alert"><CircleAlert size={17}/>{msg("steamvr_bindings_failed")}</div>
{/if}
{#if (error && !editing) || core.gestures?.error}
  <div class="notice" role="alert">
    <CircleAlert size={17}/><Diagnostic raw={error || core.gestures?.error || ""} action={msg("gestures_unchanged_refresh")}/>
  </div>
{/if}
{#if core.gestures?.restart_required}
  <div class="notice" role="status"><CircleAlert size={17}/>{msg("input_devices_changed_exit_game_and_restart")}
    <Help label={msg("restart_stream")} text={msg("quit_game_stop_stream_in_overview_start")}/>
  </div>
{/if}
{#if confirming === "reset"}
  <div class="notice confirm">
    <span>{msg("restore_bundled_modules_and_targets_imports_stay")}</span>
    <button disabled={busy} onclick={() => confirming = null}>{msg("cancel")}</button>
    <button class="link" disabled={busy} onclick={() => {
      confirming = null;
      edit({ command: "reset_gestures" });
    }}>{msg("confirm_restore")}</button>
  </div>
{/if}

{#each modules as gesture (gesture.id)}
  <section class="settings-card module" aria-label={gesture.name}>
    <div class="module-top">
      <h3>{gesture.name}</h3>
      {#if gesture.builtin && gestureHints[gesture.id]}
        <Help label={gesture.name} text={gestureHints[gesture.id]}/>
      {/if}
      <span class="source">{gesture.builtin ? msg("bundled") : msg("imported")}</span>
      {#if !gesture.builtin}
        <span class="identifier">{gesture.id}</span>
        <button class="remove" aria-label={msg("remove_gesture", gesture.name)} disabled={busy}
          onclick={() => confirming = { remove: gesture.id }}><Trash2 size={15}/>{msg("remove")}</button>
      {/if}
      {#if gesture.settings?.length}
        <button class="secondary configure" disabled={busy} aria-haspopup="dialog"
          onclick={() => { confirming = null; configuring = gesture.id; }}>
          <Settings2 size={15}/>{msg("settings")}
        </button>
      {/if}
      <button class="switch" role="switch" aria-label={msg("activate_gesture", gesture.name)}
        aria-checked={gesture.enabled} disabled={busy} onclick={() => {
          confirming = null;
          edit({ command: "enable_gesture", args: { id: gesture.id, enabled: !gesture.enabled } });
        }}></button>
    </div>
    {#if gesture.error}
      <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={gesture.error} action={msg("paused")}/></div>
    {/if}
    {#if confirming && confirming !== "reset" && confirming.remove === gesture.id}
      <div class="notice confirm">
        <span>{msg("remove_module_and_bindings_original_file_stays")}</span>
        <button disabled={busy} onclick={() => confirming = null}>{msg("cancel")}</button>
        <button class="danger" disabled={busy} onclick={() => {
          confirming = null;
          edit({ command: "remove_gesture", args: { id: gesture.id } });
        }}>{msg("confirm_removal")}</button>
      </div>
    {/if}
    {#each gesture.inputs as input (input.id)}
      <div class="input-port">
        <span class="kind">{msg("input_alt")} {gestureKinds[input.kind]}</span>
        <span class="name">{input.name}</span>
        <span class="origin">{sources.get("module:" + gesture.id + ":" + input.id) ?? msg("disconnected")}</span>
      </div>
    {/each}
    {#each gesture.outputs.filter(o => gesture.id !== "psvrp.pinch" || compatibility || o.kind === "button") as output (output.id)}
      {const active = $derived(!!stream?.hands_enabled && gesture.enabled && !gesture.error && output.active)}
      <div class="output">
        <span class="kind">{msg("output_alt")} {gestureKinds[output.kind]}</span>
        <span class="name">{output.name}</span>
        <span class={["badge", { online: active }]}><i class="dot"></i>
          {active ? (output.kind === "button" ? msg("triggered") : output.value.toFixed(2)) :
            gesture.error ? msg("paused") : gesture.enabled ? msg("armed") : msg("deactivated")}
        </span>
        <button class="targets" aria-haspopup="dialog"
          aria-label={gesture.name + " · " + output.name + msg("targets")} disabled={busy}
          onclick={() => {
            confirming = null;
            editing = { id: gesture.id, output: output.id };
          }}>
          {#each output.targets as target (target)}
            <span>{names.get(target) ?? target}</span>
          {:else}
            <span class="empty">{msg("unlinked")}</span>
          {/each}
          <ChevronDown size={15} />
        </button>
      </div>
    {/each}
    {#if gesture.id === "psvrp.pinch"}
      <button class="link compat" aria-expanded={compatibility} onclick={() => compatibility = !compatibility}>
        {msg("compat_ports")}<ChevronDown size={14}/>
      </button>
    {/if}
  </section>
{/each}

{#if configured}
  <GestureSettings module={configured} {busy} {edit} {error} close={() => configuring = ""}/>
{/if}

{#if core.gestures && selected && output}
  <GestureTargets gestures={core.gestures} module={selected} {output} {sources} {error} {busy} {edit}
    close={() => editing = null} />
{/if}

<style>
  .fusion-sources, .module-top, .toolbar {
    display: flex; align-items: center; gap: 12px;
  }
  .fusion-info { flex: 1; min-width: 0; overflow-wrap: anywhere }
  .module { padding-block: 15px }
  h2 { font-size: 16px }
  .preset { position: relative; width: min(210px, 36%); min-width: 0 }
  .preset select {
    appearance: none; width: 100%; padding: 7px 34px 7px 12px; font-size: 13px;
    background: var(--surface); border: 1px solid var(--control-border); border-radius: 9px; text-overflow: ellipsis;
  }
  .preset select:disabled { background: var(--inset-bg); color: var(--secondary) }
  .preset :global(svg) { position: absolute; right: 12px; top: 50%; transform: translateY(-50%); pointer-events: none }
  .fusion-sources { gap: 6px 14px; margin-top: 6px; flex-wrap: wrap; font-size: 13px }
  .fusion-sources .badge { white-space: normal }
  .fusion-sources .dot { flex-shrink: 0 }
  .toolbar { margin: 20px 0 12px; gap: 10px 12px; flex-wrap: wrap; justify-content: flex-end }
  .module-actions { display: flex; gap: 10px }
  .toolbar .card-title { margin-right: auto }
  .toolbar .primary, .toolbar .secondary { border-radius: 9px; padding: 8px 12px }
  .toolbar .secondary { padding: 7px 11px }
  .toolbar button:disabled, .remove:disabled, .targets:disabled { opacity: .55 }
  .module + .module { margin-top: 12px }
  .module-top { gap: 8px; margin-bottom: 5px }
  .source { background: var(--subtle); padding: 2px 7px; border-radius: 5px }
  .module-top h3, .identifier, .name { overflow-wrap: anywhere; min-width: 0 }
  .source, .kind { font-size: 12px; color: var(--secondary); flex-shrink: 0 }
  .identifier { font-size: 12px; color: var(--secondary) }
  .remove { margin-left: auto; flex-shrink: 0; font-size: 13px; color: var(--secondary); gap: 5px }
  .remove:hover, .danger { color: var(--danger) }
  .configure { margin-left: auto; font-size: 13px; padding: 5px 10px; gap: 5px }
  .remove + .configure { margin-left: 4px }
  .compat { margin-top: 5px; font-size: 13px; gap: 5px }
  .compat[aria-expanded=true] :global(svg) { transform: rotate(180deg) }
  .configure + .switch, .remove + .switch { margin-left: 8px }
  .module .notice { margin: 10px 0 0 }
  .confirm span { margin-right: auto }
  .confirm button { flex-shrink: 0 }
  .output, .input-port {
    display: grid; grid-template-columns: 78px minmax(0, 1fr) 68px min(45%, 300px);
    align-items: center; gap: 12px; padding: 8px 0;
  }
  .origin { grid-column: span 2; text-align: right; color: var(--secondary); font-size: 13px; overflow-wrap: anywhere }
  :is(.output, .input-port):last-child { padding-bottom: 0 }
  :is(.output, .input-port) + :is(.output, .input-port) { border-top: 1px solid var(--border) }
  .badge { font-variant-numeric: tabular-nums }
  .targets {
    border: 1px solid var(--control-border); border-radius: 9px; position: relative;
    min-height: 34px; padding: 5px 32px 5px 6px; font-size: 13px;
    flex-wrap: wrap; justify-content: flex-start; gap: 4px; text-align: left;
  }
  .targets span { padding: 2px 7px; color: var(--blue-strong); background: var(--blue-bg); border-radius: 5px; overflow-wrap: anywhere }
  .targets .empty { color: var(--secondary); background: transparent }
  .targets:hover:not(:disabled) { border-color: light-dark(#7596e9, var(--hover-border)) }
  .targets :global(svg) { position: absolute; right: 10px; color: var(--secondary) }
  @media (max-width: 720px) {
    .fusion-sources { gap: 6px 9px }
    .identifier { display: none }
    .output { gap: 8px }
  }
  @media (max-height: 700px) {
    .module { padding-block: 12px }
    .toolbar { margin: 14px 0 10px }
  }
</style>
