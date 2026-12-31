<script lang="ts">
  import { onMount, tick } from "svelte";
  import { invoke, isTauri } from "@tauri-apps/api/core";
  import {
    ArrowLeft, ArrowRight, Box, CircleAlert, Check, LayoutDashboard,
    Hand, Monitor, RefreshCw, Scan, Server, Settings, Share2, SlidersHorizontal, Wifi,
  } from "@lucide/svelte";
  import {
    alignmentPhase, applyingVideo, canApply, changed, headsetReport, preferences, projectionStatus, steamVrExitReminder, steamVrMode,
    validVideo, videoChanged, type AlignmentChange, type Audio, type DialChange, type FaceChange, type GestureChange, type HeadsetChange, type Snapshot, type Video,
  } from "./model";
  import AlignmentSettings from "./AlignmentSettings.svelte";
  import AudioSettings from "./AudioSettings.svelte";
  import Help from "./Help.svelte";
  import InputSettings from "./InputSettings.svelte";
  import Overview from "./Overview.svelte";
  import SessionCard from "./SessionCard.svelte";
  import PassthroughSettings from "./PassthroughSettings.svelte";
  import Lab from "./Lab.svelte";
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
  const wirelessAdb = $derived(core?.wireless_adb);
  let wirelessAdbError = $state("");
  let independent = $state<boolean | null>(null);
  let independentBusy = $state(false);
  let independentError = $state("");
  const steamVr = $derived(steamVrMode(core));
  const exitReminder = $derived(steamVrExitReminder(core));
  const steamVrRunning = $derived(steamVr.active !== null || !!core?.stream?.server_pid ||
    core?.phase === "streaming" || core?.phase === "reconnecting");
  let alignmentError = $state("");
  const alignmentAlert = $derived.by(() => {
    const state = core?.alignment;
    if (!state?.enabled || core?.phase !== "streaming") return null;
    if (state.phase === "error" || state.phase === "blocked") {
      const text = alignmentPhase(state) === "active" ? "锚点同步失败，对齐仍生效" : "空间对齐暂不可用";
      return { text, detail: state.message };
    }
    if (state.cached) return null;
    const warning = state.anchors.find(a => a.visible && a.warning)?.warning ||
      (state.phase === "conflict" ? "检测到锚点冲突，请检查房间和基站位置。" : "");
    if (!warning) return null;
    const text = state.phase === "conflict" ? "锚点冲突" : "请核对锚点和基站";
    return { text: state.applied ? text + "，对齐仍生效" : text, detail: warning };
  });
  let gestureError = $state("");
  let dialError = $state("");
  let faceError = $state("");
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
  const version = __APP_VERSION__;

  function applySnapshot(value: Snapshot, reset = false) {
    // A poll must not overwrite the user's draft while editing.
    const sync = reset || !dirty;
    if (core && changed(core, value) && saved) clearMessage();
    if (core && videoChanged(core.video, value.video)) videoError = "";
    if (core?.share_inputs !== value.share_inputs) settingErrors.share_inputs = "";
    if (core?.private_steamvr !== value.private_steamvr) settingErrors.private_steamvr = "";
    if (core?.wireless_adb?.automatic !== value.wireless_adb?.automatic) wirelessAdbError = "";
    if (core?.index_fusion !== value.index_fusion || core?.fusion_preset !== value.fusion_preset) settingErrors.index_fusion = "";
    if (core?.alignment?.phase !== value.alignment?.phase || core?.phase !== value.phase) alignmentError = "";
    if (core?.phase !== value.phase) faceError = dialError = passthroughError = "";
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
      wirelessAdbError = "";
      alignmentError = "";
      gestureError = "";
      faceError = dialError = passthroughError = "";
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

  // The tray owns this setting. A status poll must neither reread it nor
  // replace the result with a snapshot from the streaming process.
  $effect(() => {
    if (page === "settings" && independent === null && !independentBusy && !independentError) {
      void updateCoreMode();
    }
  });

  async function updateCoreMode(enabled?: boolean) {
    const writing = enabled !== undefined;
    if (independentBusy || (writing && (!core || independent === null || saving || switching))) return;
    independentBusy = true;
    independentError = "";
    if (writing) switching = true;
    try {
      if (!isTauri()) throw "请在桌面面板中设置核心运行方式。";
      const confirmed = writing
        ? await invoke<boolean>("set_core_independent", { enabled })
        : await invoke<boolean>("core_independent");
      if (typeof confirmed !== "boolean") throw "未收到核心运行方式，请重试。";
      independent = confirmed;
      if (writing && confirmed !== enabled) independentError = "核心运行方式未改变，请重试。";
    } catch (error) {
      independentError = typeof error === "string" && error.trim() ? error
        : writing ? "无法保存核心运行方式，请重试。" : "无法读取核心运行方式。";
    } finally {
      if (writing) switching = false;
      independentBusy = false;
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

  async function updateWirelessAdb(action: "toggle" | "once") {
    if (saving || switching || !wirelessAdb || (wirelessAdb.busy && !wirelessAdb.automatic)) return;
    if (action === "once" && wirelessAdb.automatic) return;
    switching = true;
    ++ticket;
    loading = false;
    wirelessAdbError = "";
    try {
      const updated = action === "toggle"
        ? await invoke<Snapshot>("set_auto_wireless_adb", { enabled: !wirelessAdb.automatic })
        : await invoke<Snapshot>("enable_wireless_adb");
      applySnapshot(updated);
      stamp();
    } catch (error) {
      wirelessAdbError = typeof error === "string" ? error : "无线 ADB 操作未完成，请刷新状态。";
    } finally {
      switching = false;
    }
  }

  async function editInput({ command, args }: GestureChange | DialChange | FaceChange) {
    const setup = command === "configure_headset" || command === "rebind_headset";
    const dial = command === "set_dial" || command === "headset_control" ||
      command === "set_home_capture" || setup;
    const ready = setup ? core?.headset_setup
      : command === "set_home_capture" ? core?.capture
      : command === "set_face" ? core?.face
      : dial ? core?.dial : core?.gestures;
    if (saving || switching || !ready) return false;
    switching = true;
    ++ticket;
    loading = false;
    if (command === "set_face") faceError = "";
    else if (dial) dialError = "";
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
      if (command === "set_face") faceError = typeof error === "string" ? error : "面部追踪设置未更新，请刷新状态。";
      else if (dial) dialError = typeof error === "string" ? error : "头显按键设置未更新，请刷新状态。";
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

  async function experiment(command: string, args: Record<string, unknown>) {
    if (saving || switching || videoDraft) throw "上一个设置仍在处理中。";
    saving = true;
    ++ticket;
    loading = false;
    try {
      applySnapshot(await invoke<Snapshot>(command, args));
      stamp();
    } finally {
      saving = false;
    }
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

  // Poll rapidly only while the active page needs live input or ADB progress.
  $effect(() => {
    const input = page === "input" && (core?.phase === "streaming" || core?.headset_setup?.busy);
    if (!input && !(page === "settings" && wirelessAdb?.busy)) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void refresh();
    }, 300);
    return () => window.clearInterval(timer);
  });

  $effect(() => {
    if (page !== "video" || !core?.lab || core.phase !== "streaming") return;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") void refresh();
    }, 1000);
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

{#snippet settingsHeader(id: string, title: string)}
  <div class="section-title">
    <h1 {id}>{title}</h1>
    <button class={core ? "read-status" : "link"}
      aria-label={core ? (page === "audio" ? "重新检测" : "刷新状态") : "重新连接"}
      title={core ? "重新读取串流状态、设置和音频设备" : "重新连接本机核心"}
      disabled={loading || saving || switching} onclick={() => refresh(true)}>
      <span class={{ spin: loading }}><RefreshCw size={16} /></span>
      {#if !core}重新连接{/if}
    </button>
  </div>
{/snippet}

<main>
  {#if page === "overview"}
    <SessionCard {core} {canStart} {loading} busy={saving || switching}
      {failed} {streamError} {exitReminder} {toggleStream} refresh={() => refresh(true)} />
    {#if alignmentAlert}
      <div class="notice alignment-alert" role="alert" title={alignmentAlert.detail}>
        <CircleAlert size={17}/>{alignmentAlert.text}
        <button id="overview-anchors-link" class="link" onclick={() => showSection("anchors")}>查看锚点 <ArrowRight size={15}/></button>
      </div>
    {/if}
    {#if armAlert && headset?.armHint}
      <div class="notice arm-alert" role="alert" title={armAlert}>
        <CircleAlert size={17}/>{headset.armHint}
        <button id="overview-arms-link" class="link" onclick={() => showSection("passthrough")}>查看透视设置 <ArrowRight size={15}/></button>
      </div>
    {/if}
    {#if core}
      <Overview {core} {headset} {steamVr} {navigate} />
    {/if}
  {:else if page === "video"}
    <section class="settings picture" aria-labelledby="video-title">
      {@render settingsHeader("video-title", "画面设置")}
      {#if core}
        {#if core.lab}
          <Lab {core} settings={core.lab} {experiment} busy={saving || switching || videoDraft !== null} />
        {/if}
        <div inert={core.benchmark?.running} class="lab-video">
        <VideoSettings
          video={videoDraft ?? core.video} {core}
          {videoError} edit={editVideo} commit={commitVideo}
        />
        </div>
      {:else}
        <div class="notice" role="status"><CircleAlert size={17}/>{failed || "正在读取画面设置。"}</div>
      {/if}
    </section>
  {:else if page === "input"}
    <section class="settings input" aria-labelledby="input-title">
      {@render settingsHeader("input-title", "输入设置")}
      {#if core}
        <InputSettings {core} error={gestureError} {dialError} {faceError} busy={saving || switching} edit={editInput}
          {showSection}
          fusionError={settingErrors.index_fusion} setFusion={preset => saveSetting("index_fusion", preset)} />
      {:else}
        <div class="notice" role="status"><CircleAlert size={17}/>{failed || "正在读取输入设置。"}</div>
      {/if}
    </section>
  {:else if page === "environment"}
    <section class="settings environment" aria-labelledby="environment-title">
      {@render settingsHeader("environment-title", "环境设置")}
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
    <section class="settings general" aria-labelledby="settings-title">
      {@render settingsHeader("settings-title", "通用设置")}
      {#if !core}
        <div class="notice" role="status"><CircleAlert size={17}/>{failed || "正在读取设置。"}</div>
      {:else}
        <div class="settings-card">
          <div class="option">
            <span class="tile"><Box size={18}/></span>
            <div>
              <div class="title-line">
                <h2 id="steamvr-label">使用私有 SteamVR 实例</h2>
                <Help label="私有 SteamVR 实例"
                  text="默认沿用你的 SteamVR 设置、输入绑定和其他驱动，跳过 PICO Connect 驱动。私有实例使用独立设置，外部驱动只加载 PSVRP。更改在下次启动 SteamVR 时生效，不会中断串流。" />
              </div>
              <p id="steamvr-note" role="status">
                {#if steamVr.active === null}
                  下次启动将使用{steamVr.saved ? "私有实例" : "个人环境"}{#if exitReminder} · {exitReminder}{/if}
                {:else}
                  本次使用{steamVr.active ? "私有实例" : "个人环境"}
                  {#if steamVr.pending} · 下次切换到{steamVr.saved ? "私有实例" : "个人环境"}{/if}
                {/if}
              </p>
            </div>
            <button class="switch" role="switch" aria-labelledby="steamvr-label"
              aria-describedby="steamvr-note" aria-checked={steamVr.saved}
              disabled={saving || switching} onclick={() => saveSetting("private_steamvr")}></button>
          </div>
          {#if settingErrors.private_steamvr}
            <div class="notice" role="alert"><CircleAlert size={17}/>{settingErrors.private_steamvr}</div>
          {:else if steamVr.pending}
            <div class="notice" role="status">
              <CircleAlert size={16}/>下次启动 SteamVR 时生效
              <Help label="切换环境" text="要立即切换，请退出游戏，在概览页停止串流，再开启服务并重新连接头显。" />
            </div>
          {/if}
        </div>
        <div class="settings-card">
          <div class="option">
            <span class="tile"><Share2 size={18}/></span>
            <div>
              <div class="title-line">
                <h2 id="sharing-label">共享输入数据</h2>
                <Help label="共享输入数据"
                  text="串流时，同一 Windows 登录会话的应用可通过共享内存读取头部位姿、瞳距和经头显授权的视线方向、双手关节与捏合强度。更改立即生效，关闭不影响 SteamVR 手追、眼动或串流。" />
              </div>
              <p id="sharing-note">允许本机应用读取头部、手部和已授权的眼动数据</p>
            </div>
            <button class="switch" role="switch" aria-labelledby="sharing-label"
              aria-describedby="sharing-note" aria-checked={core.share_inputs}
              disabled={saving || switching} onclick={() => saveSetting("share_inputs")}></button>
          </div>
          {#if settingErrors.share_inputs || core.sharing_error}
            <div class="notice" role="alert"><CircleAlert size={17}/>{settingErrors.share_inputs || core.sharing_error}</div>
          {/if}
        </div>
        {#if wirelessAdb}
          <div class="settings-card">
            <div class="option">
              <span class="tile"><Wifi size={18}/></span>
              <div>
                <div class="title-line">
                  <h2 id="wireless-adb-label">自动开启无线 ADB</h2>
                  <Help label="自动开启无线 ADB"
                    text="开启后，核心运行期间会自动检测通过 USB 连接并已授权调试的头显。首次开启无线 ADB 会短暂重启头显调试服务。调试流量未加密，请仅在可信局域网内使用。关闭开关只停止自动开启，头显已开启的调试端口仍会保留。" />
                </div>
                <p id="wireless-adb-note" role="status">
                  {wirelessAdb.message || (wirelessAdb.busy ? "正在检查头显连接…" : "用 USB 连接头显并允许调试，仅限可信局域网")}
                </p>
              </div>
              {#if !wirelessAdb.automatic}
                <button class="secondary adb-once" aria-describedby="wireless-adb-note"
                  disabled={saving || switching || wirelessAdb.busy}
                  onclick={() => updateWirelessAdb("once")}>开启无线 ADB</button>
              {/if}
              <button class="switch" role="switch" aria-labelledby="wireless-adb-label"
                aria-describedby="wireless-adb-note" aria-checked={wirelessAdb.automatic}
                disabled={saving || switching || (wirelessAdb.busy && !wirelessAdb.automatic)}
                onclick={() => updateWirelessAdb("toggle")}></button>
            </div>
            {#if wirelessAdbError || wirelessAdb.error}
              <div class="notice" role="alert"><CircleAlert size={17}/>{wirelessAdbError || wirelessAdb.error}</div>
            {/if}
          </div>
        {/if}
      {/if}
      <div class="settings-card">
        <div class="option">
          <span class="tile"><Server size={18}/></span>
          <div>
            <div class="title-line">
              <h2 id="independent-label">核心独立运行</h2>
              <Help label="核心独立运行"
                text="切换立即生效，不会中断串流。关闭窗口只会将面板收至托盘。开启后，选择「仅退出控制面板」或面板意外退出时，核心继续运行，重开面板会自动接回。「退出 PSVRP」始终关闭面板和核心。" />
            </div>
            <p id="independent-note" role="status">
              {#if independentBusy}{independent === null ? "正在读取设置…" : "正在应用…"}
              {:else if independent === null}暂时无法确认运行方式
              {:else if independent}面板退出后核心继续运行
              {:else}核心随面板一起退出
              {/if}
            </p>
          </div>
          <button class="switch" role="switch" aria-labelledby="independent-label"
            aria-describedby="independent-note" aria-checked={independent ?? false}
            disabled={!core || independent === null || independentBusy || saving || switching}
            onclick={() => updateCoreMode(!independent)}></button>
        </div>
        {#if independentError}
          <div class="notice" role="alert"><CircleAlert size={17}/><span>{independentError}</span>
            {#if independent === null}<button class="link" onclick={() => updateCoreMode()}>重新读取</button>{/if}
          </div>
        {/if}
      </div>
    </section>
  {:else}
    <section class="settings audio" aria-labelledby="audio-title">
      {@render settingsHeader("audio-title", "音频设置")}
      {#if !core && failed}
        <div class="notice" role="status"><CircleAlert size={17} />{failed}</div>
      {:else if core?.audio_error}
        <div class="notice" role="alert"><CircleAlert size={17} />{core.audio_error}</div>
      {/if}
      <AudioSettings {core} {audio} busy={saving || switching}
        edit={(patch) => { clearMessage(); audio = { ...audio, ...patch }; }}
      />

      <div class="actions">
        <div class={["feedback", { success: saved, error: message && !saved }]} role="status">
          {#if message}
            {#if saved}<Check size={16}/>{:else}<CircleAlert size={16}/>{/if}
            {message}
          {:else if core}
            {#if (core.downlink && !audio.downlink) || (core.uplink && !audio.uplink)}
              关闭立即生效，另一方向可能短暂中断
            {:else}
              保存后，下次连接生效
            {/if}
            <Help label="音频生效时间" text="保存后，关闭的方向立即停止，另一方向可能短暂中断。更换设备、处理模式或开启传输会在头显下次连接时生效。" />
          {/if}
        </div>
        <button class="secondary" disabled={!dirty || saving || switching} onclick={reset}>还原</button>
        <button class="primary" disabled={!canApply(core, audio) || saving || switching} onclick={save}>
          {saving ? "保存中…" : "保存设置"}
        </button>
      </div>
    </section>
  {/if}

  <footer>
    {#if lastCheck}上次检测 {lastCheck} · {/if}v{version}
  </footer>
</main>
