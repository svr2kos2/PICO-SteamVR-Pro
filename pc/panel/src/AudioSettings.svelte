<script lang="ts">
  import { ChevronDown, Mic, Volume2 } from "@lucide/svelte";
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

<div class="routes audio">
  <section class="settings-card" aria-labelledby="sound-label">
    <div class="option">
      <span class="tile"><Volume2 size={23}/></span>
      <div>
        <h3 id="sound-label">音频输出</h3>
        <p>电脑 → 头显</p>
      </div>
      <button class="switch" role="switch" aria-labelledby="sound-label" aria-describedby="output-note"
        aria-checked={!!core && audio.downlink} disabled={disabled || (missingOutput && !audio.downlink)}
        onclick={() => edit({ downlink: !audio.downlink })}></button>
    </div>
    <label for="output">Windows 播放设备</label>
    <div class="select-wrap">
      <select id="output" disabled={disabled} value={core ? audio.output_id ?? "" : ""}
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
      <p class="warning">原播放设备已离线。请重新连接或选择其他设备。</p>
    {/if}
    <p id="output-note">仅在可信局域网开启。头显可听到所选设备播放的全部声音。</p>
    <p>电脑会继续播放声音，Windows 默认设备保持不变。</p>
    <div class="current">
      <span class={["badge", { online: core?.downlink_active }]}>
        当前状态<span class="dot"></span><span>{direction(core, "downlink")}</span>
      </span>
      {#if core?.downlink_active}<p>当前使用 {activeOutput}</p>{/if}
      {#if core?.downlink_active && pendingAudio(core, "downlink")}<p>新设备将在下次连接时使用。</p>{/if}
    </div>
  </section>

  <section class="settings-card" aria-labelledby="mic-label">
    <div class="option">
      <span class="tile mic"><Mic size={23}/></span>
      <div>
        <h3 id="mic-label">音频输入</h3>
        <p>头显 → 电脑</p>
      </div>
      <button class="switch" role="switch" aria-labelledby="mic-label" aria-describedby="input-note"
        aria-checked={!!core && audio.uplink} disabled={disabled || (!chosen && !audio.uplink)}
        onclick={() => edit({ uplink: !audio.uplink })}></button>
    </div>
    <label for="device">Windows 录音设备</label>
    <div class="select-wrap">
      <select id="device" disabled={disabled || !core?.devices.length}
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
    {#if core && !core.devices.length}
      <p class="warning">请启用 PICO 或 Steam 虚拟麦克风，或安装 VB-CABLE 后点「重新检测」。</p>
      <p><code>https://vb-audio.com/Cable/</code></p>
    {:else if core && !chosen}
      <p class={{ warning: !!audio.device_id }}>请先选择可用的虚拟麦克风，再开启音频输入。</p>
    {/if}
    <label for="mic-source">麦克风处理模式</label>
    <div class="select-wrap">
      <select id="mic-source" disabled={disabled} value={audio.mic_source}
        onchange={(e) => edit({ mic_source: e.currentTarget.value as Audio["mic_source"] })}>
        {#each Object.entries(micSources) as [value, label]}
          <option {value}>{label} · {value}</option>
        {/each}
      </select>
      <ChevronDown size={16}/>
    </div>
    <p id="input-note">请在头显系统中允许录音。在 VRChat 或 Discord 中选择同名录音设备。</p>
    <div class="current">
      <span class={["badge", { online: core?.uplink_active }]}>
        当前状态<span class="dot"></span><span>{direction(core, "uplink")}</span>
      </span>
      {#if core?.uplink_active && active}<p>当前使用 {activeInput} · {micSources[active.mic_source]}</p>{/if}
      {#if core?.uplink_active && pendingAudio(core, "uplink")}<p>新设置将在下次连接时使用。</p>{/if}
    </div>
  </section>
</div>
<p class="timing">保存后，关闭的方向立即停止，另一方向可能短暂中断。其他更改在头显下次连接时生效。</p>

<style>
  .settings-card {
    display: flex; flex-direction: column; min-width: 0; padding: 0 clamp(18px, 2.4vw, 30px);
    overflow-wrap: anywhere;
  }
  .option p { margin-top: 4px }
  label { font-size: 13px; font-weight: 550; margin-bottom: 8px }
  p + label, .select-wrap + label { margin-top: 17px }
  .select-wrap { position: relative }
  select {
    width: 100%; appearance: none; border: 1px solid #c9d2e2; background: white;
    border-radius: 9px; padding: 10px 36px 10px 13px; line-height: 1.5; text-overflow: ellipsis;
  }
  .select-wrap :global(svg) { position: absolute; top: 50%; transform: translateY(-50%); right: 14px; pointer-events: none }
  select:disabled { background: #f5f7fa; color: var(--secondary) }
  code { color: var(--blue); user-select: all }
  .settings-card .warning { color: #915017 }
  .current { border-top: 1px solid #e8ecf4; margin: auto 0 0; padding: 15px 0 }
  p:has(+ .current) { margin-bottom: 18px }
  .current p { font-size: 12px; margin-top: 4px }
  .timing { margin-top: 16px; color: var(--secondary); font-size: 13px; line-height: 1.6 }
  @media (max-width: 740px) {
    .audio { grid-template-columns: minmax(0,1fr) }
  }
</style>
