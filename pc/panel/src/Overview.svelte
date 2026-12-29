<script lang="ts">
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

  const active = $derived(core.stream?.active_video);
  const video = $derived(active ?? core.video);
  const quality = $derived(qualityLevels.find(q => q.size === video.render_size));
  const codec = $derived(codecs.find(c => c.value === video.codec));
  const preset = $derived(encoderPresets.find(p => p.value === video.preset));
  const audio = $derived(audioSummary(core));
  const outputState = $derived(direction(core, "downlink"));

  const live = $derived(core.phase === "streaming" ? core.stream : null);
  const fusion = $derived.by(() => {
    const preset = core.stream?.fusion_preset ?? core.fusion_preset;
    if (preset) return fusionOptions(core).names.get(preset) ?? "预设不可用";
    return core.index_fusion == null ? "—" : core.index_fusion ? "已开启" : "已关闭";
  });
  const modules = $derived(core.gestures?.modules);
  const alignment = $derived(core.alignment);
  const privateMode = $derived(steamVr.active ?? steamVr.saved);
  const alignmentState = $derived.by(() => {
    if (!alignment) return "—";
    if (!alignment.enabled) return "已关闭";
    if (privateMode) return "私有实例不支持";
    return alignmentPhases[alignmentPhase(alignment)] ?? "未知";
  });
  const passthrough = $derived.by(() => {
    if (!core.passthrough) return "—";
    if (headset?.report?.arm_active) return "手臂透视";
    if (headset?.active) return "全景透视";
    if (!core.passthrough.enabled) return "已关闭";
    if (headset?.supported === false) return "不支持";
    if (headset?.active === false) return "全虚拟画面";
    return live ? "未回报" : "已启用";
  });
</script>

{#snippet heading(page: Destination, Icon: typeof Monitor, title: string, note = "")}
  <h2>
    <button id={"open-" + page} aria-label={page === "settings" ? title : title + "设置"} onclick={() => navigate(page)}>
      <span class="icon"><Icon size={18} /></span>
      {title}{#if note}<small>{note}</small>{/if}
      <ChevronRight size={17} />
    </button>
  </h2>
{/snippet}

<div class="overview">
  <section id="overview-video" aria-label="画面">
    {@render heading("video", Monitor, "画面", active ? "本次会话" : "已保存")}
    <dl>
      <dt title="SteamVR 推荐渲染尺寸">单眼分辨率</dt>
      <dd>{#if quality}{picture(quality).render}<span class="detail">{quality.name}</span>{:else}—{/if}</dd>
      <dt>目标码率</dt><dd>{video.mbps} Mbps</dd>
      <dt>编码格式</dt><dd>{codec?.name}<span class="detail">{codec?.detail}</span></dd>
      <dt>编码质量</dt><dd>{preset?.name}<span class="detail">{preset?.detail}</span></dd>
    </dl>
  </section>

  <section id="overview-audio" aria-label="音频">
    {@render heading("audio", Headphones, "音频")}
    <dl>
      <dt>输出设备</dt>
      <dd title={audio.output + " · " + outputState}>
        {#if core.downlink_active}<span class="online" role="img" aria-label={outputState}><i class="dot"></i></span>{/if}
        <span class="name">{audio.output}</span>
        {#if !core.downlink_active && (!core.downlink || live) && outputState !== audio.output}
          <span class="detail">{outputState}</span>
        {/if}
      </dd>
      <dt>输入设备</dt><dd><span class="name" title={audio.input}>{audio.input}</span></dd>
      <dt>麦克风</dt>
      <dd class={{ online: core.uplink_active }}>{#if core.uplink_active}<i class="dot"></i>{/if}{direction(core, "uplink")}</dd>
      <dt>处理模式</dt><dd>{audio.mode}</dd>
    </dl>
  </section>

  <section id="overview-input" aria-label="输入">
    {@render heading("input", Hand, "输入")}
    <dl>
      <dt>手部追踪</dt>
      <dd title="显示头显的手部追踪状态。手柄接管情况见输入页的「手柄自动融合」。">
        {#if !live}等待串流
        {:else if !live.hands_enabled}<span title="请在头显上允许手部追踪后重新连接">未启用</span>
        {:else}
          {#each ["左手", "右手"] as hand, side}
            {const tracked = $derived(live.hands_active[side])}
            <span class={["badge", { online: tracked }]}><i class="dot"></i>{hand}{tracked ? "已追踪" : "未追踪"}</span>
          {/each}
        {/if}
      </dd>
      <dt>眼动追踪</dt>
      <dd>
        {#if !live}等待串流
        {:else}
          <span class={["badge", { online: live.gaze_active }]} title={live.gaze_active ? undefined : "请在头显上允许眼动追踪后重新连接"}>
            <i class="dot"></i>{live.gaze_active ? "已就绪" : "暂无数据"}
          </span>
        {/if}
      </dd>
      <dt>手柄融合</dt><dd><span class="name" title={fusion}>{fusion}</span></dd>
      <dt>手势模块</dt>
      <dd>{#if modules}已启用 {modules.filter(m => m.enabled).length} / {modules.length}{:else}—{/if}</dd>
    </dl>
  </section>

  <section id="overview-environment" aria-label="环境">
    {@render heading("environment", Scan, "环境")}
    <dl>
      <dt>透视</dt><dd>{passthrough}</dd>
      <dt>空间对齐</dt><dd class={{ online: alignment?.applied }}>{alignmentState}</dd>
      <dt>空间锚点</dt>
      <dd>
        {#if alignment && (alignment.cached || alignment.catalog_ready)}
          {#if alignment.cached}<span class="detail">上次同步</span>{/if}
          已绑定 {alignment.saved} 个
        {:else}—{/if}
      </dd>
      <dt>基站</dt>
      <dd>
        {#if alignment?.station_status_known}
          {alignment.online_stations} 台在线<span class="detail">{alignment.valid_stations} 台位姿有效</span>
        {:else}—{/if}
      </dd>
    </dl>
  </section>

  <section id="overview-settings" aria-label="通用设置">
    {@render heading("settings", Settings, "通用设置")}
    <dl>
      <dt>SteamVR 环境</dt>
      <dd>{privateMode ? "私有实例" : "个人环境"}{#if steamVr.pending}<span class="detail">下次切换</span>{/if}</dd>
      <dt>共享输入数据</dt><dd>{core.sharing_error ? "异常" : core.share_inputs ? "已开启" : "已关闭"}</dd>
    </dl>
  </section>
</div>

<style>
  .overview {
    --gap: clamp(10px, 4vh - 14px, 18px);
    display: grid; grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--gap); margin-top: var(--gap); font-variant-numeric: tabular-nums;
  }
  section {
    padding: clamp(12px, 5vh - 20px, 21px) clamp(16px, 2.2vw, 27px);
    border: 1px solid var(--border); border-radius: 16px; background: white;
    box-shadow: 0 2px 5px #10265004;
  }
  h2 { font-size: 16px }
  button { width: 100%; gap: 10px; border-radius: 6px }
  button > :global(svg) { color: #8997af; margin-left: auto }
  button:hover, button:hover > :global(svg) { color: var(--blue) }
  .icon {
    width: 30px; height: 30px; display: grid; place-items: center;
    border-radius: 9px; color: var(--blue); background: #eaf1ff;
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
    section, #overview-settings { padding-block: 7px }
    dl { row-gap: 2px; margin-top: 5px; line-height: 18px }
    h2 { font-size: 15px }
    .icon { width: 24px; height: 24px }
  }
</style>
