<script lang="ts">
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
    ? core?.outputs.find(d => d.id === active?.output_id)?.name ?? "原播放设备"
    : "系统默认播放设备");
  const activeInput = $derived(core?.devices.find(d => d.id === active?.device_id)?.name ?? "原录音设备");
</script>

<div class="routes">
  <section class="settings-card" aria-labelledby="sound-label">
    <div class="option">
      <span class="tile"><Volume2 size={18}/></span>
      <div>
        <div class="title-line">
          <h2 id="sound-label">音频输出</h2>
          <Help label="音频输出" text="头显可听到所选播放设备的全部声音。电脑继续播放，Windows 默认设备保持不变。请仅在可信局域网开启。" />
        </div>
        <p>电脑 → 头显</p>
      </div>
      <button class="switch" role="switch" aria-labelledby="sound-label" aria-describedby="output-note"
        aria-checked={!!core && audio.downlink} disabled={disabled || (missingOutput && !audio.downlink)}
        onclick={() => edit({ downlink: !audio.downlink })}></button>
    </div>
    <label for="output">Windows 播放设备</label>
    <div class="select-wrap">
      <select id="output" data-tooltip={core?.outputs.find(d => d.id === audio.output_id)?.name} disabled={disabled} value={core ? audio.output_id ?? "" : ""}
        onchange={(e) => edit({ output_id: e.currentTarget.value || null })}>
        <option value="">{core ? "系统默认播放设备" : "等待核心连接"}</option>
        {#if core && missingOutput}<option value={audio.output_id} disabled>原播放设备不可用</option>{/if}
        {#each core?.outputs ?? [] as device}
          <option value={device.id}>{device.name}</option>
        {/each}
      </select>
      <ChevronDown size={16}/>
    </div>
    {#if core && missingOutput}
      <p class="warning">播放设备已离线，请重新选择</p>
    {/if}
    <p id="output-note">头显将收到此设备的全部声音</p>
    <div class="current" role="status">
      <span class={["badge", { online: core?.downlink_active }]}>
        <span class="dot"></span><span>{direction(core, "downlink")}</span>
      </span>
      {#if core?.downlink_active}<p>当前使用 {activeOutput}</p>{/if}
      {#if core?.downlink_active && pendingAudio(core, "downlink")}<p>新设备下次连接生效</p>{/if}
    </div>
  </section>

  <section class="settings-card" aria-labelledby="mic-label">
    <div class="option">
      <span class="tile"><Mic size={18}/></span>
      <div>
        <div class="title-line">
          <h2 id="mic-label">音频输入</h2>
          <Help label="音频输入" text="在头显上允许录音，并在 VRChat 或 Discord 中选择同名录音设备。可启用 PICO 或 Steam 虚拟麦克风，也可安装 VB-CABLE。设备列表会自动更新。&#10;https://vb-audio.com/Cable/" />
        </div>
        <p>头显 → 电脑</p>
      </div>
      <button class="switch" role="switch" aria-labelledby="mic-label" aria-describedby="input-note"
        aria-checked={!!core && audio.uplink} disabled={disabled || (!chosen && !audio.uplink)}
        onclick={() => edit({ uplink: !audio.uplink })}></button>
    </div>
    <label for="device">Windows 录音设备</label>
    <div class="select-wrap">
      <select id="device" data-tooltip={core?.devices.find(d => d.id === audio.device_id)?.name}
        disabled={disabled || !core?.devices.length}
        value={core ? audio.device_id ?? "" : ""}
        onchange={(e) => edit({ device_id: e.currentTarget.value || null })}>
        <option value="" disabled={audio.uplink}>
          {!core ? "等待核心连接" : !core.devices.length ? "未检测到虚拟麦克风" : "选择虚拟麦克风"}
        </option>
        {#if core && audio.device_id && !chosen}
          <option value={audio.device_id} disabled>原录音设备不可用</option>
        {/if}
        {#each core?.devices ?? [] as device}
          <option value={device.id}>{device.name}</option>
        {/each}
      </select>
      <ChevronDown size={16}/>
    </div>
    <p id="input-note" class={{ warning: core && !chosen && (audio.device_id || !core.devices.length) }}>
      {#if !core}等待连接
      {:else if !core.devices.length}请启用虚拟麦克风，设备列表会自动更新
      {:else if !chosen}{audio.device_id ? "录音设备已离线，请重新选择" : "请先选择虚拟麦克风"}
      {:else}需在头显上允许录音{/if}
    </p>
    <div class="title-line">
      <label for="mic-source">麦克风处理模式</label>
      <Help label="处理模式" text="原始采集会请求未经处理的声音。其他模式使用头显系统对应的音频处理，实际效果取决于系统。&#10;所选模式 · {audio.mic_source}" />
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
      {#if core?.uplink_active && active}<p>当前使用 {activeInput} · {micSources[active.mic_source]}</p>{/if}
      {#if core?.uplink_active && pendingAudio(core, "uplink")}<p>新设置下次连接生效</p>{/if}
    </div>
  </section>
</div>
<style>
  .routes { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: var(--card-gap) }
  .settings-card {
    display: flex; flex-direction: column; gap: 6px;
    overflow-wrap: anywhere;
  }
  .option { border-bottom: 1px solid #e8ecf4; margin-bottom: 10px }
  .option p { margin-top: 1px }
  label { font-size: 13px; font-weight: 550; line-height: 20px }
  p + .title-line { margin-top: 8px }
  .select-wrap { position: relative }
  select {
    width: 100%; appearance: none; border: 1px solid #c9d2e2; background: white;
    border-radius: 9px; padding: 8px 34px 8px 11px; line-height: 1.5; text-overflow: ellipsis;
  }
  select:hover:enabled { border-color: #9db7f4 }
  .select-wrap :global(svg) { position: absolute; top: 50%; transform: translateY(-50%); right: 12px; pointer-events: none }
  select:disabled { background: #f5f7fa; color: var(--secondary) }
  .settings-card > p { margin: 0; font-size: 12px }
  .settings-card .warning { color: #915017 }
  .current {
    display: flex; flex-wrap: wrap; gap: 4px 10px; align-items: center;
    border-top: 1px solid #e8ecf4; margin-top: auto; padding: 12px 0;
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
