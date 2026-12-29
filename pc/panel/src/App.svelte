<script lang="ts">
  import { onMount, tick } from "svelte";
  import { invoke, isTauri } from "@tauri-apps/api/core";
  import {
    ArrowLeft, ArrowRight, Box, CircleAlert, Check, Play, Square, Headphones, LayoutDashboard,
    Hand, Mic, Monitor, PanelBottom, RefreshCw, Scan, Settings, Share2, SlidersHorizontal, Volume2, Wifi,
  } from "@lucide/svelte";
  import {
    applyingVideo, canApply, changed, direction, headsetReport, phases, preferences, projectionStatus, steamVrExitReminder, steamVrMode,
    validVideo, videoChanged, type AlignmentChange, type Audio, type DialChange, type GestureChange, type HeadsetChange, type Snapshot, type Video,
  } from "./model";
  import AlignmentSettings from "./AlignmentSettings.svelte";
  import AudioSettings from "./AudioSettings.svelte";
  import Headset from "./Headset.svelte";
  import InputSettings from "./InputSettings.svelte";
  import PassthroughSettings from "./PassthroughSettings.svelte";
  import VideoSettings from "./VideoSettings.svelte";
  import mark from "../app-icon.svg";

  type Page = "overview" | "audio" | "video" | "input" | "environment" | "settings";
  type Section = "passthrough" | "anchors";
  let page = $state<Page>("overview");
  const trail = $state<{ page: Page; top: number; focus: string }[]>([]);
  let core = $state.raw<Snapshot | null>(null);
  let audio = $state<Audio>({
    downlink: false, uplink: false, device_id: null, output_id: null, mic_source: "UNPROCESSED",
  });
  let lastCheck = $state("");
  let loading = $state(false);
  let saving = $state(false);
  let videoDraft = $state.raw<Video | null>(null);
  let videoError = $state("");
  let videoTimer: number | undefined;
  let switching = $state(false);
  let streamError = $state("");
  const settingCommands = {
    share_inputs: "set_input_sharing", private_steamvr: "set_private_steamvr", index_fusion: "set_index_fusion",
  };
  let settingErrors = $state({ share_inputs: "", private_steamvr: "", index_fusion: "" });
  const steamVr = $derived(steamVrMode(core));
  const exitReminder = $derived(steamVrExitReminder(core));
  const steamVrRunning = $derived(steamVr.active !== null || !!core?.stream?.server_pid ||
    core?.phase === "streaming" || core?.phase === "reconnecting");
  let alignmentError = $state("");
  const alignmentAlert = $derived.by(() => {
    const state = core?.alignment;
    if (!state?.enabled || core?.phase !== "streaming") return "";
    if (state.cached && state.phase !== "error" && state.phase !== "blocked") return "";
    if (state.phase === "error" || state.phase === "blocked") return state.message || "暂时无法恢复空间对齐。";
    const warning = state.anchors.find(a => a.visible && a.warning)?.warning ||
      (state.phase === "conflict" ? "检测到锚点冲突，请检查房间和基站位置。" : "");
    return warning && state.applied ? "对齐仍生效。" + warning : warning;
  });
  let gestureError = $state("");
  let dialError = $state("");
  let passthroughError = $state("");
  const headset = $derived(core ? headsetReport(core) : null);
  const armAlert = $derived(headset?.armAlert);
  let canStart = $derived(core?.phase === "idle" || core?.phase === "error");
  let failed = $state("");
  let restartError = "";
  let message = $state("");
  let saved = $state(false);
  let ticket = 0;
  let dirty = $derived(!!core && changed(core, audio));
  let session = $derived(core ? phases[core.phase] ?? ["未知会话状态", "请检查面板与核心的版本。"] : null);
  const version = __APP_VERSION__;

  function applySnapshot(value: Snapshot, reset = false) {
    // A poll must not overwrite the user's draft while editing.
    const sync = reset || !dirty;
    if (core && changed(core, value) && saved) clearMessage();
    if (core && videoChanged(core.video, value.video)) videoError = "";
    if (core?.share_inputs !== value.share_inputs) settingErrors.share_inputs = "";
    if (core?.private_steamvr !== value.private_steamvr) settingErrors.private_steamvr = "";
    if (core?.index_fusion !== value.index_fusion || core?.fusion_preset !== value.fusion_preset) settingErrors.index_fusion = "";
    if (core?.alignment?.phase !== value.alignment?.phase || core?.phase !== value.phase) alignmentError = "";
    if (core?.phase !== value.phase) dialError = passthroughError = "";
    core = value;
    if (sync) audio = preferences(value);
    restartError = "";
    failed = "";
  }

  function stamp() {
    lastCheck = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  }

  async function refresh(manual = false) {
    if (loading || saving || switching) return;
    const mine = ++ticket;
    // The tray owns the initial launch. Polls only observe the core.
    const reconnect = manual && !core;
    loading = true;
    if (manual) {
      clearMessage();
      streamError = "";
      settingErrors = { share_inputs: "", private_steamvr: "", index_fusion: "" };
      alignmentError = "";
      gestureError = "";
      dialError = passthroughError = "";
    }
    try {
      if (!isTauri()) throw "请使用桌面面板连接本机串流核心。";
      const value = await invoke<Snapshot>(reconnect ? "restart_core" : "status");
      if (ticket === mine) applySnapshot(value);
    } catch (error) {
      if (ticket === mine) {
        core = null;
        const reason = typeof error === "string" ? error : error instanceof Error ? error.message : "";
        // A generic pipe error on a later poll must not hide the launch failure.
        if (reconnect) restartError = reason || "无法启动串流核心。";
        failed = restartError || reason || "暂时无法获取串流状态。";
        clearMessage();
        window.clearTimeout(videoTimer);
        videoDraft = null;
        videoError = "";
      }
    } finally {
      if (ticket === mine) {
        loading = false;
        stamp();
      }
    }
  }

  async function toggleStream() {
    if (saving || switching || !core || core.phase === "stopping") return;
    switching = true;
    ++ticket;
    loading = false;
    streamError = "";
    try {
      applySnapshot(await invoke<Snapshot>(canStart ? "start_stream" : "stop_stream"));
      stamp();
    } catch (error) {
      streamError = typeof error === "string" ? error : "操作未完成，请刷新状态。";
    } finally {
      switching = false;
    }
  }

  async function saveSetting(key: keyof typeof settingCommands, preset?: string) {
    if (saving || switching || !core) return;
    switching = true;
    ++ticket;
    loading = false;
    settingErrors[key] = "";
    try {
      // Keep the last confirmed value until the core has persisted the change.
      const updated = preset === undefined
        ? await invoke<Snapshot>(settingCommands[key], { enabled: !core[key] })
        : await invoke<Snapshot>("set_fusion_preset", { preset });
      applySnapshot(updated);
      stamp();
    } catch (error) {
      settingErrors[key] = typeof error === "string" ? error : "未能确认设置，请刷新状态。";
    } finally {
      switching = false;
    }
  }

  async function editInput({ command, args }: GestureChange | DialChange) {
    const dial = command === "set_dial" || command === "headset_control" ||
      command === "set_home_capture" || command === "configure_headset";
    const ready = command === "configure_headset" ? core?.headset_setup
      : command === "set_home_capture" ? core?.capture
      : dial ? core?.dial : core?.gestures;
    if (saving || switching || !ready) return false;
    switching = true;
    ++ticket;
    loading = false;
    if (dial) dialError = "";
    else gestureError = "";
    try {
      // Cancelling the native file picker leaves the confirmed state intact.
      const updated = await invoke<Snapshot | null>(command, args);
      if (updated) {
        applySnapshot(updated);
        stamp();
      }
      return !!updated;
    } catch (error) {
      if (dial) dialError = typeof error === "string" ? error : "头显按键设置未更新，请刷新状态。";
      else gestureError = typeof error === "string" ? error : "手势设置未更新，请刷新状态。";
      return false;
    } finally {
      switching = false;
    }
  }

  async function navigate(next: Page, section?: Section) {
    if (next !== page) {
      trail.push({ page, top: window.scrollY, focus: document.activeElement?.id ?? "" });
      page = next;
    }
    await tick();
    if (!section) {
      window.scrollTo(0, 0);
      return;
    }
    document.getElementById(section + "-title")?.focus({ preventScroll: true });
    document.getElementById(section + "-settings")?.scrollIntoView({ block: "start" });
  }

  function showSection(section: Section) {
    return navigate("environment", section);
  }

  async function goBack() {
    const last = trail.pop();
    if (!last) return;
    page = last.page;
    await tick();
    window.scrollTo(0, last.top);
    if (last.focus) document.getElementById(last.focus)?.focus({ preventScroll: true });
  }

  async function editHeadset({ command, args }: HeadsetChange) {
    if (saving || switching || !core?.passthrough) return;
    switching = true;
    ++ticket;
    loading = false;
    passthroughError = "";
    try {
      applySnapshot(await invoke<Snapshot>(command, args));
      stamp();
    } catch (error) {
      passthroughError = typeof error === "string" ? error : "无法确认头显设置，请刷新状态。";
    } finally {
      switching = false;
    }
  }

  async function readDetails(target: string) {
    // A one-off details response may arrive after a newer status poll. Only
    // the open dialog consumes it, never replace the main snapshot with it.
    const snapshot = await invoke<Snapshot>("alignment_details", { target });
    const details = snapshot.alignment?.details;
    if (!details || details.target !== target) throw "锚点已变化，请刷新后重试。";
    return details;
  }

  async function editAlignment({ command, args }: AlignmentChange) {
    if (saving || switching || !core?.alignment) return false;
    switching = true;
    ++ticket;
    loading = false;
    alignmentError = "";
    try {
      applySnapshot(await invoke<Snapshot>(command, args));
      stamp();
      return true;
    } catch (error) {
      alignmentError = typeof error === "string" ? error : "空间对齐操作未完成，请刷新状态。";
      return false;
    } finally {
      switching = false;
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

  // Preview slider input until release, then coalesce it with any nearby
  // encoder edits and repeated keypresses into one IPC request.
  function editVideo(next: Video) {
    window.clearTimeout(videoTimer);
    videoDraft = next;
    videoError = "";
  }

  function commitVideo() {
    window.clearTimeout(videoTimer);
    videoTimer = window.setTimeout(saveVideo, 180);
  }

  async function saveVideo() {
    if (!core || !videoDraft) return;
    // Serialize writes without disabling the controls. A previous save may
    // still be in flight, even if this edit returns to the original value.
    if (saving || switching) return commitVideo();
    const settings = videoDraft;
    if (!validVideo(settings) || (!videoChanged(core.video, settings) && !core.stream?.video_error)) {
      videoDraft = null;
      return;
    }
    saving = true;
    ++ticket;
    loading = false;
    try {
      applySnapshot(await invoke<Snapshot>("set_video", { settings }));
      stamp();
    } catch (error) {
      if (videoDraft === settings) {
        videoError = typeof error === "string" ? error : "画面设置保存失败，请重试。";
      }
    } finally {
      if (videoDraft === settings) videoDraft = null;
      saving = false;
    }
  }

  async function save() {
    if (!canApply(core, audio) || saving || switching) return;
    saving = true;
    ++ticket;
    loading = false;
    clearMessage();
    try {
      const value = await invoke<Snapshot>("set_audio", { settings: $state.snapshot(audio) });
      applySnapshot(value, true);
      stamp();
      message = "音频设置已保存";
      saved = true;
    } catch (error) {
      message = typeof error === "string" ? error : "保存失败，请重试。";
    } finally {
      saving = false;
    }
  }

  // The driver replies asynchronously. Refresh the active values promptly
  // without increasing idle polling or writing another setting.
  $effect(() => {
    if (page !== "video" || !core || !applyingVideo(core)) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void refresh();
    }, 250);
    return () => window.clearInterval(timer);
  });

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
      window.clearTimeout(videoTimer);
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", visible);
    };
  });

  // Read the core's short-lived gesture indicators and ADB setup status on the input tab.
  $effect(() => {
    if (page !== "input" || (core?.phase !== "streaming" && !core?.headset_setup?.busy)) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void refresh();
    }, 300);
    return () => window.clearInterval(timer);
  });

  // Track APK confirmations and anchor states on the environment tab.
  $effect(() => {
    const stations = page === "environment" && core?.alignment && steamVrRunning;
    const headset = page === "environment" && core?.headset_setup &&
      (core.phase === "streaming" || core.headset_setup.arm_sync_busy);
    if (!stations && !headset) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void refresh();
    }, core?.alignment?.manual ? 200 : 750);
    return () => window.clearInterval(timer);
  });
</script>

<header>
  <div class="bar">
    <div class="brand">
      <button class="back" aria-label="返回" title="返回" disabled={!trail.length} onclick={goBack}>
        <ArrowLeft size={18} /><span>返回</span>
      </button>
      <img src={mark} alt="" width="35" height="35" />
      PICO SteamVR Pro
    </div>
    <nav aria-label="控制面板">
      <button aria-current={page === "overview" ? "page" : undefined} onclick={() => navigate("overview")}>
        <LayoutDashboard size={17} />概览
      </button>
      <button aria-current={page === "video" ? "page" : undefined} onclick={() => navigate("video")}>
        <Monitor size={17} />画面
        {#if videoError || core?.stream?.video_error}<span class="pending" aria-label="画面设置异常"></span>{/if}
      </button>
      <button aria-current={page === "audio" ? "page" : undefined} onclick={() => navigate("audio")}>
        <SlidersHorizontal size={17} />音频
        {#if dirty}<span class="pending" aria-label="有未保存的音频设置"></span>{/if}
      </button>
      <button aria-current={page === "input" ? "page" : undefined} onclick={() => navigate("input")}>
        <Hand size={17} />输入
      </button>
      <button aria-current={page === "environment" ? "page" : undefined} onclick={() => navigate("environment")}>
        <Scan size={17} />环境
        {#if alignmentAlert || armAlert}<span class="pending warning" aria-label={alignmentAlert ? "空间对齐提醒" : "手臂透视提醒"}></span>{/if}
      </button>
      <button aria-current={page === "settings" ? "page" : undefined} onclick={() => navigate("settings")}>
        <Settings size={17} />设置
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
    {#if alignmentAlert}
      <div class="notice alignment-alert" role="alert">
        <CircleAlert size={17}/>{alignmentAlert}
        <button id="overview-anchors-link" class="link" onclick={() => showSection("anchors")}>查看锚点 <ArrowRight size={15}/></button>
      </div>
    {/if}
    {#if armAlert}
      <div class="notice arm-alert" role="alert">
        <CircleAlert size={17}/><span>{armAlert}</span>
        <button id="overview-arms-link" class="link" onclick={() => showSection("passthrough")}>查看透视设置 <ArrowRight size={15}/></button>
      </div>
    {/if}
    <section class="hero" aria-labelledby="session-title">
      <div class="art"><Headset live={core?.phase === "streaming"}/></div>
      <div class="copy">
        <div class="eyebrow"><Wifi size={17} /> 局域网串流</div>
        <h1 id="session-title">{session?.[0] ?? (lastCheck ? "尚未连接核心" : "正在连接核心")}</h1>
        {#if core?.phase === "reconnecting"}
          <p role="status">{session?.[1]}</p>
          {#if streamError || core.stream?.error}<p role="alert">{streamError || core.stream?.error}</p>{/if}
        {:else}
          <p role="status">{streamError || core?.stream?.error || exitReminder || session?.[1] || failed || "正在读取本机串流状态。"}</p>
        {/if}
        {#if core?.phase === "listening" && core.stream?.address}
          <p class="metrics">本机地址　{core.stream.address}</p>
        {:else if core?.peer && core.phase !== "reconnecting"}
          <p class="metrics">{core.peer}
            {#if core.phase === "streaming" && core.stream}
              · {core.stream.fps.toFixed(1)} fps · 编码 {(core.stream.encode_us/1000).toFixed(1)} ms
            {:else if core.stream?.server_pid} · 头显驱动已就绪{/if}
          </p>
        {/if}
        <div class="session-actions">
          {#if core}
            <button class="refresh" disabled={switching || saving || core.phase === "stopping"} onclick={toggleStream}>
              {#if canStart}
                <Play size={16} />开启服务
              {:else}
                <Square size={15} />{core.phase === "listening" ? "关闭服务" : "停止串流"}
              {/if}
            </button>
          {/if}
          <button class={core ? "check-status" : "refresh"} disabled={loading || switching || saving} onclick={() => refresh(true)}>
            <span class={{ spin: loading }}><RefreshCw size={16} /></span>
            {core ? "刷新状态" : "重新连接"}
          </button>
        </div>
        {#if core?.phase === "reconnecting"}
          <p class="trust">停止串流或退出 PSVRP 会关闭本次启动的 SteamVR。</p>
        {:else if core}
          <p class="trust">仅在可信局域网开启服务，同网段设备可直接连接。</p>
        {/if}
      </div>
    </section>

    <div class="section-title">
      <h2>双向音频</h2>
      <button class="link" onclick={() => navigate("audio")}>音频设置 <ArrowRight size={16} /></button>
    </div>
    <div class="routes">
      {#each [true, false] as output}
        <article>
          <div class="row">
            <span class={["tile", { mic: !output }]}>
              {#if output}<Volume2 size={23}/>{:else}<Mic size={23}/>{/if}
            </span>
            <div>
              <h3>{output ? "音频输出" : "音频输入"}</h3>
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
  {:else if page === "video"}
    <section class="settings picture" aria-labelledby="video-title">
      <div class="section-title">
        <h1 id="video-title">画面设置</h1>
        <button class="link" disabled={loading || saving || switching} onclick={() => refresh(true)}>
          <span class={{ spin: loading }}><RefreshCw size={16} /></span>
          {core ? "刷新状态" : "重新连接"}
        </button>
      </div>
      {#if core}
        <VideoSettings
          video={videoDraft ?? core.video} {core}
          {videoError} edit={editVideo} commit={commitVideo}
        />
      {:else}
        <div class="notice" role="status"><CircleAlert size={17}/>{failed || "正在读取画面设置。"}</div>
      {/if}
    </section>
  {:else if page === "input"}
    <section class="settings input" aria-labelledby="input-title">
      <div class="section-title">
        <h1 id="input-title">输入设置</h1>
        <button class="link" disabled={saving || switching} onclick={() => refresh(true)}>
          <RefreshCw size={16} />{core ? "刷新状态" : "重新连接"}
        </button>
      </div>
      {#if core}
        <InputSettings {core} error={gestureError} {dialError} busy={saving || switching} edit={editInput}
          {showSection}
          fusionError={settingErrors.index_fusion} setFusion={preset => saveSetting("index_fusion", preset)} />
      {:else}
        <div class="notice" role="status"><CircleAlert size={17}/>{failed || "正在读取输入设置。"}</div>
      {/if}
    </section>
  {:else if page === "environment"}
    <section class="settings environment" aria-labelledby="environment-title">
      <div class="section-title">
        <h1 id="environment-title">环境设置</h1>
        <button class="link" disabled={loading || saving || switching} onclick={() => refresh(true)}>
          <span class={{ spin: loading }}><RefreshCw size={16} /></span>
          {core ? "刷新状态" : "重新连接"}
        </button>
      </div>
      {#if core?.passthrough && headset}
        <PassthroughSettings settings={core.passthrough} {headset} projection={projectionStatus(core)}
          streaming={core.phase === "streaming"}
          busy={saving || switching} error={passthroughError} edit={editHeadset}/>
      {/if}
      {#if !core}
        <div class="notice" role="status"><CircleAlert size={17}/>{failed || "正在读取环境设置。"}</div>
      {:else if core.alignment}
        <AlignmentSettings alignment={core.alignment} session={core.phase} {steamVrRunning} privateMode={steamVr.active ?? steamVr.saved}
          busy={saving || switching} error={alignmentError} edit={editAlignment} {readDetails}/>
      {:else}
        <div class="notice" role="status"><CircleAlert size={17}/>当前核心不支持空间对齐，请更新桌面程序。</div>
      {/if}
    </section>
  {:else if page === "settings"}
    <section class="settings" aria-labelledby="settings-title">
      <div class="section-title">
        <h1 id="settings-title">通用设置</h1>
        <button class="link" disabled={loading || saving || switching} onclick={() => refresh(true)}>
          <span class={{ spin: loading }}><RefreshCw size={16} /></span>
          {core ? "刷新状态" : "重新连接"}
        </button>
      </div>
      {#if !core}
        <div class="notice" role="status"><CircleAlert size={17}/>{failed || "正在读取设置。"}</div>
      {:else}
        <div class="settings-card">
          <div class="option">
            <span class="tile"><Box size={23}/></span>
            <div>
              <h3 id="steamvr-label">使用私有 SteamVR 实例</h3>
              <div id="steamvr-note">
                <p>默认沿用你的 SteamVR 设置、输入绑定和其他驱动。本次启动会跳过 PICO Connect 驱动。开启私有实例后使用独立设置，外部驱动只加载 PSVRP。</p>
                <p role="status">
                  {#if steamVr.active === null}
                    下次启动将使用{steamVr.saved ? "私有实例" : "个人环境"}。{exitReminder}
                  {:else}
                    本次使用{steamVr.active ? "私有实例" : "个人环境"}。
                    {#if steamVr.pending}
                      下次启动 SteamVR 时将切换到{steamVr.saved ? "私有实例" : "个人环境"}。
                    {:else}
                      更改在下次启动 SteamVR 时生效，不会中断串流。
                    {/if}
                  {/if}
                </p>
              </div>
            </div>
            <button class="switch" role="switch" aria-labelledby="steamvr-label"
              aria-describedby="steamvr-note" aria-checked={steamVr.saved}
              disabled={saving || switching} onclick={() => saveSetting("private_steamvr")}></button>
          </div>
          {#if settingErrors.private_steamvr}
            <div class="notice" role="alert"><CircleAlert size={17}/>{settingErrors.private_steamvr}</div>
          {:else if steamVr.pending}
            <div class="notice" role="status"><CircleAlert size={17}/>退出游戏后，在概览页停止串流，再开启服务并重新连接头显。</div>
          {/if}
        </div>
        <div class="settings-card">
          <div class="option">
            <span class="tile"><Share2 size={23}/></span>
            <div>
              <h3 id="sharing-label">共享输入数据</h3>
              <div id="sharing-note">
                <p>串流时，同一 Windows 登录会话的应用可通过共享内存读取头部位姿、瞳距和经头显授权的视线方向、双手关节与捏合强度。</p>
                <p>更改立即保存并生效。关闭共享不影响 SteamVR 手追、眼动或串流。</p>
              </div>
            </div>
            <button class="switch" role="switch" aria-labelledby="sharing-label"
              aria-describedby="sharing-note" aria-checked={core.share_inputs}
              disabled={saving || switching} onclick={() => saveSetting("share_inputs")}></button>
          </div>
          {#if settingErrors.share_inputs || core.sharing_error}
            <div class="notice" role="alert"><CircleAlert size={17}/>{settingErrors.share_inputs || core.sharing_error}</div>
          {/if}
        </div>
      {/if}
    </section>
  {:else}
    <section class="settings" aria-labelledby="audio-title">
      <div class="section-title">
        <h1 id="audio-title">音频设置</h1>
        <button class="link" disabled={loading || saving || switching} onclick={() => refresh(true)}>
          <span class={{ spin: loading }}><RefreshCw size={16} /></span>
          {core ? "重新检测" : "重新连接"}
        </button>
      </div>
      {#if !core && failed}
        <div class="notice" role="status"><CircleAlert size={17} />{failed}</div>
      {:else if core?.audio_error}
        <div class="notice" role="alert"><CircleAlert size={17} />{core.audio_error}</div>
      {/if}
      <AudioSettings {core} {audio} busy={saving || switching}
        edit={(patch) => { clearMessage(); audio = { ...audio, ...patch }; }}
      />

      <div class="actions">
        <span role="status" class={{ success: saved }}>
          {#if message}
            {#if saved}<Check size={16}/>{:else}<CircleAlert size={16}/>{/if}
            {message}
          {/if}
        </span>
        <button class="secondary" disabled={!dirty || saving || switching} onclick={reset}>还原</button>
        <button class="primary" disabled={!canApply(core, audio) || saving || switching} onclick={save}>
          {saving ? "保存中…" : "保存设置"}
        </button>
      </div>
    </section>
  {/if}

  <footer>
    <span><PanelBottom size={16}/>关闭窗口后，可从系统托盘重新打开。</span>
    <span>{#if lastCheck}上次检测 {lastCheck} · {/if}v{version}</span>
  </footer>
</main>
