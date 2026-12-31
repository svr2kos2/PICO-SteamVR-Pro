<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { msg, diagnostic, locale, preference, storageKey } from "./i18n.ts";
  import { onMount, tick } from "svelte";
  import { invoke, isTauri } from "@tauri-apps/api/core";
  import {
    ArrowLeft, ArrowRight, Box, CircleAlert, Check, LayoutDashboard,
    Hand, Monitor, RefreshCw, Scan, Server, Settings, Share2, SlidersHorizontal, Wifi,
  } from "@lucide/svelte";
  import {
    alignmentPhase, applyingVideo, canApply, changed, headsetReport, preferences, projectionStatus, steamVrExitReminder, steamVrMode,
    validVideo, videoChanged, type AlignmentChange, type Audio, type DialChange, type FaceChange, type GestureChange, type HeadsetChange, type Lab as LabSettings, type Snapshot, type Video,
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
  // The message tables are initialized at module load. Only a deliberate
  // language change hands navigation state to the next WebView document.
  const resumeKey = "psvrp.resumeNavigation";
  type Visit = { page: Page; top: number; focus: string };
  const resume: { page: Page; top: number; trail: Visit[] } | null =
    JSON.parse(sessionStorage.getItem(resumeKey) ?? "null");
  sessionStorage.removeItem(resumeKey);
  let page = $state<Page>(resume?.page ?? "overview");
  const trail = $state<Visit[]>(resume?.trail ?? []);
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
      const text = alignmentPhase(state) === "active" ? msg("sync_failed_alignment_active") : msg("alignment_unavailable");
      return { text, detail: state.message };
    }
    if (state.cached) return null;
    const warning = state.anchors.find(a => a.visible && a.warning)?.warning ||
      (state.phase === "conflict" ? msg("anchor_conflict_check_room_and_station_positions") : "");
    if (!warning) return null;
    const text = state.phase === "conflict" ? msg("anchor_conflict") : msg("check_anchors_and_stations");
    return { text: state.applied ? text + msg("alignment_active") : text, detail: warning };
  });
  let gestureError = $state("");
  let dialError = $state("");
  let faceError = $state("");
  let passthroughError = $state("");
  const headset = $derived(core ? headsetReport(core) : null);
  const armAlert = $derived(headset?.armAlert);
  let canStart = $derived(core?.phase === "idle" || core?.phase === "error");
  let failed = $state("");
  const offlineNotice = $derived(failed && (locale === "zh" && failed.length <= 40 ? failed : msg("retry_core")));
  let restartError = "";
  let message = $state("");
  let saved = $state(false);
  let ticket = 0;
  let dirty = $derived(!!core && changed(core, audio));
  const version = __APP_VERSION__;
  const sections = $derived.by(() => {
    if (!core) return [];
    const links: [string, string][] = [];
    if (page === "input") {
      if (core.fusion_preset !== undefined || core.index_fusion !== undefined) links.push(["fusion-label", msg("controller_fusion")]);
      if (core.face) links.push(["face-label", msg("face_tracking")]);
      if (core.dial && core.capture) links.push(["dial-label", msg("headset_buttons")]);
      links.push(["gestures-label", msg("gesture_modules")]);
    } else if (page === "environment") {
      if (core.passthrough && headset) links.push(["passthrough-title", msg("passthrough")]);
      if (core.alignment) {
        links.push(["alignment-label", msg("spatial_alignment")]);
        if (steamVrRunning) links.push(["stations-label", msg("base_stations")]);
        links.push(["anchors-title", msg("spatial_anchors")]);
      }
    }
    return links;
  });

  function jump(select: HTMLSelectElement) {
    const heading = document.getElementById(select.value);
    select.selectedIndex = 0;
    if (!heading) return;
    heading.tabIndex = -1;
    heading.focus({ preventScroll: true });
    heading.scrollIntoView({ block: "start" });
  }

  function switchLanguage(value: string) {
    if (value) localStorage.setItem(storageKey, value);
    else localStorage.removeItem(storageKey);
    sessionStorage.setItem(resumeKey, JSON.stringify({ page, top: window.scrollY, trail }));
    location.reload();
  }

  onMount(() => {
    if (isTauri()) void invoke("tray_language", { language: locale, automatic: !preference }).catch(console.warn);
  });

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
    lastCheck = new Date().toLocaleTimeString(locale, { hour12: false });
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
      if (!isTauri()) throw msg("use_the_desktop_panel_to_connect_to");
      const value = await invoke<Snapshot>(reconnect ? "restart_core" : "status");
      if (ticket === mine) applySnapshot(value);
    } catch (error) {
      if (ticket === mine) {
        core = null;
        const reason = typeof error === "string" ? error : error instanceof Error ? error.message : "";
        // A generic pipe error on a later poll must not hide the launch failure.
        if (reconnect) restartError = reason || msg("cannot_start_core");
        failed = restartError || reason || msg("stream_status_unavailable");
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
      streamError = typeof error === "string" ? error : msg("action_incomplete_refresh_status");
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
      if (!isTauri()) throw msg("set_core_mode_in_the_desktop_panel");
      const confirmed = writing
        ? await invoke<boolean>("set_core_independent", { enabled })
        : await invoke<boolean>("core_independent");
      if (typeof confirmed !== "boolean") throw msg("core_mode_missing_retry");
      independent = confirmed;
      if (writing && confirmed !== enabled) independentError = msg("mode_unchanged_retry");
    } catch (error) {
      independentError = diagnostic(error, writing ? msg("cannot_save_core_mode_retry") : msg("cannot_read_core_mode"));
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
      settingErrors[key] = diagnostic(error, msg("settings_unconfirmed_refresh"));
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
      wirelessAdbError = diagnostic(error, msg("adb_incomplete_refresh"));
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
      const updated = await invoke<Snapshot | null>(command, command === "import_gesture" ? { language: locale } : args);
      if (updated) {
        applySnapshot(updated);
        stamp();
      }
      return !!updated;
    } catch (error) {
      if (command === "set_face") faceError = diagnostic(error, msg("face_settings_unchanged_refresh"));
      else if (dial) dialError = diagnostic(error, msg("button_settings_unchanged_refresh"));
      else gestureError = diagnostic(error, msg("gestures_unchanged_refresh"));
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
      passthroughError = diagnostic(error, msg("headset_settings_unconfirmed_refresh"));
    } finally {
      switching = false;
    }
  }

  async function readDetails(target: string) {
    // A one-off details response may arrive after a newer status poll. Only
    // the open dialog consumes it, never replace the main snapshot with it.
    const snapshot = await invoke<Snapshot>("alignment_details", { target });
    const details = snapshot.alignment?.details;
    if (!details || details.target !== target) throw msg("anchors_changed_refresh_and_retry");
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
      alignmentError = diagnostic(error, msg("alignment_incomplete_refresh"));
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

  async function setLab(settings: LabSettings) {
    if (saving || switching || videoDraft) throw msg("previous_change_pending");
    saving = true;
    ++ticket;
    loading = false;
    try {
      applySnapshot(await invoke<Snapshot>("set_lab", { settings }));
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
        videoError = diagnostic(error, msg("cannot_save_video_settings_retry"));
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
      message = msg("audio_settings_saved");
      saved = true;
    } catch (error) {
      message = diagnostic(error, msg("save_failed_retry"));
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
    void refresh().then(async () => {
      if (!resume) return;
      await tick();
      if (page === resume.page) {
        window.scrollTo(0, resume.top);
        document.querySelector<HTMLSelectElement>(".language")?.focus({ preventScroll: true });
      }
    });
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
      <button class="back" aria-label={msg("back")} title={msg("back")} disabled={!trail.length} onclick={goBack}>
        <ArrowLeft size={18} /><span>{msg("back")}</span>
      </button>
      <img src={mark} alt="" width="35" height="35" />
      PICO SteamVR Pro
    </div>
    <nav aria-label={msg("control_panel")}>
      <button aria-current={page === "overview" ? "page" : undefined} onclick={() => navigate("overview")}>
        <LayoutDashboard size={17} />{msg("overview")}
      </button>
      <button aria-current={page === "video" ? "page" : undefined} onclick={() => navigate("video")}>
        <Monitor size={17} />{msg("video")}
        {#if videoError || core?.stream?.video_error}<span class="pending" aria-label={msg("video_settings_error")}></span>{/if}
      </button>
      <button aria-current={page === "audio" ? "page" : undefined} onclick={() => navigate("audio")}>
        <SlidersHorizontal size={17} />{msg("audio")}
        {#if dirty}<span class="pending" aria-label={msg("unsaved_audio_settings")}></span>{/if}
      </button>
      <button aria-current={page === "input" ? "page" : undefined} onclick={() => navigate("input")}>
        <Hand size={17} />{msg("input")}
      </button>
      <button aria-current={page === "environment" ? "page" : undefined} onclick={() => navigate("environment")}>
        <Scan size={17} />{msg("environment")}
        {#if alignmentAlert || armAlert}<span class="pending warning" aria-label={alignmentAlert ? msg("alignment_warning") : msg("arm_passthrough_warning")}></span>{/if}
      </button>
      <button aria-current={page === "settings" ? "page" : undefined} onclick={() => navigate("settings")}>
        <Settings size={17} />{msg("settings")}
      </button>
    </nav>
    <select class="language" aria-label={msg("language")} value={preference}
      disabled={dirty || saving || switching || independentBusy || !!videoDraft || (!core && loading && !!failed)} onchange={e => switchLanguage(e.currentTarget.value)}>
      <option value="">{msg("system_language")}</option>
      <option value="zh">简体中文</option>
      <option value="en">English</option>
      <option value="ja">日本語</option>
      <option value="ko">한국어</option>
    </select>
    <div class={["connection", { online: !!core }]} role="status">
      <span class="dot"></span>
      {core ? msg("core_online") : lastCheck ? msg("core_offline") : msg("checking")}
    </div>
  </div>
</header>

{#snippet settingsHeader(id: string, title: string)}
  <div class="section-title">
    <h1 {id}>{title}</h1>
    {#if sections.length > 1}
      <select class="jump" aria-label={msg("jump")} onchange={event => jump(event.currentTarget)}>
        <option value="">{msg("jump")}</option>
        {#each sections as [target, name]}<option value={target} label={name}></option>{/each}
      </select>
    {/if}
    <button class={core ? "read-status" : "link"}
      aria-label={core ? (page === "audio" ? msg("check_again") : msg("refresh_status")) : msg("reconnect")}
      title={core ? msg("reload_session_settings_and_audio_devices") : msg("reconnect_to_local_core")}
      disabled={loading || saving || switching} onclick={() => refresh(true)}>
      <span class={{ spin: loading }}><RefreshCw size={16} /></span>
      {#if !core}{msg("reconnect")}{/if}
    </button>
  </div>
{/snippet}

<main>
  {#if page === "overview"}
    <SessionCard {core} {canStart} {loading} busy={saving || switching}
      {failed} {streamError} {exitReminder} {toggleStream} refresh={() => refresh(true)} />
    {#if alignmentAlert}
      <div class="notice alignment-alert" role="alert" title={locale === "zh" ? alignmentAlert.detail : undefined}>
        <CircleAlert size={17}/>{alignmentAlert.text}
        <button id="overview-anchors-link" class="link" onclick={() => showSection("anchors")}>{msg("view_anchors")} <ArrowRight size={15}/></button>
      </div>
    {/if}
    {#if armAlert && headset?.armHint}
      <div class="notice arm-alert" role="alert" title={locale === "zh" ? armAlert : undefined}>
        <CircleAlert size={17}/>{headset.armHint}
        <button id="overview-arms-link" class="link" onclick={() => showSection("passthrough")}>{msg("passthrough_settings")} <ArrowRight size={15}/></button>
      </div>
    {/if}
    {#if core}
      <Overview {core} {headset} {steamVr} {navigate} />
    {/if}
  {:else if page === "video"}
    <section class="settings picture" aria-labelledby="video-title">
      {@render settingsHeader("video-title", msg("video_settings"))}
      {#if core}
        {#if core.lab}
          <Lab {core} settings={core.lab} {setLab} busy={saving || switching || videoDraft !== null} />
        {/if}
        <VideoSettings
          video={videoDraft ?? core.video} {core}
          {videoError} edit={editVideo} commit={commitVideo}
        />
      {:else}
        <div class="notice" role="status"><CircleAlert size={17}/>{offlineNotice || msg("loading_video_settings")}</div>
      {/if}
    </section>
  {:else if page === "input"}
    <section class="settings input" aria-labelledby="input-title">
      {@render settingsHeader("input-title", msg("input_settings"))}
      {#if core}
        <InputSettings {core} error={gestureError} {dialError} {faceError} busy={saving || switching} edit={editInput}
          {showSection}
          fusionError={settingErrors.index_fusion} setFusion={preset => saveSetting("index_fusion", preset)} />
      {:else}
        <div class="notice" role="status"><CircleAlert size={17}/>{offlineNotice || msg("loading_input_settings")}</div>
      {/if}
    </section>
  {:else if page === "environment"}
    <section class="settings environment" aria-labelledby="environment-title">
      {@render settingsHeader("environment-title", msg("environment_settings"))}
      {#if core?.passthrough && headset}
        <PassthroughSettings settings={core.passthrough} {headset} projection={projectionStatus(core)}
          streaming={core.phase === "streaming"}
          busy={saving || switching} error={passthroughError} edit={editHeadset}/>
      {/if}
      {#if !core}
        <div class="notice" role="status"><CircleAlert size={17}/>{offlineNotice || msg("loading_environment")}</div>
      {:else if core.alignment}
        <AlignmentSettings alignment={core.alignment} session={core.phase} {steamVrRunning} privateMode={steamVr.active ?? steamVr.saved}
          busy={saving || switching} error={alignmentError} edit={editAlignment} {readDetails}/>
      {:else}
        <div class="notice" role="status"><CircleAlert size={17}/>{msg("update_the_desktop_app_for_spatial_alignment")}</div>
      {/if}
    </section>
  {:else if page === "settings"}
    <section class="settings general" aria-labelledby="settings-title">
      {@render settingsHeader("settings-title", msg("general_settings"))}
      {#if !core}
        <div class="notice" role="status"><CircleAlert size={17}/>{offlineNotice || msg("loading_settings")}</div>
      {:else}
        <div class="settings-card">
          <div class="option">
            <span class="tile"><Box size={18}/></span>
            <div>
              <div class="title-line">
                <h2 id="steamvr-label">{msg("use_a_private_steamvr_instance")}</h2>
                <Help label={msg("private_steamvr")}
                  text={msg("personal_mode_keeps_settings_bindings_and_drivers")} />
              </div>
              <p id="steamvr-note" role="status">
                {#if steamVr.active === null}
                  {msg("next_mode", steamVr.saved ? msg("private") : msg("personal"))}{#if exitReminder} · {exitReminder}{/if}
                {:else}
                  {msg("current_mode", steamVr.active ? msg("private") : msg("personal"))}
                  {#if steamVr.pending} {msg("pending_mode", steamVr.saved ? msg("private") : msg("personal"))}{/if}
                {/if}
              </p>
            </div>
            <button class="switch" role="switch" aria-labelledby="steamvr-label"
              aria-describedby="steamvr-note" aria-checked={steamVr.saved}
              disabled={saving || switching} onclick={() => saveSetting("private_steamvr")}></button>
          </div>
          {#if settingErrors.private_steamvr}
            <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={settingErrors.private_steamvr} action={msg("settings_unconfirmed_refresh")}/></div>
          {:else if steamVr.pending}
            <div class="notice" role="status">
              <CircleAlert size={16}/>{msg("applies_next_steamvr_launch")}
              <Help label={msg("switch_environment")} text={msg("quit_the_game_stop_streaming_in_overview")} />
            </div>
          {/if}
        </div>
        <div class="settings-card">
          <div class="option">
            <span class="tile"><Share2 size={18}/></span>
            <div>
              <div class="title-line">
                <h2 id="sharing-label">{msg("share_input_data")}</h2>
                <Help label={msg("share_input_data")}
                  text={msg("during_streaming_apps_in_this_windows_session")} />
              </div>
              <p id="sharing-note">{msg("allow_local_apps_to_read_head_hand")}</p>
            </div>
            <button class="switch" role="switch" aria-labelledby="sharing-label"
              aria-describedby="sharing-note" aria-checked={core.share_inputs}
              disabled={saving || switching} onclick={() => saveSetting("share_inputs")}></button>
          </div>
          {#if settingErrors.share_inputs || core.sharing_error}
            <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={settingErrors.share_inputs || core.sharing_error} action={msg("settings_unconfirmed_refresh")}/></div>
          {/if}
        </div>
        {#if wirelessAdb}
          <div class="settings-card">
            <div class="option">
              <span class="tile"><Wifi size={18}/></span>
              <div>
                <div class="title-line">
                  <h2 id="wireless-adb-label">{msg("auto_enable_wireless_adb")}</h2>
                  <Help label={msg("auto_enable_wireless_adb")}
                    text={msg("detect_authorized_usb_headsets_while_the_core")} />
                </div>
                <p id="wireless-adb-note" role="status">
                  <Diagnostic raw={wirelessAdb.message} action={wirelessAdb.busy ? msg("checking_headset") :
                    wirelessAdb.message ? msg("adb_verify") : msg("connect_via_usb_and_allow_debugging_on")}/>
                </p>
              </div>
              {#if !wirelessAdb.automatic}
                <button class="secondary adb-once" aria-describedby="wireless-adb-note"
                  disabled={saving || switching || wirelessAdb.busy}
                  onclick={() => updateWirelessAdb("once")}>{msg("enable_wireless_adb")}</button>
              {/if}
              <button class="switch" role="switch" aria-labelledby="wireless-adb-label"
                aria-describedby="wireless-adb-note" aria-checked={wirelessAdb.automatic}
                disabled={saving || switching || (wirelessAdb.busy && !wirelessAdb.automatic)}
                onclick={() => updateWirelessAdb("toggle")}></button>
            </div>
            {#if wirelessAdbError || wirelessAdb.error}
              <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={wirelessAdbError || wirelessAdb.error} action={msg("adb_incomplete_refresh")}/></div>
            {/if}
          </div>
        {/if}
      {/if}
      <div class="settings-card">
        <div class="option">
          <span class="tile"><Server size={18}/></span>
          <div>
            <div class="title-line">
              <h2 id="independent-label">{msg("standalone_core")}</h2>
              <Help label={msg("standalone_core")}
                text={msg("applies_immediately_closing_the_window_keeps_the")} />
            </div>
            <p id="independent-note" role="status">
              {#if independentBusy}{independent === null ? msg("reading_settings") : msg("applying")}
              {:else if independent === null}{msg("core_mode_unknown")}
              {:else if independent}{msg("core_stays_running_after_panel_exits")}
              {:else}{msg("core_exits_with_panel")}
              {/if}
            </p>
          </div>
          <button class="switch" role="switch" aria-labelledby="independent-label"
            aria-describedby="independent-note" aria-checked={independent ?? false}
            disabled={!core || independent === null || independentBusy || saving || switching}
            onclick={() => updateCoreMode(!independent)}></button>
        </div>
        {#if independentError}
          <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={independentError} action={independent === null ? msg("cannot_read_core_mode") : msg("cannot_save_core_mode_retry")}/>
            {#if independent === null}<button class="link" onclick={() => updateCoreMode()}>{msg("reload")}</button>{/if}
          </div>
        {/if}
      </div>
    </section>
  {:else}
    <section class="settings audio" aria-labelledby="audio-title">
      {@render settingsHeader("audio-title", msg("audio_settings"))}
      {#if !core && failed}
        <div class="notice" role="status"><CircleAlert size={17} />{offlineNotice}</div>
      {:else if core?.audio_error}
        <div class="notice" role="alert"><CircleAlert size={17} /><Diagnostic raw={core.audio_error} action={msg("check_device_connection")}/></div>
      {/if}
      <AudioSettings {core} {audio} busy={saving || switching}
        edit={(patch) => { clearMessage(); audio = { ...audio, ...patch }; }}
      />

      <div class="actions">
        <div class={["feedback", { success: saved, error: message && !saved }]} role="status">
          {#if message}
            {#if saved}<Check size={16}/>{:else}<CircleAlert size={16}/>{/if}
            {#if saved}{message}{:else}<Diagnostic raw={message} action={msg("save_failed_retry")}/>{/if}
          {:else if core}
            {#if (core.downlink && !audio.downlink) || (core.uplink && !audio.uplink)}
              {msg("stops_immediately_other_direction_may_pause")}
            {:else}
              {msg("applies_on_next_connection_after_saving")}
            {/if}
            <Help label={msg("when_audio_changes_apply")} text={msg("disabling_stops_that_direction_immediately_and_may")} />
          {/if}
        </div>
        <button class="secondary" disabled={!dirty || saving || switching} onclick={reset}>{msg("revert")}</button>
        <button class="primary" disabled={!canApply(core, audio) || saving || switching} onclick={save}>
          {saving ? msg("saving") : msg("save_settings")}
        </button>
      </div>
    </section>
  {/if}

  <footer>
    {#if lastCheck}{msg("last_check")} {lastCheck} · {/if}v{version}
  </footer>
</main>
