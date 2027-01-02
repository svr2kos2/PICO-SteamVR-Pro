<script lang="ts">
  import { msg, locale } from "./i18n.ts";
  import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
  import { ChevronRight, Eye, Sun, Hand, Monitor, Scan, Mic, Volume2, RectangleGoggles, ScanFace, CircleAlert } from "@lucide/svelte";
  import {
    overviewAlignment, audioSummary, codecs, directionKey, encoderPresets, faceStatus, gazeIndicator,
    picture, qualityLevels, type headsetReport, type Snapshot,
  } from "./model";

  import { fade } from "svelte/transition";
  import Performance from "./Performance.svelte";
  import type { Sample } from "./streamMetrics";

  import { faceSummary, gestureStatus, handStatus, keys, type InputUpdate } from "./inputStatus";

  type Destination = "video" | "audio" | "input" | "environment";
  let { core, headset, history, visible, navigate, busy, setBrightness }: {
    busy: boolean;
    setBrightness: (percent: number) => Promise<boolean>;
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
  const outputState = $derived(directionKey(core, "downlink"));

  const live = $derived(core.phase === "streaming" ? core.stream : null);
  const display = $derived(headset?.report?.brightness);
  // A successful command only queues the ADB write. Keep the latest target
  // across stale snapshots, independently of the thumb currently being dragged.
  let preview = $state<number | null>(null);
  let pending = $state.raw<{ percent: number; peer: Snapshot["peer"]; retry: boolean } | null>(null);
  const level = $derived(preview ?? pending?.percent ?? display?.percent);
  let brightnessFailed = $state(false);

  $effect(() => {
    if (!display?.adb_connected || (pending && pending.peer !== core.peer)) {
      preview = null;
      pending = null;
      brightnessFailed = false;
    } else if (pending && (display.percent === pending.percent || (display.failed && !pending.retry))) {
      pending = null;
    }
  });

  // Both the headset and panel sample once per second. Bound the wait even
  // when the device never reports the requested level.
  $effect(() => {
    if (!pending) return;
    const timer = window.setTimeout(() => { pending = null; }, 4000);
    return () => window.clearTimeout(timer);
  });

  async function changeBrightness(percent: number) {
    const request = { percent, peer: core.peer, retry: !!display?.failed };
    pending = request;
    preview = null;
    brightnessFailed = false;
    if (!(await setBrightness(percent)) && pending === request) {
      pending = null;
      brightnessFailed = true;
    }
  }

  const modules = $derived(core.gestures?.modules);
  const alignment = $derived(overviewAlignment(core.alignment, live?.private_steamvr ?? core.private_steamvr));
  const micState = $derived(directionKey(core, "uplink"));
  const resolution = $derived(quality ? picture(quality).render : "—");

  let input = $state.raw<InputUpdate | null>(null);
  const peer = $derived(visible && live ? core.peer : null);
  const face = $derived(input?.face ?? core.face);
  const gaze = $derived(gazeIndicator(input?.gaze_active ?? live?.gaze_active ?? false,
    input ? input.gaze_sampling : headset?.report?.gaze_sampling));
  const gestures = $derived(gestureStatus(live?.hands_enabled ? core.gestures : undefined, input));
  const headsetMask = $derived(input ? input.headset_buttons :
    live?.headset_input?.live && live.headset_input.intercept ? live.headset_input.held : null);
  const headsetKeys = $derived(keys(headsetMask == null ? null : headsetMask & ~2, true));
  const dialPressed = $derived(!!((headsetMask ?? 0) & 2));
  const turn = $derived(input?.dial_turn ?? 0);
  const dialLabel = $derived(turn > 0 ? msg("dial_cw") : turn < 0 ? msg("dial_ccw") : msg("dial_key"));
  const opacity = $derived(input?.passthrough_pct ?? (headset?.active === false ? 0 : null));
  const arms = $derived(input ? input.arm_active : headset?.report?.arm_active);
  const shown = $derived(input ? input.passthrough_shown : headset?.active);
  const armFailed = $derived(input?.arm_unavailable || headset?.armIssue);
  const armStage = $derived(input?.arm_only || (arms && !opacity));
  const inactive = $derived(armStage ? !arms && armFailed : opacity && shown === false);
  const stage = $derived.by(() => {
    if (armStage) {
      if (arms) return msg("arm_passthrough");
      return armFailed ? msg("arms_failed") : msg("arms_pending");
    }
    if (opacity && shown === false) return msg("full_failed");
    if (opacity) return input?.room_only ? msg("room_only") : msg("full_passthrough");
    if (shown) return msg("pass_enabled");
    return opacity === 0 ? msg("pass_disabled") : msg("pass_unknown");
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

{#snippet sound(label: string, name: string, state: ReturnType<typeof directionKey>, mode = "")}
  <span class={["sound", { online: state === "active", warning: state === "device_unavailable" || state === "not_transmitting" }]}
    data-tooltip={[label, name, mode, msg(state)].filter(Boolean).join(" · ")} aria-label={label + " · " + msg(state)} role="img">
    {#if mode}<Mic size={17}/>{:else}<Volume2 size={17}/>{/if}
    <i class="dot"></i>
    {#if state === "device_unavailable" || state === "not_transmitting"}{msg(state)}{/if}
  </span>
{/snippet}

{#if live}
  <div class="overview">
    <div class="performance"><Performance stream={live} {history} /></div>
    <div class="devices">
      <button id="overview-input" aria-label={msg("input_settings")} onclick={() => navigate("input")}>
        <span class="hands">
          {#each [msg("left"), msg("right")] as hand, side}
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
            <span data-tooltip={headsetKeys == null ? msg("no_button_data") : msg("headset_buttons")}><RectangleGoggles size={24}/></span>
            {#if dialPressed || turn}
              <span class={["dial", { turning: turn, reverse: turn < 0, pressed: dialPressed }]}
                role="img" aria-label={dialPressed ? dialLabel + msg("pressed_suffix") : dialLabel} data-tooltip={dialLabel} out:fade={{ duration: 350 }}>
                <svg width="26" height="26" viewBox="0 0 28 28" fill="none" stroke="currentColor"
                  stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <circle cx="14" cy="15" r="8"/>
                  <path class="scale" d="m4 9 1 .6M8 4.6l.6 1M14 3v1.2m6 .4-.6 1M24 9l-1 .6"/>
                  <path class="tick" d="M14 10v3"/>
                  <path class="direction" d="M3 11a12 12 0 0 1 21-2m-5-1 5 1 1-5"/>
                </svg>
              </span>
            {/if}
            {@render feedback(headsetKeys, null)}
          </span>
        </span>
        {#if gestureError}<span class="warning">{locale() === "zh" ? gestureError : msg("retry_gestures")}</span>{/if}
      </button>
      {#if display?.adb_connected}
        <div class="brightness">
          <label for="headset-level" data-tooltip={msg("brightness_help")}><Sun size={17}/>{msg("headset_brightness")}</label>
          <input id="headset-level" type="range" min="4" max="100" step="1" disabled={busy}
            value={level} oninput={e => preview = e.currentTarget.valueAsNumber}
            onchange={e => void changeBrightness(e.currentTarget.valueAsNumber)}
            onblur={() => preview = null} onpointercancel={() => preview = null}/>
          <output for="headset-level">{level}%</output>
          {#if !pending && (display.failed || brightnessFailed)}
            <span class="warning" role="status">{msg("brightness_adb_failed")}</span>
          {/if}
        </div>
      {/if}
      <button id="overview-environment" aria-label={msg("environment_settings")} onclick={() => navigate("environment")}>
        <span class={["meter", { warning: inactive }]}
          data-tooltip={opacity ? msg("pc_opacity") + (arms ? msg("arms_active_suffix") : armFailed ? msg("arms_failed_suffix") : "") : stage}>
          {#if arms}
            <span data-tooltip={msg("arm_passthrough")} role="img" aria-label={msg("arm_passthrough")}>
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor"
                stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path transform="rotate(32 12 12)" d="M9 23v-4c0-2-2-2-3-4l-2-4c-.7-1.6 1.1-2.6 2.2-1.3L8 12V5a1.4 1.4 0 0 1 2.8 0v4-6.4a1.4 1.4 0 0 1 2.8 0V9 4a1.4 1.4 0 0 1 2.8 0v6-3a1.4 1.4 0 0 1 2.8 0v5c0 4-3.2 4.7-3.2 7v4"/>
              </svg>
            </span>
          {/if}
          <span>{stage}</span>
          {#if opacity}
            <span class="ring" role="progressbar" aria-label={msg("full_opacity")} aria-valuenow={opacity}>
              <svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke-width="3" aria-hidden="true">
                <circle cx="10" cy="10" r="8.5" stroke="var(--divider)"/>
                <circle cx="10" cy="10" r="8.5" stroke="var(--blue)" pathLength="100"
                  stroke-dasharray="100" stroke-dashoffset={100 - opacity} transform="rotate(-90 10 10)"/>
              </svg>
              <span>{opacity}%</span>
            </span>
          {/if}
        </span>
        {#if alignment}
          <span class={["aligned", alignment.tone]} role="status"
            data-tooltip={[msg("spatial_alignment") + " · " + alignment.label, alignment.detail].filter(Boolean).join("\n")}>
            {#if alignment.tone === "warning"}<CircleAlert size={17}/>{:else}<Scan size={17}/>{/if}
            {alignment.label}
          </span>
        {/if}
      </button>
      <button class="sensors" aria-label={msg("eye_face_settings")} onclick={() => navigate("input")}>
        <span class={["sensor", gaze.color]} role="img" aria-label={gaze.label}
          data-tooltip={gaze.label}><Eye size={20}/><i class="dot"></i></span>
        <span class={["sensor", { warning: face?.route === "error" || face?.state === "permission" }]}
          data-tooltip={face ? faceStatus(face) : msg("face_tracking")}>
          <ScanFace size={19}/>{faceSummary(face)}
        </span>
      </button>
    </div>
    <div class="summary">
      <button id="overview-video" aria-label={msg("video_settings")} onclick={() => navigate("video")}>
        <Monitor size={17}/>
        <span data-tooltip={msg("per_eye") + " · " + (quality?.name ?? "")}>{resolution}</span>
        <span>{codec?.name} · {preset?.name}</span>
        <ChevronRight size={16}/>
      </button>
      <button id="overview-audio" aria-label={msg("audio_settings")} onclick={() => navigate("audio")}>
        {@render sound(msg("speakers"), audio.output, outputState)}
        {@render sound(msg("microphone"), audio.input, micState, audio.mode)}
        <ChevronRight size={16}/>
        {#if core.audio_error}<span class="warning issue">{locale() === "zh" ? core.audio_error : msg("audio_issue")}</span>{/if}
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
    background: var(--surface); border: 1px solid var(--border); border-radius: 16px; min-width: 0;
  }
  button {
    width: 100%; text-align: left; justify-content: start; font-weight: 500; padding: 0 var(--inset);
    min-width: 0; overflow-wrap: anywhere; color: var(--detail); gap: 14px;
  }
  button:focus-visible { outline-offset: -3px }
  button:hover { background: var(--hover); color: var(--blue) }
  .devices { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)) }
  #overview-input { grid-column: 1 / -1; display: grid; grid-template-columns: minmax(0,1fr); gap: 0; border-radius: 16px 16px 0 0 }
  .brightness {
    grid-column: 1 / -1; display: flex; align-items: center; flex-wrap: wrap; gap: 6px 14px;
    min-height: 40px; padding: 5px var(--inset); border-top: 1px solid var(--divider);
    color: var(--detail); font-size: 13px;
  }
  .brightness label { display: flex; align-items: center; gap: 8px }
  .brightness input { flex: 1; min-width: 80px; margin: 0; accent-color: var(--blue) }
  .brightness output { min-width: 4ch; text-align: right; color: var(--strong) }
  .brightness .warning { width: 100% }
  .hands { display: grid; grid-template-columns: repeat(2, minmax(0,1fr)) minmax(0,1.1fr); padding-block: 7px; min-height: 44px }
  .hand, .sensor, .sound, .feedback, .meter, .aligned { display: flex; align-items: center; gap: 8px }
  .hand { gap: 10px; padding-right: 8px }
  .hand + .hand, .headset { border-left: 1px solid var(--border); padding-left: var(--inset) }
  .source { flex: none; color: var(--muted) }
  .source.tracked { color: var(--success) }
  .sensor.waiting { color: var(--blue) }
  .waiting .dot { background: currentColor }
  .sensor.stopped { color: var(--muted) }
  .hand:first-child .source :global(svg) { transform: scaleX(-1) }
  .feedback { flex-wrap: wrap; gap: 6px }
  kbd, .gesture { color: var(--blue-strong); font: inherit; border-radius: 6px; padding: 3px 9px; background: var(--blue-bg) }
  kbd { border: 1px solid light-dark(#9db7f4, transparent) }
  .released { animation: release 360ms ease-out forwards }
  @keyframes release { to { opacity: 0 } }
  .sensors, #overview-environment {
    border-top: 1px solid var(--divider); min-height: 44px; padding-block: 6px;
  }
  .headset {
    display: flex; align-items: center; gap: 8px;
  }
  .headset .feedback:not(:has(> *)) { display: none }
  .dial { flex: none; display: grid; place-items: center; width: 30px; height: 30px; border-radius: 8px;
    transition: background .3s, color .3s }
  .dial.turning { background: var(--blue-bg); color: var(--blue); transition-duration: 0s }
  .dial.pressed { background: var(--primary); color: white; transition-duration: 0s }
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
  .sensors { border-radius: 0 0 16px 0; border-left: 1px solid var(--divider) }
  .sensor, .sound { font-size: 13px; gap: 6px; white-space: nowrap }
  .meter, .aligned { white-space: nowrap }
  .aligned.external { color: var(--blue) }
  .ring { display: inline-flex; align-items: center; gap: 6px; color: var(--strong); font-size: 13px; font-weight: 600 }
  .ring span { min-width: 3em; text-align: left }
  .summary { display: flex }
  .summary button { min-height: var(--strip); flex-wrap: wrap; border-radius: 16px 0 0 16px; padding-block: 6px }
  .summary button:last-child { border-left: 1px solid var(--border); width: auto; min-width: 30%; border-radius: 0 16px 16px 0 }
  .summary button > :global(svg:last-of-type) { margin-left: auto; color: var(--muted) }
  .warning { color: var(--warning) }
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
