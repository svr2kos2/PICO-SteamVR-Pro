<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { msg } from "./i18n.ts";
  import { CircleAlert, CircleGauge, Square, SquareCheck } from "@lucide/svelte";
  import Help from "./Help.svelte";
  import {
    captureOptions, captureStatus, missingSession, type Capture, type Dial, type DialChange, type HeadsetInput, type HeadsetSetup, type Passthrough,
  } from "./model";

  let { dial, capture, passthrough, setup, input, streaming, busy, edit, error, showSection }: {
    dial: Dial;
    capture: Capture;
    passthrough: Passthrough | undefined;
    setup: HeadsetSetup | undefined;
    input: HeadsetInput | null | undefined;
    streaming: boolean;
    busy: boolean;
    edit: (change: DialChange) => Promise<boolean>;
    error: string;
    showSection: (section: "passthrough") => void;
  } = $props();

  const active = $derived(streaming && input?.live && input.authorized && input.bound && input.focused &&
    !input.paused && (input.rotating || !!input.intercept || input.navigation));
  const rotationEnabled = $derived(!!(capture.settings & 16));
  const rotationHelp = $derived(dial.rotation === "passthrough" ? msg("turn_left_to_increase_passthrough") :
    dial.rotation === "headset_brightness" ? msg("brightness_help") :
    dial.rotation === "volume" ? msg("turn_right_for_higher_volume") : msg("turn_right_for_higher_brightness"));
  const pressEnabled = $derived(!!(capture.settings & 2));
  const usesPassthrough = $derived((rotationEnabled && dial.rotation === "passthrough") ||
    (pressEnabled && dial.press === "passthrough_toggle"));
  const report = $derived(streaming && input?.live ? input : null);
  const display = $derived(report?.brightness);
  let preview = $state<number | null>(null);

  function setBrightness(percent: number) {
    preview = null;
    void edit({ command: "set_headset_brightness", args: { percent } });
  }

  const needsGrant = $derived(report && !(report.accessibility ?? report.authorized));
  const rebinding = $derived(setup?.rebind && setup.busy);

  function select(field: "rotation" | "press", element: HTMLSelectElement) {
    const value = element.value;
    element.value = dial[field];
    if (value !== dial[field]) {
      void edit({ command: "set_dial", args: { settings: { ...dial, [field]: value } } });
    }
  }

  function control(action: number) {
    void edit({ command: "headset_control", args: { action } });
  }
</script>

<section class="settings-card dial" aria-labelledby="dial-label">
  <div class="card-title">
    <span class="tile"><CircleGauge size={18}/></span>
    <h2 id="dial-label">{msg("headset_buttons")}</h2>
    <Help label={msg("headset_buttons")} text={msg("enable_rotation_or_dial_press_below_to") +
      (rotationEnabled ? msg("facing_the_dial") + rotationHelp : "")}/>
  </div>
  <div>
    <div class="mapping">
      <label>{msg("rotate")}
        <select value={rotationEnabled ? dial.rotation : ""} disabled={busy || !rotationEnabled}
          aria-describedby={rotationEnabled ? undefined : "dial-control-16"}
          onchange={e => select("rotation", e.currentTarget)}>
          {#if !rotationEnabled}<option value="">{msg("enable_dial_control_below")}</option>{/if}
          <option value="passthrough">{msg("passthrough_strength")}</option>
          <option value="volume">{msg("stream_volume")}</option>
          <option value="headset_brightness" disabled={!!report && !display?.writable}>{msg("headset_brightness")}</option>
          <option value="brightness">{msg("stream_brightness")}</option>
        </select>
      </label>
      <label>{msg("press")}
        <select value={pressEnabled ? dial.press : ""} disabled={busy || !pressEnabled}
          aria-describedby={pressEnabled ? undefined : "dial-control-2"}
          onchange={e => select("press", e.currentTarget)}>
          {#if !pressEnabled}<option value="">{msg("enable_dial_control_below")}</option>{/if}
          <option value="off">{msg("unassigned")}</option>
          <option value="passthrough_toggle">{msg("toggle_passthrough")}</option>
        </select>
      </label>
    </div>
    {#if display}
      <div class="brightness">
        <label for="headset-level">{msg("headset_brightness")}</label>
        <Help label={msg("headset_brightness")} text={msg("brightness_help")}/>
        <input id="headset-level" type="range" min="4" max="100" step="1" disabled={busy || !display.writable}
          value={preview ?? display.percent} oninput={e => preview = e.currentTarget.valueAsNumber}
          onchange={e => setBrightness(e.currentTarget.valueAsNumber)}
          onblur={() => preview = null} onpointercancel={() => preview = null}/>
        <output for="headset-level">{preview ?? display.percent}%</output>
      </div>
      {#if !display.writable}<p class="warning">{msg("brightness_permission")}</p>
      {:else if display.adb}
        <p class={{ warning: display.failed }} role="status">{msg(display.failed ? "brightness_adb_failed" : "brightness_adb")}</p>
      {/if}
    {/if}
    {#if usesPassthrough && passthrough && !passthrough.enabled}
      <p class="warning">{msg("passthrough_off")}
        <button id="dial-environment-link" class="link" onclick={() => showSection("passthrough")}>{msg("open_environment_passthrough")}</button>
      </p>
    {/if}

    <div class="capture">
      <div class="row">
        <div class="title-line">
          <strong>{msg("headset_control")}</strong>
          <Help label={msg("headset_control")} text={msg("button_takeover")}/>
        </div>
        <span class={["badge", { online: active }]} role="status">
          <i class="dot"></i>{captureStatus(input, streaming)}
        </span>
        {#if input?.live && input.paused}
          <button class="link" disabled={busy || input.pending || !input.authorized}
            onclick={() => control(33)}>{msg("resume_control")}</button>
        {/if}
      </div>
      <div class="options" role="group" aria-label={msg("controls_saved_on_pc")}>
        {#each captureOptions as option (option.bit)}
          {const checked = $derived(!!(capture.settings & option.bit))}
          <button id={"dial-control-" + option.bit} role="checkbox" aria-checked={checked} disabled={busy}
            onclick={() => control(capture.settings ^ option.bit)}>
            {#if checked}<SquareCheck size={16}/>{:else}<Square size={16}/>{/if}
            {option.name}
          </button>
        {/each}
      </div>
      {#if input?.live}
        {#if input.pending}
          <p role="status">{msg("syncing_to_headset")}</p>
        {:else if input.failed}
          <p role="alert">{msg("no_confirmation_check_accessibility_service")}</p>
        {/if}
      {/if}
      {#if (pressEnabled || capture.home) && !input?.paused}<p>{msg("hold_dial_3_s_to_pause_control")}</p>{/if}

      {#if streaming && input?.live}
          {#if input.accessibility === true && input.service_bound === false}
            <p role="status">{msg("accessibility_allowed_waiting_for_service")}</p>
            {#if input.allow_input && input.authorized && !input.bound && !rebinding}
              <div class="adb-bar">
                <p id="dial-rebind-note">{msg("return_to_streaming_or_reconnect_if_still")}</p>
                {#if setup?.rebind !== undefined && !missingSession(setup)}
                  <button class="secondary" aria-describedby="dial-rebind-note" disabled={busy || setup.busy || !setup.can_configure}
                    onclick={() => void edit({ command: "rebind_headset" })}>{msg("rebind_via_adb")}</button>
                {/if}
              </div>
            {/if}
          {/if}
          {#if !rebinding && (needsGrant || input.power_allowlisted === false)}
            {#if !setup || missingSession(setup)}
              <p class="warning" role="status">{msg(needsGrant ? "reconnect_for_access" : "reconnect_for_power")}</p>
            {:else}
              <div class="adb-bar">
                <p class="warning" id="dial-setup-note">
                  {#if needsGrant}{msg("install_psvrp_headset_input_and_allow_accessibility")}{/if}
                  {#if input.power_allowlisted !== true}
                    {needsGrant ? msg("exclude_only_the_input_service") : msg("exclude_psvrp_headset_input")}{msg("from_battery_optimization_may_increase_standby_drain")}
                  {/if}
                </p>
                <button id="dial-enable-accessibility" class="primary" aria-describedby="dial-setup-note"
                  disabled={busy || setup.busy || !setup.can_configure}
                  onclick={() => void edit({ command: "configure_headset" })}>
                  {#if needsGrant}{setup.busy ? msg("enabling") : msg("enable_via_adb")}
                  {:else}{setup.busy ? msg("adding") : msg("exempt_via_adb")}{/if}
                </button>
              </div>
            {/if}
          {/if}
          {#if setup?.message && (setup.rebind || needsGrant || input.power_allowlisted !== true)}
            <p role="status"><Diagnostic raw={setup.message} action={msg("adb_verify")}/></p>
          {/if}
          {#if setup?.error}<div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={setup.error} action={msg("retry_adb")}/></div>{/if}
      {/if}
    </div>

    <div class="option home-setting">
      <div>
        <div class="title-line">
          <h3 id="home-capture">{msg("override_home")}</h3>
          <Help label={msg("override_home")} text={msg("independently_blocks_the_dial_home_popup_and")}/>
        </div>
        <p id="home-note" role="status">
          {#if !report}{msg("syncs_automatically_on_connection")}
          {:else if report.paused}{msg("returned_to_system")}
          {:else if report.navigation}{msg("home_blocked")}
          {:else if capture.home && !report.authorized}{msg("waiting_for_accessibility_service")}
          {:else if capture.home}{msg("waiting_for_headset_control")}
          {:else}{msg("system_controlled")}
          {/if}
        </p>
      </div>
      <button class="switch" role="switch" aria-labelledby="home-capture" aria-describedby="home-note"
        aria-checked={capture.home} disabled={busy}
        onclick={() => void edit({ command: "set_home_capture", args: { enabled: !capture.home } })}></button>
    </div>

    {#if error}<div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={error} action={msg("retry_buttons")}/></div>{/if}
  </div>
</section>

<style>
  .dial { padding-block: 15px }
  h2 { font-size: 16px }
  p.warning { color: var(--warning) }
  .mapping { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(205px, 100%), 1fr)); gap: 10px 20px; margin-top: 12px }
  label { display: flex; align-items: center; gap: 12px }
  select { flex: 1; min-width: 0; padding: 7px 9px; border: 1px solid var(--control-border); border-radius: 9px; background: var(--surface) }
  .brightness { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; margin-top: 14px }
  .brightness input { flex: 1; min-width: 90px; accent-color: var(--blue) }
  .brightness output { min-width: 4ch; text-align: right; font-variant-numeric: tabular-nums }
  .capture { margin-top: 13px; padding-top: 12px; border-top: 1px solid var(--border) }
  .row { flex-wrap: wrap; row-gap: 6px }
  .link { margin-left: auto; padding: 2px 0; font-size: 13px }
  .options { display: flex; align-items: center; flex-wrap: wrap; gap: 6px 18px; margin: 9px 0 }
  .options button { font-size: 13px; font-weight: 500; gap: 6px; padding: 4px 0 }
  .options button[aria-checked=true] { color: var(--blue) }
  .options button:disabled, .link:disabled, select:disabled, .primary:disabled { opacity: .58 }
  .adb-bar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; margin-top: 10px; padding: 10px 14px; border-radius: 9px; background: var(--warning-bg) }
  .adb-bar p { margin: 0; flex: 1; min-width: 180px }
  .adb-bar .primary { flex-shrink: 0; padding: 7px 13px; border-radius: 9px }
  .home-setting { margin-top: 13px; padding: 12px 0 0; border-top: 1px solid var(--border) }
  .home-setting h3 { font-size: 14px }
  .home-setting > div { display: flex; align-items: center; flex-wrap: wrap; gap: 5px 16px }
  .home-setting #home-note { margin: 0 }
  .notice { margin: 12px 0 0 }
  p[role=alert] { color: var(--danger) }
  @media (max-height: 700px) { .dial { padding-block: 12px } }
</style>
