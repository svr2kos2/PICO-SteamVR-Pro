<script lang="ts">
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
  const error = $derived(streamError || stream?.error);
  // A retained session still has a peer and the previous frame's timings.
  const connected = $derived(phase === "connected" || phase === "streaming");
  const address = $derived(connected ? core?.peer :
    phase === "listening" || phase === "reconnecting" ? stream?.address : null);
</script>

<section class="session" aria-labelledby="session-title">
  <div class="transport"><Wifi size={23} />Wi-Fi</div>
  <div class="state" role="status">
    <h1 id="session-title">{core ? session?.[0] ?? "未知会话状态" : failed ? "尚未连接核心" : "正在连接核心"}</h1>
    {#if !core}
      <p>{failed || "正在读取状态"}</p>
    {:else if !error || phase === "reconnecting"}
      <p>{exitReminder || session?.[1] || "请检查版本"}</p>
    {/if}
    {#if core && error}<p class="error" role="alert">{error}</p>{/if}
  </div>

  <div class="metrics">
    {#if address}
      <div class="address">
        <span>{connected ? "头显地址" : "本机地址"}</span>
        <strong>{address}</strong>
      </div>
    {/if}
    {#if phase === "streaming" && stream}
      <div><span>发送帧率</span><strong>{stream.fps.toFixed(1)} fps</strong></div>
      <div><span>编码耗时</span><strong>{(stream.encode_us / 1000).toFixed(1)} ms</strong></div>
    {:else if phase === "reconnecting"}
      <div><span>SteamVR</span><strong>运行中</strong></div>
    {/if}
  </div>

  <div class="controls">
    {#if core}
      <button class="toggle" disabled={busy || phase === "stopping"} onclick={toggleStream}
        title={canStart ? "仅在可信局域网开启，同网段设备可直接连接" : phase === "listening" ? "停止接受头显连接" : "停止串流并关闭本次启动的 SteamVR"}>
        {#if canStart}
          <Play size={16} />开启服务
        {:else}
          <Square size={15} />{phase === "listening" ? "关闭服务" : "停止串流"}
        {/if}
      </button>
      <button class="refresh" disabled={loading || busy} onclick={refresh}
        aria-label="刷新状态" title="重新读取串流状态、设置和音频设备">
        <span class={{ spin: loading }}><RefreshCw size={17} /></span>
      </button>
    {:else}
      <button class="toggle" disabled={loading || busy} onclick={refresh}>
        <span class={{ spin: loading }}><RefreshCw size={16} /></span>重新连接
      </button>
    {/if}
  </div>
</section>

<style>
  .session {
    display: flex; align-items: center; gap: clamp(16px, 2vw, 26px);
    padding: clamp(17px, 3vh, 27px) clamp(20px, 2.6vw, 32px);
    background: linear-gradient(110deg, #102042, #1c3a70 68%, #2956a3);
    border-radius: 17px; color: white;
  }
  .transport {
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
  .address strong { user-select: all }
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
  @media (max-width: 775px) {
    .session { display: grid; grid-template-columns: auto 1fr auto }
    .metrics { grid-area: 2 / 1 / 3 / -1; gap: 10px 18px; flex-wrap: wrap }
    .metrics div { display: flex; align-items: baseline; gap: 8px; padding: 0 }
    .metrics div + div { border: none }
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
    .session { padding-block: 8px; row-gap: 5px }
    .transport { width: 48px; height: 48px; padding: 3px }
    p { margin-top: 2px }
  }
</style>
