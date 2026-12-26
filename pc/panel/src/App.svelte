<script lang="ts">
  import { onMount } from "svelte";
  import { invoke, isTauri } from "@tauri-apps/api/core";
  import {
    ArrowRight, CircleAlert, Check, ChevronDown, Headphones, LayoutDashboard,
    Mic, Monitor, PanelBottom, RefreshCw, SlidersHorizontal, Volume2, Wifi,
  } from "@lucide/svelte";
  import {
    canApply, changed, direction, hasDevice, phases, preferences,
    type Audio, type Snapshot,
  } from "./model";
  import Headset from "./Headset.svelte";
  import mark from "../app-icon.svg";

  let page = $state<"overview" | "audio">("overview");
  let core = $state.raw<Snapshot | null>(null);
  let audio = $state<Audio>({ downlink: false, uplink: false, device_id: null });
  let lastCheck = $state("");
  let loading = $state(false);
  let saving = $state(false);
  let failed = $state("");
  let message = $state("");
  let saved = $state(false);
  let ticket = 0;
  let dirty = $derived(!!core && changed(core, audio));
  let chosen = $derived(hasDevice(core, audio.device_id));
  let canUplink = $derived(!!core && (chosen || audio.uplink));
  let session = $derived(core ? phases[core.phase] ?? ["未知会话状态", "请检查面板与核心的版本。"] : null);
  const version = __APP_VERSION__;

  function applySnapshot(value: Snapshot, reset = false) {
    // A poll must not overwrite the user's draft while editing.
    const sync = reset || !dirty;
    if (core && changed(core, value) && saved) clearMessage();
    core = value;
    if (sync) audio = preferences(value);
    failed = "";
  }

  function stamp() {
    lastCheck = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  }

  async function refresh(manual = false) {
    if (loading || saving) return;
    const mine = ++ticket;
    loading = true;
    if (manual) clearMessage();
    try {
      if (!isTauri()) throw "请使用桌面面板连接本机串流核心。";
      const value = await invoke<Snapshot>("status");
      if (ticket === mine) applySnapshot(value);
    } catch (error) {
      if (ticket === mine) {
        core = null;
        failed = typeof error === "string" ? error : "暂时无法获取串流状态。";
        clearMessage();
      }
    } finally {
      if (ticket === mine) {
        loading = false;
        stamp();
      }
    }
  }

  function clearMessage() {
    message = "";
    saved = false;
  }

  function reset() {
    if (core) audio = preferences(core);
    clearMessage();
  }

  async function save() {
    if (!canApply(core, audio) || saving) return;
    saving = true;
    ++ticket;
    loading = false;
    clearMessage();
    try {
      const value = await invoke<Snapshot>("set_audio", { settings: $state.snapshot(audio) });
      applySnapshot(value, true);
      stamp();
      message = "已应用音频设置";
      saved = true;
    } catch (error) {
      message = typeof error === "string" ? error : "应用失败，请重试。";
    } finally {
      saving = false;
    }
  }

  onMount(() => {
    void refresh();
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void refresh();
    }, 3000);
    const visible = () => {
      if (document.visibilityState === "visible") void refresh();
    };
    document.addEventListener("visibilitychange", visible);
    return () => {
      ++ticket;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", visible);
    };
  });
</script>

<header>
  <div class="bar">
    <div class="brand">
      <img src={mark} alt="" width="35" height="35" />
      PICO SteamVR Pro
    </div>
    <nav aria-label="控制面板">
      <button aria-current={page === "overview" ? "page" : undefined} onclick={() => page = "overview"}>
        <LayoutDashboard size={17} />概览
      </button>
      <button aria-current={page === "audio" ? "page" : undefined} onclick={() => page = "audio"}>
        <SlidersHorizontal size={17} />音频
        {#if dirty}<span class="pending" aria-label="有未应用的设置"></span>{/if}
      </button>
    </nav>
    <div class={["connection", { online: !!core }]} role="status">
      <span class="dot"></span>
      {core ? "核心在线" : lastCheck ? "核心离线" : "正在检测"}
    </div>
  </div>
</header>

<main>
  {#if page === "overview"}
    <section class="hero" aria-labelledby="session-title">
      <div class="art"><Headset live={core?.phase === "streaming"}/></div>
      <div class="copy">
        <div class="eyebrow"><Wifi size={17} /> 串流会话</div>
        <h1 id="session-title">{session?.[0] ?? (lastCheck ? "尚未连接核心" : "正在连接核心")}</h1>
        <p>{session?.[1] ?? (failed || "正在读取本机串流状态。")}</p>
        {#if !core && failed && isTauri()}
          <p class="tip">可运行 <code>start.ps1</code> 启动核心和面板。</p>
        {/if}
        {#if core?.peer}
          <div class="peer"><Headphones size={17} /><span>{core.peer}</span></div>
        {:else}
          <button class="refresh" disabled={loading} onclick={() => refresh(true)}>
            <span class={{ spin: loading }}><RefreshCw size={16} /></span>
            {core ? "刷新状态" : "重新连接"}
          </button>
        {/if}
      </div>
    </section>

    <div class="section-title">
      <h2>双向音频</h2>
      <button class="link" onclick={() => page = "audio"}>音频设置 <ArrowRight size={16} /></button>
    </div>
    <div class="routes">
      {#each [true, false] as output}
        <article>
          <div class="row">
            <span class={["tile", { mic: !output }]}>
              {#if output}<Volume2 size={23}/>{:else}<Mic size={23}/>{/if}
            </span>
            <div>
              <h3>{output ? "声音下行" : "麦克风上行"}</h3>
              <div class="path">
                {#if output}
                  <Monitor size={15}/>电脑 <ArrowRight size={14}/> <Headphones size={15}/>头显
                {:else}
                  <Headphones size={15}/>头显 <ArrowRight size={14}/> <Monitor size={15}/>电脑
                {/if}
              </div>
            </div>
          </div>
          <span class={["badge", { online: output ? core?.downlink_active : core?.uplink_active }]}>
            <span class="dot"></span>
            {direction(core, output ? "downlink" : "uplink")}
          </span>
        </article>
      {/each}
    </div>
  {:else}
    <section class="settings" aria-labelledby="audio-title">
      <div class="section-title">
        <h1 id="audio-title">音频设置</h1>
        <button class="link" disabled={loading || saving} onclick={() => refresh(true)}>
          <span class={{ spin: loading }}><RefreshCw size={16} /></span>
          {core ? "重新检测" : "重新连接"}
        </button>
      </div>
      {#if !core && failed}
        <div class="notice" role="status"><CircleAlert size={17} />{failed}</div>
      {/if}
      <div class="settings-card">
        <div class="option">
          <span class="tile"><Volume2 size={23}/></span>
          <div>
            <h3 id="sound-label">声音下行</h3>
            <p>在头显中播放电脑声音。</p>
          </div>
          <button class="switch" role="switch" aria-labelledby="sound-label"
            aria-checked={!!core && audio.downlink} disabled={!core || saving}
            onclick={() => { clearMessage(); audio.downlink = !audio.downlink; }}></button>
        </div>
        <div class="option">
          <span class="tile mic"><Mic size={23}/></span>
          <div>
            <h3 id="mic-label">麦克风上行</h3>
            <p>将头显麦克风送至电脑上的虚拟录音设备。需在头显授权录音。</p>
          </div>
          <button class="switch" role="switch" aria-labelledby="mic-label"
            aria-checked={!!core && audio.uplink} disabled={!canUplink || saving}
            onclick={() => { clearMessage(); audio.uplink = !audio.uplink; }}></button>
        </div>
        <div class="devices">
          <label for="device">Windows 录音设备</label>
          <div class="select-wrap">
            <select id="device" disabled={!core || !core.devices.length || saving}
              value={core ? audio.device_id ?? "" : ""}
              onchange={(e) => { clearMessage(); audio.device_id = e.currentTarget.value || null; }}>
              <option value="" disabled={audio.uplink}>
                {!core ? "等待核心连接" : !core.devices.length ? "未检测到可用设备" : "选择录音设备"}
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
            <p>请启用 PICO 或 Steam 虚拟麦克风，也可安装虚拟音频线后点「重新检测」。声音下行仍可独立使用。</p>
            <p>VB-CABLE 官方下载页　<code>https://vb-audio.com/Cable/</code></p>
          {:else if core && !chosen}
            <p>先选择录音设备，再开启麦克风上行。面板不会更改系统默认设备。</p>
          {:else}
            <p>在 VRChat 或 Discord 中使用同名的录音设备。</p>
          {/if}
        </div>
      </div>

      <div class="actions">
        <span role="status" class={{ success: saved }}>
          {#if message}
            {#if saved}<Check size={16}/>{:else}<CircleAlert size={16}/>{/if}
            {message}
          {/if}
        </span>
        <button class="secondary" disabled={!dirty || saving} onclick={reset}>还原</button>
        <button class="primary" disabled={!canApply(core, audio) || saving} onclick={save}>
          {saving ? "应用中…" : "应用设置"}
        </button>
      </div>
    </section>
  {/if}

  <footer>
    <span><PanelBottom size={16}/>关闭窗口后，可从系统托盘重新打开。</span>
    <span>{#if lastCheck}上次检测 {lastCheck} · {/if}v{version}</span>
  </footer>
</main>
