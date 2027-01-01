<script lang="ts">
  import { msg } from "./i18n.ts";
  import { ChevronDown, Mic, Volume2 } from "@lucide/svelte";
  import Help from "./Help.svelte";
  import { direction, hasDevice, micSources, pendingAudio, type Audio, type Snapshot } from "./model";

  let { core, audio, busy, edit }: {
    core: Snapshot | null;
    audio: Audio;
    busy: boolean;
    edit: (patch: Partial<Audio>) => void;
  } = $props();

  const disabled = $derived(!core || busy);
  const chosen = $derived(hasDevice(core?.devices, audio.device_id));
  const missingOutput = $derived(!!audio.output_id && !hasDevice(core?.outputs, audio.output_id));
  const active = $derived(core?.active_audio);
  const activeOutput = $derived(active?.output_id
    ? core?.outputs.find(d => d.id === active?.output_id)?.name ?? msg("previous_output")
    : msg("system_default_output"));
  const activeInput = $derived(core?.devices.find(d => d.id === active?.device_id)?.name ?? msg("previous_input"));
</script>

<div class="routes">
  <section class="settings-card" aria-labelledby="sound-label">
    <div class="option">
      <span class="tile"><Volume2 size={18}/></span>
      <div>
        <div class="title-line">
          <h2 id="sound-label">{msg("audio_output")}</h2>
          <Help label={msg("audio_output")} text={msg("the_headset_hears_all_audio_on_this")} />
        </div>
        <p>{msg("pc_headset")}</p>
      </div>
      <button class="switch" role="switch" aria-labelledby="sound-label" aria-describedby="output-note"
        aria-checked={!!core && audio.downlink} disabled={disabled || (missingOutput && !audio.downlink)}
        onclick={() => edit({ downlink: !audio.downlink })}></button>
    </div>
    <label for="output">{msg("windows_playback_device")}</label>
    <div class="select-wrap">
      <select id="output" data-tooltip={core?.outputs.find(d => d.id === audio.output_id)?.name} disabled={disabled} value={core ? audio.output_id ?? "" : ""}
        onchange={(e) => edit({ output_id: e.currentTarget.value || null })}>
        <option value="">{core ? msg("system_default_output") : msg("waiting_for_core")}</option>
        {#if core && missingOutput}<option value={audio.output_id} disabled>{msg("previous_output_unavailable")}</option>{/if}
        {#each core?.outputs ?? [] as device}
          <option value={device.id}>{device.name}</option>
        {/each}
      </select>
      <ChevronDown size={16}/>
    </div>
    {#if core && missingOutput}
      <p class="warning">{msg("output_offline_select_another")}</p>
    {/if}
    <p id="output-note">{msg("shares_all_audio_on_this_device")}</p>
    <div class="current" role="status">
      <span class={["badge", { online: core?.downlink_active }]}>
        <span class="dot"></span><span>{direction(core, "downlink")}</span>
      </span>
      {#if core?.downlink_active}<p>{msg("in_use")} {activeOutput}</p>{/if}
      {#if core?.downlink_active && pendingAudio(core, "downlink")}<p>{msg("new_device_on_reconnect")}</p>{/if}
    </div>
  </section>

  <section class="settings-card" aria-labelledby="mic-label">
    <div class="option">
      <span class="tile"><Mic size={18}/></span>
      <div>
        <div class="title-line">
          <h2 id="mic-label">{msg("audio_input")}</h2>
          <Help label={msg("audio_input")} text={msg("mic_instructions")} />
        </div>
        <p>{msg("headset_pc")}</p>
      </div>
      <button class="switch" role="switch" aria-labelledby="mic-label" aria-describedby="input-note"
        aria-checked={!!core && audio.uplink} disabled={disabled || (!chosen && !audio.uplink)}
        onclick={() => edit({ uplink: !audio.uplink })}></button>
    </div>
    <label for="device">{msg("windows_recording_device")}</label>
    <div class="select-wrap">
      <select id="device" data-tooltip={core?.devices.find(d => d.id === audio.device_id)?.name}
        disabled={disabled || !core?.devices.length}
        value={core ? audio.device_id ?? "" : ""}
        onchange={(e) => edit({ device_id: e.currentTarget.value || null })}>
        <option value="" disabled={audio.uplink}>
          {!core ? msg("waiting_for_core") : !core.devices.length ? msg("no_virtual_mic") : msg("select_virtual_mic")}
        </option>
        {#if core && audio.device_id && !chosen}
          <option value={audio.device_id} disabled>{msg("previous_input_unavailable")}</option>
        {/if}
        {#each core?.devices ?? [] as device}
          <option value={device.id}>{device.name}</option>
        {/each}
      </select>
      <ChevronDown size={16}/>
    </div>
    <p id="input-note" class={{ warning: core && !chosen && (audio.device_id || !core.devices.length) }}>
      {#if !core}{msg("awaiting_connection")}
      {:else if !core.devices.length}{msg("enable_mic")}
      {:else if !chosen}{audio.device_id ? msg("input_offline_select_another") : msg("select_a_virtual_mic_first")}
      {:else}{msg("allow_recording_on_headset")}{/if}
    </p>
    <div class="title-line">
      <label for="mic-source">{msg("mic_processing")}</label>
      <Help label={msg("processing")} text={msg("raw_requests_unprocessed_sound_other_modes_depend") + " " + audio.mic_source} />
    </div>
    <div class="select-wrap">
      <select id="mic-source" data-tooltip={audio.mic_source} disabled={disabled} value={audio.mic_source}
        onchange={(e) => edit({ mic_source: e.currentTarget.value as Audio["mic_source"] })}>
        {#each Object.entries(micSources) as [value, label]}
          <option {value}>{label}</option>
        {/each}
      </select>
      <ChevronDown size={16}/>
    </div>
    <div class="current" role="status">
      <span class={["badge", { online: core?.uplink_active }]}>
        <span class="dot"></span><span>{direction(core, "uplink")}</span>
      </span>
      {#if core?.uplink_active && active}<p>{msg("in_use")} {activeInput} · {micSources[active.mic_source]}</p>{/if}
      {#if core?.uplink_active && pendingAudio(core, "uplink")}<p>{msg("changes_apply_on_reconnect")}</p>{/if}
    </div>
  </section>
</div>
<style>
  .routes { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: var(--card-gap) }
  .settings-card {
    display: flex; flex-direction: column; gap: 6px;
    overflow-wrap: anywhere;
  }
  .option { border-bottom: 1px solid var(--divider); margin-bottom: 10px }
  .option p { margin-top: 1px }
  label { font-size: 13px; font-weight: 550; line-height: 20px }
  p + .title-line { margin-top: 8px }
  .select-wrap { position: relative }
  select {
    width: 100%; appearance: none; border: 1px solid var(--control-border); background: var(--surface);
    border-radius: 9px; padding: 8px 34px 8px 11px; line-height: 1.5; text-overflow: ellipsis;
  }
  select:hover:enabled { border-color: var(--hover-border) }
  .select-wrap :global(svg) { position: absolute; top: 50%; transform: translateY(-50%); right: 12px; pointer-events: none }
  select:disabled { background: var(--inset-bg); color: var(--secondary) }
  .settings-card > p { margin: 0; font-size: 12px }
  .settings-card .warning { color: var(--warning) }
  .current {
    display: flex; flex-wrap: wrap; gap: 4px 10px; align-items: center;
    border-top: 1px solid var(--divider); margin-top: auto; padding: 12px 0;
  }
  .select-wrap:has(#mic-source) { margin-bottom: 10px }
  .current p { font-size: 12px; margin: 0 }
  @media (max-width: 600px) {
    .routes { grid-template-columns: minmax(0,1fr) }
  }
  @media (max-height: 560px) {
    .settings-card { gap: 4px }
    .option { margin-bottom: 4px }
    p + .title-line { margin-top: 3px }
    .current { padding: 9px 0 }
    select { padding-block: 6px }
  }
</style>
