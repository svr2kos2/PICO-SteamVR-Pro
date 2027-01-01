<script lang="ts">
  import ListenAddresses from "./ListenAddresses.svelte";
  import Diagnostic from "./Diagnostic.svelte";
  import { msg, locale } from "./i18n.ts";
  import { ChevronRight, CircleAlert, Play, RectangleGoggles, RefreshCw, Square, Wifi } from "@lucide/svelte";
  import { directionKey, phases, type Snapshot, type steamVrMode } from "./model";

  let { core, steamVr, canStart, loading, busy, failed, streamError, exitReminder, toggleStream, refresh, navigate }: {
    core: Snapshot | null;
    steamVr: ReturnType<typeof steamVrMode>;
    canStart: boolean;
    loading: boolean;
    busy: boolean;
    failed: string;
    streamError: string;
    exitReminder: string;
    toggleStream: () => void;
    refresh: () => void;
    navigate: (page: "input" | "audio" | "video") => void;
  } = $props();

  const phase = $derived(core?.phase);
  const session = $derived(core ? phases[core.phase] : null);
  const error = $derived(streamError || core?.stream?.error);
  const connected = $derived(phase === "connected" || phase === "streaming");
  const ip = $derived(connected ? core?.peer :
    phase === "listening" || phase === "reconnecting" ? core?.stream?.address : null);
  const port = $derived(connected ? core?.stream?.peer_port : core?.stream?.listen_port);
  const address = $derived(ip && port ? ip + ":" + port : ip);
  const environment = $derived((steamVr.active ?? steamVr.saved) ? msg("private") : msg("personal"));
  let confirmation: HTMLDialogElement;
  const stopTarget = $derived(!canStart && phase && phase !== "listening" && phase !== "stopping"
    ? phase + "/" + core?.peer : null);
  let pending = $state<string | null>(null);
  $effect(() => {
    if (pending && pending !== stopTarget) confirmation.close();
  });

  function requestToggle() {
    if (!stopTarget) return toggleStream();
    pending = stopTarget;
    confirmation.showModal();
  }

  function confirmStop() {
    confirmation.close();
    if (pending && pending === stopTarget && !busy) toggleStream();
  }

  const issues = $derived.by(() => {
    if (!core || phase === "streaming") return [];
    const audio = core.audio_error ||
      (directionKey(core, "uplink") === "device_unavailable" ? msg("mic_device") :
        directionKey(core, "downlink") === "device_unavailable" ? msg("playback_device") : "");
    const input = core.headset_setup?.error || core.gestures?.error || core.gestures?.modules.find(m => m.error)?.error;
    return [
      { page: "video", message: core.stream?.video_error },
      { page: "input", message: input },
      { page: "audio", message: audio },
    ] as const;
  });
</script>

<section class={["session", { live: phase === "streaming" }]} aria-labelledby="session-title">
  <div class={["device", { inactive: !core || canStart }]}>
    <RectangleGoggles size={phase === "streaming" ? 34 : 48} strokeWidth={1.6} />
    {#if core && !canStart}<i></i>{/if}
  </div>
  <div class="state" role="status">
    <h1 id="session-title">{core ? session?.[0] ?? msg("unknown_session") : failed ? msg("core_disconnected") : msg("connecting_to_core")}</h1>
    {#if !core}
      <p>{#if failed}<Diagnostic raw={failed} action={msg("cannot_start_core")}/>{:else}{msg("reading_status")}{/if}</p>
    {:else if !error || phase === "reconnecting"}
      <p class={{ warning: exitReminder }}>
        {exitReminder || (phase === "streaming" ? "SteamVR · " + environment : session?.[1])}
      </p>
    {/if}
    {#if core && error}<p class="warning" role="alert"><Diagnostic raw={error} action={msg("check_device_connection")}/></p>{/if}
  </div>
  {#if core}
    <div class="connection">
      {#if !connected && core.network && port && (phase === "listening" || phase === "reconnecting")}
        <ListenAddresses network={core.network} {port}/>
      {:else if address}
        <div><Wifi size={16} /> Wi-Fi <span>{connected ? msg("headset_ip") : msg("pc_address")}</span><strong>{address}</strong></div>
      {/if}
      {#if phase === "streaming" && steamVr.pending}<div>{msg("session_next", steamVr.saved ? msg("private") : msg("personal"))}</div>{/if}
    </div>
    <button class={{ primary: canStart }} disabled={busy || phase === "stopping"} onclick={requestToggle}
      data-tooltip={canStart ? msg("use_a_trusted_lan_only_any_device") : phase === "listening" ? msg("stop_accepting_connections") : msg("end_stream_and_close_this_steamvr_session")}>
      {#if canStart}
        <Play size={16} />{msg("start_service")}
      {:else}
        <Square size={14} />{phase === "listening" ? msg("stop_service") : msg("stop_stream")}
      {/if}
    </button>
  {:else}
    <button class="primary" disabled={loading || busy} onclick={refresh}>
      <span class={{ spin: loading }}><RefreshCw size={16} /></span>{msg("reconnect")}
    </button>
  {/if}
  {#each issues as issue}
    {#if issue.message}
      <button class="notice setup-issue" onclick={() => navigate(issue.page)}>
        <CircleAlert size={17}/>{locale() === "zh" ? issue.message : msg(issue.page === "video" ? "video_settings_error" : issue.page === "audio" ? "audio_issue" : "input_issue")}<ChevronRight size={16}/>
      </button>
    {/if}
  {/each}
</section>

<dialog bind:this={confirmation} aria-labelledby="stop-title" aria-describedby="stop-note" onclose={() => pending = null}>
  <h2 id="stop-title">{msg("stop_question")}</h2>
  <p id="stop-note">{msg("stop_effect")}<br/>{msg("save_progress")}</p>
  <div class="actions">
    <button class="secondary" onclick={() => confirmation.close()}>{msg("cancel")}</button>
    <button class="primary" disabled={busy || !stopTarget} onclick={confirmStop}>{msg("stop_confirm")}</button>
  </div>
</dialog>

<style>
  dialog { margin: auto; width: min(380px, 90vw); border: 0; border-radius: 16px; color: inherit;
    padding: 24px; box-shadow: 0 16px 50px #10265030 }
  dialog h2 { font-size: 19px }
  dialog p { margin: 10px 0 22px; line-height: 1.65 }
  dialog .actions { display: flex; justify-content: flex-end; gap: 10px }
  dialog .primary { background: #bb313a }
  dialog .primary:hover:enabled { background: #a12630 }
  .session {
    display: grid; align-items: center; grid-template-columns: auto 1fr auto auto;
    gap: 16px; padding: 8px 5px 0; margin-bottom: clamp(18px, 3.8vh, 34px);
    --status-color: var(--blue); --tint: var(--blue-bg);
  }
  .live { --status-color: var(--success); --tint: var(--success-bg) }
  .device {
    width: 58px; height: 58px; position: relative; display: grid; place-items: center;
    background: var(--tint); color: var(--status-color); border-radius: 18px;
  }
  .inactive { background: var(--subtle); color: var(--secondary) }
  i {
    position: absolute; width: 17px; height: 17px; right: -2px; bottom: -2px;
    border: 3px solid var(--page); border-radius: 50%; background: currentColor;
  }
  .state { min-width: 0; overflow-wrap: anywhere }
  h1 { font-size: 24px; line-height: 1.3 }
  p, .connection { font-size: 14px; color: var(--detail); line-height: 1.5 }
  p { margin-top: 4px }
  .warning { color: var(--warning) }
  .connection { margin-right: clamp(0px, 4cqi - 16px, 28px); display: grid; gap: 5px }
  .connection div { display: flex; gap: 7px; align-items: center }
  .connection span { margin-left: 6px }
  strong { font-weight: 600; color: var(--strong); user-select: all; font-variant-numeric: tabular-nums }
  button { grid-column: -2; padding: 0 15px; height: 38px; border-radius: 10px; font-weight: 500 }
  button:not(.primary, .notice) { border: 1px solid var(--control-border); color: var(--detail); background: var(--surface) }
  button:not(.primary, .notice):hover:enabled { color: var(--danger); background: var(--danger-bg); border-color: light-dark(#eac2c2, transparent) }
  button:disabled { opacity: .6 }
  @container page (max-width: 710px) {
    .session { grid-template-columns: auto 1fr auto; gap: 9px 12px; padding: 3px 0 0 }
    h1 { font-size: 21px }
    .connection { grid-column: 2 / -1; grid-row: 2; display: flex; flex-wrap: wrap; gap: 4px 16px; font-size: 13px }
    .device { width: 49px; height: 49px; border-radius: 14px }
    button { grid-row: 1 }
  }
  @media (max-height: 560px) {
    .session { margin-bottom: 10px; padding-top: 0; row-gap: 4px }
    p { margin-top: 0; font-size: 13px }
    .live { grid-template-columns: auto 1fr auto auto }
    .live .connection { grid-area: 1 / 3; display: grid; margin-right: 0; font-size: 13px }
    .live .connection span { display: none }
  }
  .session:not(.live) {
    min-height: 100%; margin: 0; display: flex; flex-direction: column;
    justify-content: center; text-align: center; gap: 12px;
    padding: 24px 0 clamp(24px, 7vh, 64px);
  }
  .session:not(.live) .device {
    width: 88px; height: 88px; border-radius: 50%; margin-bottom: 22px;
    box-shadow: 0 0 0 12px light-dark(#eaf0ff, #192b45), 0 0 0 13px light-dark(#dce7fb, #263957);
  }
  .session:not(.live) i { right: 3px; bottom: 3px }
  .session:not(.live) h1 { font-size: clamp(24px, 4cqi, 30px) }
  .session:not(.live) p { margin-top: 8px; font-size: 15px }
  .session:not(.live) .connection { margin: 0; max-width: 100% }
  .connection:empty { display: none }
  .session:not(.live) button { margin-top: 8px }
  .setup-issue { height: auto; padding: 10px 14px; max-width: min(100%, 480px); margin: 0; text-align: left }
  .setup-issue:hover { border-color: light-dark(#d19d48, var(--hover-border)) }
</style>
