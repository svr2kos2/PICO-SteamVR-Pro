<script lang="ts">
  import { msg, quantity } from "./i18n.ts";
  import { ChevronRight, Hand, Headphones, Monitor, Scan, Settings } from "@lucide/svelte";
  import {
    alignmentPhase, alignmentPhases, audioSummary, codecs, direction, encoderPresets, fusionOptions,
    picture, qualityLevels, type headsetReport, type Snapshot, type steamVrMode,
  } from "./model";

  type Destination = "video" | "audio" | "input" | "environment" | "settings";
  let { core, headset, steamVr, navigate }: {
    core: Snapshot;
    headset: ReturnType<typeof headsetReport> | null;
    steamVr: ReturnType<typeof steamVrMode>;
    navigate: (page: Destination) => void;
  } = $props();

  const active = $derived(core.phase === "streaming" ? core.stream?.active_video : null);
  const video = $derived(active ?? core.video);
  const quality = $derived(qualityLevels.find(q => q.size === video.render_size));
  const codec = $derived(codecs.find(c => c.value === video.codec));
  const preset = $derived(encoderPresets.find(p => p.value === video.preset));
  const audio = $derived(audioSummary(core));
  const outputState = $derived(direction(core, "downlink"));

  const live = $derived(core.phase === "streaming" ? core.stream : null);
  const fusion = $derived.by(() => {
    const preset = core.stream?.fusion_preset ?? core.fusion_preset;
    if (preset) return fusionOptions(core).names.get(preset) ?? msg("preset_unavailable");
    return core.index_fusion == null ? "—" : core.index_fusion ? msg("on") : msg("off");
  });
  const modules = $derived(core.gestures?.modules);
  const alignment = $derived(core.alignment);
  const privateMode = $derived(steamVr.active ?? steamVr.saved);
  const alignmentState = $derived.by(() => {
    if (!alignment) return "—";
    if (!alignment.enabled) return msg("off");
    if (privateMode) return msg("unavailable_in_private_mode");
    return alignmentPhases[alignmentPhase(alignment)] ?? msg("unknown");
  });
  const passthrough = $derived.by(() => {
    if (!core.passthrough) return "—";
    if (headset?.report?.arm_active) return msg("arm_passthrough");
    if (headset?.active) return msg("full_passthrough");
    if (!core.passthrough.enabled) return msg("off");
    if (headset?.supported === false) return msg("unsupported");
    if (headset?.active === false) return msg("vr_only");
    return live ? msg("no_report") : msg("enabled");
  });
</script>

{#snippet heading(page: Destination, Icon: typeof Monitor, title: string, note = "")}
  <h2>
    <button id={"open-" + page} aria-label={page === "settings" ? title : msg("settings_label", title)} onclick={() => navigate(page)}>
      <span class="icon"><Icon size={18} /></span>
      {title}{#if note}<small>{note}</small>{/if}
      <ChevronRight size={17} />
    </button>
  </h2>
{/snippet}

<div class={["overview", { standby: !live }]}>
  <section id="overview-video" aria-label={msg("video")}>
    {@render heading("video", Monitor, msg("video"), active ? msg("this_session") : msg("saved"))}
    <dl>
      <dt title={msg("recommended_steamvr_render_size")}>{msg("per_eye")}</dt>
      <dd>{#if quality}{picture(quality).render}<span class="detail">{quality.name}</span>{:else}—{/if}</dd>
      <dt>{msg("target_bitrate")}</dt><dd>{video.mbps} Mbps</dd>
      <dt>{msg("codec")}</dt><dd>{codec?.name}<span class="detail">{codec?.detail}</span></dd>
      <dt>{msg("quality")}</dt><dd>{preset?.name}<span class="detail">{preset?.detail}</span></dd>
    </dl>
  </section>

  <section id="overview-audio" aria-label={msg("audio")}>
    {@render heading("audio", Headphones, msg("audio"))}
    <dl>
      <dt>{msg("output_device")}</dt>
      <dd title={audio.output + " · " + outputState}>
        {#if core.downlink_active}<span class="online" role="img" aria-label={outputState}><i class="dot"></i></span>{/if}
        <span class="name">{audio.output}</span>
        {#if !core.downlink_active && (!core.downlink || live) && outputState !== audio.output}
          <span class="detail">{outputState}</span>
        {/if}
      </dd>
      <dt>{msg("input_device")}</dt><dd><span class="name" title={audio.input}>{audio.input}</span></dd>
      <dt>{msg("microphone")}</dt>
      <dd class={{ online: core.uplink_active }}>{#if core.uplink_active}<i class="dot"></i>{/if}{direction(core, "uplink")}</dd>
      <dt>{msg("processing")}</dt><dd>{audio.mode}</dd>
    </dl>
  </section>

  <section id="overview-input" aria-label={msg("input")}>
    {@render heading("input", Hand, msg("input"))}
    <dl>
      {#if live}
      <dt>{msg("hand_tracking")}</dt>
      <dd title={msg("for_controller_takeover_see_input_controller_fusion")}>
        {#if !live.hands_enabled}<span title={msg("allow_hand_tracking_on_the_headset_and")}>{msg("disabled")}</span>
        {:else}
          {#each [msg("left"), msg("right")] as hand, side}
            {const tracked = $derived(live.hands_active[side])}
            <span class={["badge", { online: tracked }]}><i class="dot"></i>{hand}{tracked ? msg("tracked") : msg("lost")}</span>
          {/each}
        {/if}
      </dd>
      <dt>{msg("eye_tracking")}</dt>
      <dd>
          <span class={["badge", { online: live.gaze_active }]} title={live.gaze_active ? undefined : msg("allow_eye_tracking_on_the_headset_and")}>
            <i class="dot"></i>{live.gaze_active ? msg("ready") : msg("no_data")}
          </span>
      </dd>
      {/if}
      <dt>{msg("controller_fusion")}</dt><dd><span class="name" title={fusion}>{fusion}</span></dd>
      <dt>{msg("gesture_modules")}</dt>
      <dd>{#if modules}{msg("enabled")} {modules.filter(m => m.enabled).length} / {modules.length}{:else}—{/if}</dd>
    </dl>
  </section>

  <section id="overview-environment" aria-label={msg("environment")}>
    {@render heading("environment", Scan, msg("environment"))}
    <dl>
      <dt>{msg("passthrough")}</dt><dd>{passthrough}</dd>
      <dt>{msg("spatial_alignment")}</dt><dd class={{ online: alignment?.applied }}>{alignmentState}</dd>
      {#if live || alignment?.cached || alignment?.catalog_ready}
      <dt>{msg("spatial_anchors")}</dt>
      <dd>
        {#if alignment && (alignment.cached || alignment.catalog_ready)}
          {#if alignment.cached}<span class="detail">{msg("last_sync")}</span>{/if}
          {msg("linked")} {alignment.saved} {quantity(alignment.saved, "one_anchor", "anchors")}
        {:else}—{/if}
      </dd>
      {/if}
      {#if live || alignment?.station_status_known}
      <dt>{msg("base_stations")}</dt>
      <dd>
        {#if alignment?.station_status_known}
          {alignment.online_stations} {msg("online")}<span class="detail">{alignment.valid_stations} {msg("valid_poses")}</span>
        {:else}—{/if}
      </dd>
      {/if}
    </dl>
  </section>

  <section id="overview-settings" aria-label={msg("general_settings")}>
    {@render heading("settings", Settings, msg("general_settings"))}
    <dl>
      <dt>{msg("steamvr_mode")}</dt>
      <dd>{privateMode ? msg("private") : msg("personal")}{#if steamVr.pending}<span class="detail">{msg("next_launch_mode")}</span>{/if}</dd>
      <dt>{msg("share_input_data")}</dt><dd>{core.sharing_error ? msg("error") : core.share_inputs ? msg("on") : msg("off")}</dd>
    </dl>
  </section>
</div>

<style>
  .overview {
    --gap: clamp(10px, 4vh - 16px, 18px);
    display: grid; grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--gap); margin-top: var(--gap); font-variant-numeric: tabular-nums;
  }
  section {
    padding: clamp(12px, 5vh - 20px, 21px) clamp(16px, 2.2vw, 27px);
    border: 1px solid var(--border); border-radius: 16px; background: white;
    box-shadow: 0 2px 5px #10265004;
  }
  h2 { font-size: 16px }
  section:has(button:is(:hover,:focus-visible)) { border-color: #63a8a3; box-shadow: 0 3px 12px #1234400c }
  dd { min-width: 0; overflow-wrap: anywhere; flex-wrap: wrap }
  button { width: 100%; gap: 10px; border-radius: 6px }
  button > :global(svg) { color: #8997af; margin-left: auto }
  button:hover, button:hover > :global(svg) { color: var(--blue) }
  .icon {
    width: 30px; height: 30px; display: grid; place-items: center;
    border-radius: 9px; color: var(--blue); background: #def4f1;
  }
  #overview-audio .icon { color: #7651c2; background: #f2eeff }
  #overview-input .icon { color: #087d75; background: #e2f7f3 }
  #overview-environment .icon { color: #b3600e; background: #fff2dd }
  #overview-settings .icon { color: #546683; background: #edf1f8 }
  small, .detail { color: var(--secondary); font-size: 12px; font-weight: 400; flex: none }
  dl {
    display: grid; align-items: center; grid-template-columns: auto minmax(0, 1fr);
    gap: clamp(6px, 1vh, 10px) 14px; margin: 12px 0 0; line-height: 20px;
  }
  dt { color: var(--secondary) }
  dd { display: flex; align-items: center; justify-content: end; gap: 8px; margin: 0; font-weight: 500 }
  .name { white-space: nowrap; text-overflow: ellipsis; overflow: hidden }
  #overview-settings { grid-column: 1 / -1; padding-block: 12px }
  @media (min-width: 601px) {
    #overview-settings { display: grid; align-items: center }
    #overview-settings h2, #overview-settings dl { grid-area: 1 / 1 }
    #overview-settings dl {
      margin: 0 34px 0 auto; grid-template-columns: repeat(4, auto); pointer-events: none;
    }
    #overview-settings dt:nth-of-type(2) {
      margin-left: 18px; padding-left: 32px; border-left: 1px solid var(--border);
    }
  }
  @media (max-width: 805px) {
    dl { column-gap: 8px; font-size: 13px }
    dd { gap: 5px }
    section { padding-inline: 14px }
    #overview-settings dt:nth-of-type(2) { margin-left: 6px; padding-left: 14px }
  }
  @media (max-width: 700px) {
    .name { font-size: 12px }
    #overview-input .badge { gap: 3px; font-size: 11px }
    section { padding-inline: 12px }
    #overview-settings dl { margin-right: 23px }
  }
  @media (max-width: 600px) {
    .overview { grid-template-columns: minmax(0, 1fr) }
  }
  @media (max-height: 650px) {
    .overview { --gap: 10px }
    section { padding-block: 11px }
    dl { margin-top: 8px; row-gap: 4px }
    .icon { height: 26px; width: 26px; border-radius: 7px }
    #overview-settings { padding-block: 9px }
  }
  @media (max-height: 540px) {
    .overview { --gap: 8px }
    section, #overview-settings { padding-block: 5px }
    dl { row-gap: 2px; margin-top: 5px; line-height: 18px }
    h2 { font-size: 15px }
    .icon { width: 24px; height: 24px }
  }
  .standby :is(#overview-input, #overview-environment) {
    background: transparent; box-shadow: none; padding-block: 8px;
  }
  .standby :is(#overview-input, #overview-environment) dl { row-gap: 3px; margin-top: 6px }
  .standby :is(#overview-video, #overview-audio) dd:first-of-type { color: #006c6b; font-weight: 650 }
</style>
