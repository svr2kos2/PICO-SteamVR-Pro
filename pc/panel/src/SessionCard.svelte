<script lang="ts">
  import { msg, diagnostic } from "./i18n.ts";
  import Help from "./Help.svelte";
  import { Play, RefreshCw, Square, Wifi } from "@lucide/svelte";
  import { phases, type Snapshot } from "./model";

  let { core, canStart, loading, busy, failed, streamError, exitReminder, toggleStream, refresh }: {
    core: Snapshot | null;
    canStart: boolean;
    loading: boolean;
    busy: boolean;
    failed: string;
    streamError: string;
    exitReminder: string;
    toggleStream: () => void;
    refresh: () => void;
  } = $props();

  const phase = $derived(core?.phase);
  const session = $derived(core ? phases[core.phase] : null);
  const stream = $derived(core?.stream);
  const error = $derived(streamError || (stream?.error && diagnostic(stream.error, msg("check_device_connection"))));
  const help = $derived(failed ? msg("core_help") : phase === "reconnecting" ? msg("resume_help")
    : phase === "error" || error ? msg("stream_help") : phase === "listening" ? msg("discovery_help") : "");
  // A retained session still has a peer and the previous frame's timings.
  const connected = $derived(phase === "connected" || phase === "streaming");
  const address = $derived(connected ? core?.peer :
    phase === "listening" || phase === "reconnecting" ? stream?.address : null);
</script>

<section class="session" data-phase={failed || error ? "error" : phase} aria-labelledby="session-title">
  <div class="transport"><Wifi size={23} />Wi-Fi</div>
  <div class="state" role="status">
    <div class="title-line">
      <h1 id="session-title">{core ? session?.[0] ?? msg("unknown_session") : failed ? msg("core_disconnected") : msg("connecting_to_core")}</h1>
      {#if help}<Help label={msg("connection_help")} text={help}/>{/if}
    </div>
    {#if !core}
      <p>{failed || msg("reading_status")}</p>
    {:else if phase !== "streaming" && (!error || phase === "reconnecting")}
      <p>{exitReminder || session?.[1] || msg("check_versions")}</p>
    {/if}
    {#if core && error}<p class="error" role="alert">{error}</p>{/if}
  </div>

  <div class="metrics">
    {#if address}
      <div class="address">
        <span>{connected ? msg("headset_ip") : msg("pc_address")}</span>
        <strong>{address}</strong>
      </div>
    {/if}
    {#if phase === "streaming" && stream}
      <div><span>{msg("frame_rate")}</span><strong>{stream.fps.toFixed(1)} fps</strong></div>
      <div><span>{msg("encode_time")}</span><strong>{(stream.encode_us / 1000).toFixed(1)} ms</strong></div>
      {#if stream.telemetry?.samples}
        <div><span>{msg("payload_rate")}</span><strong>{stream.telemetry.actual_mbps.toFixed(0)} Mbps</strong></div>
      {/if}
    {:else if phase === "reconnecting"}
      <div><span>SteamVR</span><strong>{msg("running")}</strong></div>
    {/if}
  </div>

  <div class="controls">
    {#if core}
      <button class="toggle" disabled={busy || phase === "stopping"} onclick={toggleStream}
        title={canStart ? msg("use_a_trusted_lan_only_any_device") : phase === "listening" ? msg("stop_accepting_connections") : msg("end_stream_and_close_this_steamvr_session")}>
        {#if canStart}
          <Play size={16} />{msg("start_service")}
        {:else}
          <Square size={15} />{phase === "listening" ? msg("stop_service") : msg("stop_stream")}
        {/if}
      </button>
      <button class="refresh" disabled={loading || busy} onclick={refresh}
        aria-label={msg("refresh_status")} title={msg("reload_session_settings_and_audio_devices")}>
        <span class={{ spin: loading }}><RefreshCw size={17} /></span>
      </button>
    {:else}
      <button class="toggle" disabled={loading || busy} onclick={refresh}>
        <span class={{ spin: loading }}><RefreshCw size={16} /></span>{msg("reconnect")}
      </button>
    {/if}
  </div>
</section>

<style>
  .session {
    display: flex; align-items: center; gap: clamp(16px, 2vw, 26px);
    padding: clamp(17px, 3vh, 27px) clamp(20px, 2.6vw, 32px);
    --help-color: #bbd9e2;
    --signal: #7ce7f4;
    background: var(--console);
    border-radius: 17px; color: white;
  }
  .session[data-phase="streaming"] { --signal: #6cf0bb }
  .session[data-phase="error"], .session[data-phase="reconnecting"] { --signal: #ffd08b }
  .transport {
    color: var(--signal);
    display: grid; place-items: center; gap: 2px; flex: none;
    width: 58px; height: 58px; padding: 6px; border-radius: 14px;
    background: #ffffff15; border: 1px solid #ffffff24; font-size: 13px; font-weight: 600;
  }
  .state { min-width: 0; flex: 1; overflow-wrap: anywhere }
  h1 { font-size: clamp(20px, 2.3vw, 25px); line-height: 1.35 }
  p, .metrics span { color: #c2d6f8; font-size: 13px }
  p { margin-top: 4px; line-height: 1.5 }
  .error { color: #ffdaa6 }
  .metrics, .controls { display: flex; align-items: center }
  .metrics { font-variant-numeric: tabular-nums; white-space: nowrap }
  .metrics:empty { display: none }
  .metrics div { display: grid; gap: 5px; padding: 0 clamp(14px, 2vw, 27px) }
  .metrics div + div { border-left: 1px solid #ffffff30 }
  strong { font-size: 16px; font-weight: 600 }
  .address strong { user-select: all; color: var(--signal) }
  .session[data-phase="listening"] .address strong { font-size: clamp(16px, 2vw, 23px) }
  .session[data-phase="streaming"] .toggle,
  .session[data-phase="listening"] .toggle,
  .session[data-phase="reconnecting"] .toggle { color: white; background: transparent; border: 1px solid #ffffff63 }
  .session .toggle:hover:enabled { color: #10263a; background: var(--signal) }
  .session[data-phase="streaming"] .toggle:hover:enabled,
  .session[data-phase="reconnecting"] .toggle:hover:enabled { background: #ffe1cc; color: #662e1e }
  .controls { gap: 10px; flex: none }
  button { height: 38px; border-radius: 9px }
  button:disabled { opacity: .58 }
  .toggle { padding: 0 16px; background: white; color: #173466; font-weight: 600 }
  .toggle:hover:enabled { background: #e3edff }
  .refresh { width: 38px; border: 1px solid #ffffff45; background: #ffffff0d }
  .refresh:hover:enabled { background: #ffffff23 }
  @media (max-width: 880px) {
    .session { gap: 13px; padding-inline: 17px }
    .metrics div { padding: 0 11px }
    .metrics strong { font-size: 14px }
    .toggle { padding: 0 12px }
  }
  @media (max-width: 1150px) {
    .session:not([data-phase="streaming"]) { display: flex }
    .session { display: grid; grid-template-columns: auto 1fr auto; row-gap: 8px }
    .metrics { grid-area: 2 / 1 / 3 / -1; gap: 10px 18px; flex-wrap: wrap }
    .session:not([data-phase="streaming"]) .metrics div { display: grid; gap: 4px }
    .metrics div { display: flex; align-items: baseline; gap: 8px; padding: 0 }
    .metrics div + div { border: none }
  }
  @media (max-width: 775px) {
    .session:not([data-phase="streaming"]) { display: grid }
    .session:not([data-phase="streaming"]) .metrics div { display: flex; gap: 8px }
  }
  @media (min-width: 601px) and (max-width: 775px) {
    .session[data-phase="streaming"] .metrics { justify-content: space-between; gap: 8px }
    .session[data-phase="streaming"] .metrics div { display: grid; gap: 0 }
  }
  @media (max-width: 500px) {
    .session { grid-template-columns: auto 1fr }
    .controls { grid-column: 1 / -1 }
  }
  @media (max-height: 600px) {
    .session { padding-block: 12px; row-gap: 8px }
    .transport { width: 52px; height: 52px; padding: 4px }
    h1 { font-size: 20px }
  }
  @media (max-height: 540px) {
    .session { padding-block: 7px; row-gap: 4px }
    .session[data-phase="streaming"] .metrics { line-height: 1.1 }
    .transport { width: 48px; height: 48px; padding: 3px }
    p { margin-top: 2px }
  }
</style>
