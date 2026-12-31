<script lang="ts">
  import { msg, locale } from "./i18n.ts";
  import Help from "./Help.svelte";
  import { Play, RefreshCw, Square, Monitor, Unplug, CircleAlert, Moon, Activity } from "@lucide/svelte";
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
  const error = $derived(streamError || stream?.error);
  const raw = $derived(failed || error || "");
  const inline = $derived(locale === "zh" && raw.length <= 40 && !/[\r\n]/.test(raw));
  let copied = $state("");
  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = msg("copy_ok");
    } catch {
      copied = msg("copy_manual");
    }
  }
  const help = $derived(failed ? msg("core_help") : phase === "reconnecting" ? msg("resume_help")
    : phase === "error" || error ? msg("stream_help") : phase === "listening" ? msg("discovery_help") : "");
  // A retained session still has a peer and the previous frame's timings.
  const connected = $derived(phase === "connected" || phase === "streaming");
  const address = $derived(connected ? core?.peer :
    (phase === "listening" || phase === "reconnecting") && !stream?.address?.startsWith("127.") ? stream?.address : null);
</script>

<section class="session" data-phase={failed || (error && phase !== "reconnecting") ? "error" : phase} aria-labelledby="session-title">
  <div class="transport" aria-hidden="true">
    {#if failed}<Unplug size={28}/>
    {:else if error && phase !== "reconnecting" || phase === "error"}<CircleAlert size={28}/>
    {:else if phase === "reconnecting"}<Moon size={28}/>
    {:else if phase === "listening"}
      <Monitor size={28}/><span class="link-path"></span><svg width="36" height="28" viewBox="0 0 36 28" fill="none" stroke="currentColor" stroke-width="2">
        <path d="M5 9Q7 3 12 3H24Q29 3 31 9M3 12Q3 8 8 8H28Q33 8 33 12L34 19Q34 24 29 24H24Q22 24 20 21Q18 18 16 21Q14 24 12 24H7Q2 24 2 19Z"/>
        <path d="M8 14h3m14 0h3" stroke-linecap="round"/>
      </svg>
    {:else if connected}<Activity size={28}/>
    {:else}<Monitor size={28}/>{/if}
  </div>
  <div class="state" role="status">
    <div class="title-line">
      <h1 id="session-title">{core ? session?.[0] ?? msg("unknown_session") : failed ? msg("core_disconnected") : msg("connecting_to_core")}</h1>
      {#if help}<Help label={msg("connection_help")} text={help}/>{/if}
    </div>
    {#if !core}
      <p>{failed ? msg("retry_core") : msg("reading_status")}</p>
    {:else if phase === "reconnecting"}
      <p>{msg("wake_now")}</p>
    {:else if phase === "error"}
      <p>{msg("retry_session")}</p>
    {:else if phase === "listening" && !error}
      <p>{exitReminder || (address ? msg("match_ip") : msg("check_lan"))}</p>
    {:else if phase !== "streaming" && !error}
      <p>{exitReminder || session?.[1] || msg("check_versions")}</p>
    {/if}
    {#if raw && inline}<p class="error" role="alert">{raw}</p>
    {:else if error && (streamError || phase !== "error" && phase !== "reconnecting")}
      <p class="error" role="alert">{streamError ? msg("action_incomplete_refresh_status") : msg("check_device_connection")}</p>
    {/if}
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
    {:else if phase === "reconnecting" && stream?.steamvr_running}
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
  {#if raw && !inline}
    {#key raw}
      <details ontoggle={() => copied = ""}>
        <summary>{msg("details")}</summary>
        <button onclick={() => copy(raw)}>{msg("copy_raw")}</button>
        <span role="status">{copied}</span>
        <pre>{raw}</pre>
      </details>
    {/key}
  {/if}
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
    display: flex; justify-content: center; align-items: center; gap: 4px; flex: none;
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
  .session:has(details) { flex-wrap: wrap }
  details { flex: 1 0 100%; grid-column: 1 / -1; min-width: 0; color: #d7ecf1; font-size: 13px }
  summary { width: fit-content; cursor: pointer }
  summary:focus-visible { outline: 2px solid var(--signal) }
  details button { color: var(--signal); margin-right: 12px }
  pre { max-height: 9em; margin: 0; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; user-select: text }
  .session[data-phase="listening"] .transport { width: auto; border: none; background: none }
  .link-path { width: clamp(18px, 3vw, 40px); border-top: 3px dotted currentColor }
  .session[data-phase="listening"] .toggle { border-color: transparent; color: #c6dce3; font-weight: 400 }
  .session[data-phase="listening"] .address strong { font-size: clamp(22px, 2.7vw, 32px); letter-spacing: .02em }
  .session[data-phase="streaming"] .metrics div:not(.address) strong { font-size: clamp(18px, 2vw, 24px); color: var(--signal) }
  .session[data-phase="streaming"] .address strong { color: white }
  @media (max-width: 775px) {
    .session[data-phase="listening"] .metrics { grid-column: 2 / -1 }
    .session[data-phase="listening"] .transport { padding: 0 }
  }
</style>
