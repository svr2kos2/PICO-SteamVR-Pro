<script lang="ts">
  import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
  import { ChevronRight, Eye, Hand, Monitor, Scan, Mic, Volume2, RectangleGoggles, ScanFace, CircleAlert } from "@lucide/svelte";
  import {
    overviewAlignment, audioSummary, codecs, direction, encoderPresets, faceStatus, gazeIndicator,
    picture, qualityLevels, type headsetReport, type Snapshot,
  } from "./model";

  import { fade } from "svelte/transition";
  import Performance from "./Performance.svelte";
  import type { Sample } from "./streamMetrics";

  import { faceSummary, gestureStatus, handStatus, keys, type InputUpdate } from "./inputStatus";

  type Destination = "video" | "audio" | "input" | "environment";
  let { core, headset, history, visible, navigate }: {
    core: Snapshot;
    visible: boolean;
    history: Sample[];
    headset: ReturnType<typeof headsetReport> | null;
    navigate: (page: Destination) => void;
  } = $props();

  const active = $derived(core.stream?.active_video);
  const video = $derived(active ?? core.video);
  const quality = $derived(qualityLevels.find(q => q.size === video.render_size));
  const codec = $derived(codecs.find(c => c.value === video.codec));
  const preset = $derived(encoderPresets.find(p => p.value === video.preset));
  const audio = $derived(audioSummary(core));
  const outputState = $derived(direction(core, "downlink"));

  const live = $derived(core.phase === "streaming" ? core.stream : null);
  const modules = $derived(core.gestures?.modules);
  const alignment = $derived(overviewAlignment(core.alignment, live?.private_steamvr ?? core.private_steamvr));
  const micState = $derived(direction(core, "uplink"));
  const resolution = $derived(quality ? picture(quality).render : "—");

  let input = $state.raw<InputUpdate | null>(null);
  const peer = $derived(visible && live ? core.peer : null);
  const face = $derived(input?.face ?? core.face);
  const gaze = $derived(gazeIndicator(input?.gaze_active ?? live?.gaze_active ?? false,
    input ? input.gaze_sampling : headset?.report?.gaze_sampling));
  const gestures = $derived(gestureStatus(live?.hands_enabled ? core.gestures : undefined, input));
  const headsetKeys = $derived(keys(input ? input.headset_buttons :
    live?.headset_input?.live && live.headset_input.intercept ? live.headset_input.held : null, true));
  const dialPressed = $derived(headsetKeys?.includes("旋钮") ?? false);
  const turn = $derived(input?.dial_turn ?? 0);
  const dialLabel = $derived(turn > 0 ? "旋钮顺时针" : turn < 0 ? "旋钮逆时针" : "旋钮");
  const opacity = $derived(input?.passthrough_pct ?? (headset?.active === false ? 0 : null));
  const arms = $derived(input ? input.arm_active : headset?.report?.arm_active);
  const shown = $derived(input ? input.passthrough_shown : headset?.active);
  const armFailed = $derived(input?.arm_unavailable || headset?.armIssue);
  const armStage = $derived(input?.arm_only || (arms && !opacity));
  const inactive = $derived(armStage ? !arms && armFailed : opacity && shown === false);
  const stage = $derived.by(() => {
    if (armStage) {
      if (arms) return "手臂透视";
      return armFailed ? "手臂透视未生效" : "手臂透视待确认";
    }
    if (opacity) return shown === false ? "全景未生效" : "全景透视";
    if (shown) return "透视已开启";
    return opacity === 0 ? "透视关闭" : "透视度未知";
  });
  const gestureError = $derived(core.gestures?.error || modules?.find(m => m.error)?.error);

  // A separate, change-only channel keeps input feedback off the 1 Hz charts.
  $effect(() => {
    const address = peer;
    if (!address || !isTauri()) return;
    let disposed = false;
    let retry: number | undefined;
    function disconnected() {
      if (disposed) return;
      input = null;
      retry = window.setTimeout(connect, 3000);
    }
    function connect() {
      const channel = new Channel<InputUpdate | null>(next => {
        if (disposed) return;
        if (!next) return disconnected();
        input = next.peer === address ? next : null;
      });
      void invoke("watch_inputs", { channel }).catch(disconnected);
    }
    connect();
    return () => {
      disposed = true;
      input = null;
      window.clearTimeout(retry);
      void invoke("unwatch_inputs").catch(() => {});
    };
  });
</script>

{#snippet feedback(pressed: string[] | null, side: number | null)}
  <span class="feedback">
    {#each pressed ?? [] as key (key)}
      <kbd out:fade={{ duration: 350 }}>{key}</kbd>
    {/each}
    {#each gestures.filter(g => g.side === side) as g (g.id)}
      <span class={["gesture", { released: g.released }]}>{g.label}</span>
    {/each}
  </span>
{/snippet}

{#snippet sound(label: string, name: string, state: string, mode = "")}
  <span class={["sound", { online: state === "传输中", warning: state === "设备不可用" || state === "未传输" }]}
    data-tooltip={[label, name, mode, state].filter(Boolean).join(" · ")} aria-label={label + " · " + state} role="img">
    {#if mode}<Mic size={17}/>{:else}<Volume2 size={17}/>{/if}
    <i class="dot"></i>
    {#if state === "设备不可用" || state === "未传输"}{state}{/if}
  </span>
{/snippet}

{#if live}
  <div class="overview">
    <div class="performance"><Performance stream={live} {history} /></div>
    <div class="devices">
      <button id="overview-input" aria-label="输入设置" onclick={() => navigate("input")}>
        <span class="hands">
          {#each ["左手", "右手"] as hand, side}
            {const info = $derived(handStatus(live, input, side))}
            {const description = $derived(hand + " · " + info.label)}
            <span class="hand">
              <span class={["source", { tracked: info.tracked, warning: info.physical && !info.tracked }]}
                role="img" data-tooltip={description} aria-label={description}>
                {#if info.physical}
                  <svg viewBox="0 0 36 36" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.8" aria-hidden="true">
                    <g transform="rotate(-24 18 18)">
                      <path d="M11 17C4 8 10 3 18 3s14 5 7 14l-3 12c-1 5-7 5-8 0Z"/>
                      <path d="M11 17q7 5 14 0"/>
                      <circle cx="15" cy="10" r="3"/><circle cx="22" cy="10" r="1"/><circle cx="20" cy="14" r="1"/>
                    </g>
                  </svg>
                {:else}<Hand size={15} strokeWidth={2.2}/>{/if}
              </span>
              {@render feedback(info.buttons, side)}
            </span>
          {/each}
          <span class="headset">
            <span data-tooltip={headsetKeys == null ? "头显按键 · 无回报" : "头显按键"}><RectangleGoggles size={24}/></span>
            {#if dialPressed || turn}
              <span class={["dial", { turning: turn, reverse: turn < 0, pressed: dialPressed }]}
                role="img" aria-label={dialPressed ? dialLabel + "，已按下" : dialLabel} data-tooltip={dialLabel} out:fade={{ duration: 350 }}>
                <svg width="26" height="26" viewBox="0 0 28 28" fill="none" stroke="currentColor"
                  stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <circle cx="14" cy="15" r="8"/>
                  <path class="scale" d="m4 9 1 .6M8 4.6l.6 1M14 3v1.2m6 .4-.6 1M24 9l-1 .6"/>
                  <path class="tick" d="M14 10v3"/>
                  <path class="direction" d="M3 11a12 12 0 0 1 21-2m-5-1 5 1 1-5"/>
                </svg>
              </span>
            {/if}
            {@render feedback(headsetKeys?.filter(key => key !== "旋钮") ?? null, null)}
          </span>
        </span>
        {#if gestureError}<span class="warning">{gestureError}</span>{/if}
      </button>
      <button id="overview-environment" aria-label="环境设置" onclick={() => navigate("environment")}>
        <span class={["meter", { warning: inactive }]}
          data-tooltip={opacity ? "PC 下发的全景透视度" + (arms ? " · 手臂透视已生效" : armFailed ? " · 手臂透视未生效" : "") : stage}>
          {#if arms}
            <span data-tooltip="手臂透视" role="img" aria-label="手臂透视">
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor"
                stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path transform="rotate(32 12 12)" d="M9 23v-4c0-2-2-2-3-4l-2-4c-.7-1.6 1.1-2.6 2.2-1.3L8 12V5a1.4 1.4 0 0 1 2.8 0v4-6.4a1.4 1.4 0 0 1 2.8 0V9 4a1.4 1.4 0 0 1 2.8 0v6-3a1.4 1.4 0 0 1 2.8 0v5c0 4-3.2 4.7-3.2 7v4"/>
              </svg>
            </span>
          {/if}
          <span>{stage}</span>
          {#if opacity}
            <span class="ring" role="progressbar" aria-label="全景透视度" aria-valuenow={opacity}>
              <svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke-width="3" aria-hidden="true">
                <circle cx="10" cy="10" r="8.5" stroke="#e6ecf6"/>
                <circle cx="10" cy="10" r="8.5" stroke="var(--blue)" pathLength="100"
                  stroke-dasharray="100" stroke-dashoffset={100 - opacity} transform="rotate(-90 10 10)"/>
              </svg>
              <span>{opacity}%</span>
            </span>
          {/if}
        </span>
        {#if alignment}
          <span class={["aligned", alignment.tone]} role="status"
            data-tooltip={["空间对齐 · " + alignment.label, alignment.detail].filter(Boolean).join("\n")}>
            {#if alignment.tone === "warning"}<CircleAlert size={17}/>{:else}<Scan size={17}/>{/if}
            {alignment.label}
          </span>
        {/if}
      </button>
      <button class="sensors" aria-label="眼动与面部追踪设置" onclick={() => navigate("input")}>
        <span class={["sensor", gaze.color]} role="img" aria-label={gaze.label}
          data-tooltip={gaze.label}><Eye size={20}/><i class="dot"></i></span>
        <span class={["sensor", { warning: face?.route === "error" || face?.state === "permission" }]}
          data-tooltip={face ? faceStatus(face) : "面部追踪"}>
          <ScanFace size={19}/>{faceSummary(face)}
        </span>
      </button>
    </div>
    <div class="summary">
      <button id="overview-video" aria-label="画面设置" onclick={() => navigate("video")}>
        <Monitor size={17}/>
        <span data-tooltip={"单眼分辨率 · " + (quality?.name ?? "")}>{resolution}</span>
        <span>{codec?.name} · {preset?.name}</span>
        <ChevronRight size={16}/>
      </button>
      <button id="overview-audio" aria-label="音频设置" onclick={() => navigate("audio")}>
        {@render sound("扬声器", audio.output, outputState)}
        {@render sound("麦克风", audio.input, micState, audio.mode)}
        <ChevronRight size={16}/>
        {#if core.audio_error}<span class="warning issue">{core.audio_error}</span>{/if}
      </button>
    </div>
  </div>
{/if}

<style>
  .overview {
    --inset: clamp(18px, 2.8cqi, 30px); --strip: clamp(48px, 7.8vh, 62px);
    display: grid; gap: var(--card-gap); margin-top: var(--card-gap);
    font-variant-numeric: tabular-nums;
  }
  .performance, .devices, .summary {
    background: white; border: 1px solid var(--border); border-radius: 16px; min-width: 0;
  }
  button {
    width: 100%; text-align: left; justify-content: start; font-weight: 500; padding: 0 var(--inset);
    min-width: 0; overflow-wrap: anywhere; color: #455b7d; gap: 14px;
  }
  button:focus-visible { outline-offset: -3px }
  button:hover { background: #f8faff; color: var(--blue) }
  .devices { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)) }
  #overview-input { grid-column: 1 / -1; display: grid; grid-template-columns: minmax(0,1fr); gap: 0; border-radius: 16px 16px 0 0 }
  .hands { display: grid; grid-template-columns: repeat(2, minmax(0,1fr)) minmax(0,1.1fr); padding-block: 7px; min-height: 44px }
  .hand, .sensor, .sound, .feedback, .meter, .aligned { display: flex; align-items: center; gap: 8px }
  .hand { gap: 10px; padding-right: 8px }
  .hand + .hand, .headset { border-left: 1px solid var(--border); padding-left: var(--inset) }
  .source { flex: none; color: #8998b0 }
  .source.tracked { color: #007c65 }
  .sensor.waiting { color: var(--blue) }
  .waiting .dot { background: currentColor }
  .sensor.stopped { color: #8998b0 }
  .hand:first-child .source :global(svg) { transform: scaleX(-1) }
  .feedback { flex-wrap: wrap; gap: 6px }
  kbd, .gesture { color: #1648ba; font: inherit; border-radius: 6px; padding: 3px 9px; background: #e9f0ff }
  kbd { border: 1px solid #cbdafa }
  .released { animation: release 360ms ease-out forwards }
  @keyframes release { to { opacity: 0 } }
  .sensors, #overview-environment {
    border-top: 1px solid #e6ebf4; min-height: 44px; padding-block: 6px;
  }
  .headset {
    display: flex; align-items: center; gap: 8px;
  }
  .headset .feedback:not(:has(> *)) { display: none }
  .dial { flex: none; display: grid; place-items: center; width: 30px; height: 30px; border-radius: 8px;
    transition: background .3s, color .3s }
  .dial.turning { background: #e9f0ff; color: var(--blue); transition-duration: 0s }
  .dial.pressed { background: var(--blue); color: white; transition-duration: 0s }
  .dial.reverse svg { transform: scaleX(-1) }
  .direction { opacity: 0; transition: opacity .3s }
  .turning .scale { opacity: 0 }
  .turning .direction { opacity: 1; transition-duration: 0s }
  .tick { transform-origin: 14px 15px }
  @media (prefers-reduced-motion: no-preference) {
    .turning .tick { animation: turn .75s linear infinite }
    @keyframes turn { to { transform: rotate(360deg) } }
  }
  .sensors, #overview-environment { justify-content: center; gap: clamp(12px, 2.5cqi, 28px) }
  #overview-environment { border-radius: 0 0 0 16px }
  .headset .feedback { gap: 4px }
  .headset kbd { padding: 2px 6px; font-size: 13px; white-space: nowrap }
  .sensors { border-radius: 0 0 16px 0; border-left: 1px solid #e6ebf4 }
  .sensor, .sound { font-size: 13px; gap: 6px; white-space: nowrap }
  .meter, .aligned { white-space: nowrap }
  .aligned.external { color: var(--blue) }
  .ring { display: inline-flex; align-items: center; gap: 6px; color: #21395f; font-size: 13px; font-weight: 600 }
  .ring span { min-width: 3em; text-align: left }
  .summary { display: flex }
  .summary button { min-height: var(--strip); flex-wrap: wrap; border-radius: 16px 0 0 16px; padding-block: 6px }
  .summary button:last-child { border-left: 1px solid var(--border); width: auto; min-width: 30%; border-radius: 0 16px 16px 0 }
  .summary button > :global(svg:last-of-type) { margin-left: auto; color: #8191ad }
  .warning { color: #975009 }
  .issue { width: 100% }
  @container page (max-width: 710px) {
    .overview { --inset: 14px }
    .devices { grid-template-columns: 56% 44% }
    .hands { grid-template-columns: repeat(2, minmax(0,1fr)) minmax(0,1.25fr) }
    .hand, .meter, .summary button { gap: 9px; font-size: 13px }
    .sensors, #overview-environment { gap: 8px; padding-inline: 10px; font-size: 13px }
    .hand + .hand, .headset { padding-left: 9px }
    .headset { gap: 4px }
    .meter, .aligned { gap: 5px }
    .headset kbd { padding-inline: 3px; word-spacing: -2px }
    .summary button:last-child { min-width: 34% }
  }
  @media (max-height: 630px) {
    .overview { --strip: 40px; --inset: 14px }
    .hands { padding-block: 5px; min-height: 40px }
  }
  @media (max-height: 545px) {
    .overview { --strip: 34px; --inset: 12px; gap: 8px; margin-top: 8px }
    .hands { padding-block: 3px; min-height: 36px }
    .sensors, #overview-environment, .summary button { padding-block: 3px; min-height: var(--strip) }
    kbd, .gesture { padding-block: 1px }
  }
</style>
