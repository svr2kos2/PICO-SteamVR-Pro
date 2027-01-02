<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { msg, locale, preference, setLanguage, diagnostic } from "./i18n.ts";
  import { dashboard, installDashboard, panelVisible } from "./dashboard";
  import { onMount, tick, untrack } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
  import {
    ArrowLeft, ArrowRight, Box, CircleAlert, Check, LayoutDashboard,
    Hand, Languages, Minus, Monitor, Network, Scan, Server, Settings, Share2, SlidersHorizontal, SunMoon, Wifi, X,
  } from "@lucide/svelte";
  import {
    alignmentPhase, applyingVideo, canApply, changed, headsetReport, preferences, projectionStatus, steamVrExitReminder, steamVrMode,
    validVideo, videoChanged, type AlignmentChange, type Audio, type DialChange, type FaceChange, type GestureChange, type HeadsetChange, type Lab as LabSettings, type Snapshot, type Video,
  } from "./model";
  import AlignmentSettings from "./AlignmentSettings.svelte";
  import AudioSettings from "./AudioSettings.svelte";
  import Help from "./Help.svelte";
  import { installTooltips } from "./tooltips";
  import InputSettings from "./InputSettings.svelte";
  import Overview from "./Overview.svelte";
  import { appendSample, sample, type Sample } from "./streamMetrics";
  import SessionCard from "./SessionCard.svelte";
  import PassthroughSettings from "./PassthroughSettings.svelte";
  import Lab from "./Lab.svelte";
  import VideoSettings from "./VideoSettings.svelte";
  import mark from "../app-icon.svg";

  type Page = "overview" | "audio" | "video" | "input" | "environment" | "settings";
  type Section = "passthrough" | "anchors";
  let page = $state<Page>("overview");
  let content: HTMLElement;
  let origin = $state<{ page: Page; top: number; focus: string } | null>(null);
  let core = $state.raw<Snapshot | null>(null);
  let history = $state.raw<Sample[]>([]);
  let audio = $state<Audio>({
    downlink: false, uplink: false, device_id: null, output_id: null, mic_source: "UNPROCESSED",
  });
  type StreamUpdate = Pick<Snapshot, "phase" | "peer"> &
    Pick<NonNullable<Snapshot["stream"]>, "fps" | "encode_us" | "frames" | "dropped" | "telemetry">;
  let visible = $state(panelVisible());
  let subscribed = $state(false);
  let syncRequested = $state(false);
  const watchEnabled = $derived(visible && core !== null);
  let loading = $state(false);
  let saving = $state(false);
  let videoDraft = $state.raw<Video | null>(null);
  let videoError = $state("");
  let videoTimer: number | undefined;
  let switching = $state(false);
  let streamError = $state("");
  const settingCommands = {
    share_inputs: "set_input_sharing", private_steamvr: "set_private_steamvr",
  };
  let settingErrors = $state({ share_inputs: "", private_steamvr: "", fusion_preset: "" });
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
  const network = $derived(core?.network);
  const selected = $derived(network?.selected);
  const offline = $derived(selected && !network?.adapters.some(a => a.id === selected?.id));
  let listenError = $state("");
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
  const savedTheme = localStorage.getItem("psvrp.theme");
  let theme = $state(savedTheme === "light" || savedTheme === "dark" ? savedTheme : "");
  $effect(() => {
    // An empty override lets WebView follow Windows, including changes while open.
    document.documentElement.style.colorScheme = theme;
    if (theme) localStorage.setItem("psvrp.theme", theme);
    else localStorage.removeItem("psvrp.theme");
  });

  let language = $state(preference);
  function updateLanguage() {
    setLanguage(language);
    if (isTauri()) void invoke("tray_language", { language: locale(), automatic: !language }).catch(console.warn);
  }

  onMount(() => {
    updateLanguage();
    function syncPreferences(event: StorageEvent) {
      if (event.key === "psvrp.theme") {
        theme = event.newValue === "light" || event.newValue === "dark" ? event.newValue : "";
      }
      if (event.key === "psvrp.language") {
        language = event.newValue ?? "";
        updateLanguage();
      }
    }
    window.addEventListener("storage", syncPreferences);
    window.addEventListener("languagechange", updateLanguage);
    const cleanup = dashboard ? installDashboard() : undefined;
    return () => {
      cleanup?.();
      window.removeEventListener("storage", syncPreferences);
      window.removeEventListener("languagechange", updateLanguage);
    };
  });

  let available = $state("");
  let updating = $state(false);
  let checking = $state(false);
  let updateMessage = $state<"update_latest" | "update_failed" | "check_failed" | null>(null);
  const updateAllowed = $derived(!!core && ["idle", "listening"].includes(core.phase) &&
    !core.stream?.steamvr_running && !steamVrRunning && !dirty && !switching && !saving);

  async function checkUpdate(manual = false) {
    if (checking || updating || dashboard || !isTauri()) return;
    checking = true;
    updateMessage = null;
    try {
      available = await invoke<string | null>("check_update") ?? "";
      localStorage.setItem("psvrp.update", JSON.stringify({ version, at: Date.now(), available }));
      if (manual && !available) updateMessage = "update_latest";
    } catch {
      if (manual) updateMessage = "check_failed";
    } finally {
      checking = false;
    }
  }

  onMount(() => {
    if (dashboard) return;
    try {
      const last = JSON.parse(localStorage.getItem("psvrp.update") ?? "null");
      const age = Date.now() - last?.at;
      if (last?.version === version && age >= 0 && age < 86400000 && typeof last.available === "string") {
        available = last.available;
        return;
      }
    } catch { /* Discard invalid cache. */ }
    void checkUpdate();
  });

  async function installUpdate() {
    if (!available || !updateAllowed || updating || checking) return;
    updating = true;
    updateMessage = null;
    try {
      await invoke("install_update", { version: available });
    } catch {
      updateMessage = "update_failed";
      updating = false;
    }
  }
  let notice: HTMLDialogElement;
  let topic = $state<"stream" | "passthrough" | null>(null);
  const requested = new Set<string>();

  async function showOnce(key: NonNullable<typeof topic>) {
    if (requested.has(key)) return;
    requested.add(key);
    try {
      if (!await invoke<boolean>("first_notice", { topic: key })) return;
    } catch {
      if (localStorage.getItem("psvrp.seen." + key)) return;
      localStorage.setItem("psvrp.seen." + key, "1");
    }
    topic = key;
    await tick();
    notice?.showModal();
  }

  $effect(() => {
    if (!dashboard && visible && core && ["listening", "connected", "streaming", "reconnecting"].includes(core.phase)) {
      void showOnce("stream");
    }
  });

  function applySnapshot(value: Snapshot, reset = false) {
    // A poll must not overwrite the user's draft while editing.
    const sync = reset || !dirty;
    if (core && changed(core, value) && saved) clearMessage();
    if (core && videoChanged(core.video, value.video)) videoError = "";
    if (core?.network?.selected?.id !== value.network?.selected?.id) listenError = "";
    if (core?.share_inputs !== value.share_inputs) settingErrors.share_inputs = "";
    if (core?.private_steamvr !== value.private_steamvr) settingErrors.private_steamvr = "";
    if (core?.wireless_adb?.automatic !== value.wireless_adb?.automatic) wirelessAdbError = "";
    if (core?.fusion_preset !== value.fusion_preset) settingErrors.fusion_preset = "";
    if (core?.alignment?.phase !== value.alignment?.phase || core?.phase !== value.phase) alignmentError = "";
    if (core?.phase !== value.phase) faceError = dialError = passthroughError = "";
    const newSession = core?.phase !== value.phase || core?.peer !== value.peer;
    if (newSession) history = [];
    if (value.phase === "streaming" && value.stream && (newSession || !subscribed)) {
      history = appendSample(history, sample(value.stream));
    }
    core = value;
    if (sync) audio = preferences(value);
    restartError = "";
    failed = "";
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
      settingErrors = { share_inputs: "", private_steamvr: "", fusion_preset: "" };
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
        history = [];
        const reason = typeof error === "string" ? error : error instanceof Error ? error.message : "";
        // A generic pipe error on a later poll must not hide the launch failure.
        if (reconnect) restartError = diagnostic(reason, msg("cannot_start_core"));
        failed = restartError || diagnostic(reason, msg("stream_status_unavailable"));
        clearMessage();
        window.clearTimeout(videoTimer);
        videoDraft = null;
        videoError = "";
      }
    } finally {
      if (ticket === mine) {
        loading = false;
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
    } catch (error) {
      streamError = diagnostic(error, msg("action_incomplete_refresh_status"));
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

  async function saveInterface(id: string) {
    if (saving || switching || !core?.network) return;
    switching = true;
    ++ticket;
    loading = false;
    listenError = "";
    try {
      applySnapshot(await invoke<Snapshot>("set_listen_interface", { id }));
    } catch (error) {
      listenError = diagnostic(error, msg("retry_setting"));
    } finally {
      switching = false;
    }
  }

  async function saveSetting(...[key, preset]: [keyof typeof settingCommands] | ["fusion_preset", string]) {
    if (saving || switching || !core) return;
    switching = true;
    ++ticket;
    loading = false;
    settingErrors[key] = "";
    try {
      // Keep the last confirmed value until the core has persisted the change.
      const updated = key !== "fusion_preset"
        ? await invoke<Snapshot>(settingCommands[key], { enabled: !core[key] })
        : await invoke<Snapshot>("set_fusion_preset", { preset });
      applySnapshot(updated);
    } catch (error) {
      settingErrors[key] = typeof error === "string" ? error : msg("retry_setting");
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
    } catch (error) {
      wirelessAdbError = typeof error === "string" ? error : msg("retry_adb");
    } finally {
      switching = false;
    }
  }

  async function editInput({ command, args }: GestureChange | DialChange | FaceChange |
    { command: "set_headset_brightness"; args: { percent: number } }) {
    const brightness = command === "set_headset_brightness";
    const setup = command === "configure_headset" || command === "rebind_headset";
    const dial = command === "set_dial" || command === "headset_control" ||
      command === "set_home_capture" || setup;
    const ready = brightness ? headset?.report?.brightness?.adb_connected
      : setup ? core?.headset_setup
      : command === "set_home_capture" ? core?.capture
      : command === "set_face" ? core?.face
      : dial ? core?.dial : core?.gestures;
    if (saving || switching || !ready) return false;
    switching = true;
    ++ticket;
    loading = false;
    if (command === "set_face") faceError = "";
    else if (dial) dialError = "";
    else if (!brightness) gestureError = "";
    try {
      // Cancelling the native file picker leaves the confirmed state intact.
      const updated = await invoke<Snapshot | null>(command, command === "import_gesture" ? { language: locale() } : args);
      if (updated) applySnapshot(updated);
      return !!updated;
    } catch (error) {
      if (command === "set_face") faceError = typeof error === "string" ? error : msg("retry_face");
      else if (dial) dialError = typeof error === "string" ? error : msg("retry_buttons");
      else if (!brightness) gestureError = typeof error === "string" ? error : msg("retry_gestures");
      return false;
    } finally {
      switching = false;
    }
  }

  function selectPage(next: Page) {
    if (next === page) return;
    origin = null;
    page = next;
    content.scrollTop = 0;
  }

  async function showSection(section: Section) {
    origin = page === "input"
      ? { page, top: content.scrollTop, focus: document.activeElement?.id ?? "" }
      : null;
    page = "environment";
    content.scrollTop = 0;
    await tick();
    document.getElementById(section + "-title")?.focus({ preventScroll: true });
    document.getElementById(section + "-settings")?.scrollIntoView({ block: "start" });
  }

  async function goBack() {
    const last = origin;
    if (!last) return;
    origin = null;
    page = last.page;
    await tick();
    content.scrollTop = last.top;
    if (last.focus) document.getElementById(last.focus)?.focus({ preventScroll: true });
  }

  async function editHeadset({ command, args }: HeadsetChange) {
    if (saving || switching || !core?.passthrough) return;
    switching = true;
    ++ticket;
    loading = false;
    passthroughError = "";
    try {
      const enabling = command === "set_passthrough" && args.enabled && !core.passthrough.enabled;
      applySnapshot(await invoke<Snapshot>(command, args));
      if (enabling && core?.passthrough?.enabled) void showOnce("passthrough");
    } catch (error) {
      passthroughError = typeof error === "string" ? error : msg("retry_headset");
    } finally {
      switching = false;
    }
  }

  async function readDetails(target: string) {
    // A one-off details response may arrive after a newer status poll. Only
    // the open dialog consumes it, never replace the main snapshot with it.
    const snapshot = await invoke<Snapshot>("alignment_details", { target });
    const details = snapshot.alignment?.details;
    if (!details || details.target !== target) throw msg("retry_anchors");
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
      return true;
    } catch (error) {
      alignmentError = typeof error === "string" ? error : msg("retry_alignment");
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
      message = msg("audio_settings_saved");
      saved = true;
    } catch (error) {
      message = diagnostic(error, msg("save_failed_retry"));
    } finally {
      saving = false;
    }
  }

  onMount(installTooltips);
  onMount(() => {
    if (visible) void refresh();
    const visibilityChanged = () => {
      visible = panelVisible();
      if (visible) void refresh();
      else history = [];
    };
    document.addEventListener("visibilitychange", visibilityChanged);
    return () => {
      ++ticket;
      window.clearTimeout(videoTimer);
      document.removeEventListener("visibilitychange", visibilityChanged);
    };
  });

  // The core sends phase/peer changes immediately, plus one sample per second.
  // Reconcile changes with a full snapshot so capabilities and controls switch
  // together. A push during a write must not overwrite the user's draft.
  $effect(() => {
    if (!watchEnabled || !isTauri()) return;
    let disposed = false;
    let retry: number | undefined;
    function disconnected() {
      if (disposed) return;
      if (subscribed) syncRequested = true;
      subscribed = false;
      retry = window.setTimeout(connect, 3000);
    }
    function connect() {
      const channel = new Channel<StreamUpdate | null>(update => {
        if (disposed) return;
        if (!update) return disconnected();
        subscribed = true;
        const { phase, peer, ...metrics } = update;
        if (phase !== core?.phase || peer !== core.peer) {
          syncRequested = true;
        } else if (phase === "streaming" && core.stream) {
          const stream = { ...core.stream, ...metrics };
          core = { ...core, stream };
          history = appendSample(history, sample(stream));
        }
      });
      void invoke("watch_stream", { channel }).catch(disconnected);
    }
    // A synchronous first sample must not make this effect track the snapshot.
    untrack(connect);
    return () => {
      disposed = true;
      window.clearTimeout(retry);
      subscribed = false;
      void invoke("unwatch_stream").catch(() => {});
    };
  });

  $effect(() => {
    if (!syncRequested || !visible || loading || saving || switching) return;
    syncRequested = false;
    void refresh();
  });

  // Keep slow-changing settings and device inventories current. Use just one
  // timer, selecting the fastest cadence needed by the visible controls.
  const pollMs = $derived.by(() => {
    if (page === "overview" && core?.phase === "streaming" && core.stream?.headset_input?.brightness) return 1000;
    if (page === "video" && core && applyingVideo(core)) return 250;
    if (page === "input" && (core?.phase === "streaming" || core?.headset_setup?.busy)) return 300;
    if (page === "settings" && wirelessAdb?.busy) return 300;
    if (page === "environment") {
      const stations = core?.alignment && steamVrRunning;
      const headset = core?.headset_setup && (core.phase === "streaming" || core.headset_setup.arm_sync_busy);
      if (stations || headset) return core?.alignment?.manual ? 200 : 750;
    }
    return !subscribed && core?.phase === "streaming" ? 1000 : 3000;
  });
  $effect(() => {
    if (!visible) return;
    const timer = window.setInterval(() => void refresh(), pollMs);
    return () => window.clearInterval(timer);
  });
</script>

<header>
  <div class="bar" data-tauri-drag-region={dashboard ? undefined : "deep"}>
    <div class="back-slot" inert={!origin} aria-hidden={!origin}>
      <button class="back" aria-label={msg("back")} data-tooltip={msg("back_input")} onclick={goBack}>
        <ArrowLeft size={20} />
      </button>
    </div>
    <div class="brand">
      <img src={mark} alt="" draggable="false" width="30" height="30" />
      PICO SteamVR Pro
    </div>
    {#if !dashboard}
      <div class="window-controls">
        <button aria-label={msg("minimize")} data-tooltip={msg("minimize")} onclick={() => getCurrentWindow().minimize()}>
          <Minus size={17} strokeWidth={1.6} />
        </button>
        <button class="close" aria-label={msg("disable")} data-tooltip={msg("close_tray")} onclick={() => getCurrentWindow().close()}>
          <X size={17} strokeWidth={1.6} />
        </button>
      </div>
    {/if}
  </div>
</header>

<nav aria-label={msg("control_panel")}>
  <button aria-current={page === "overview" ? "page" : undefined} onclick={() => selectPage("overview")}>
    <LayoutDashboard size={17} />{msg("overview")}
  </button>
  <button aria-current={page === "video" ? "page" : undefined} onclick={() => selectPage("video")}>
    <Monitor size={17} />{msg("video")}
    {#if videoError || core?.stream?.video_error}<span class="pending" aria-label={msg("video_settings_error")}></span>{/if}
  </button>
  <button aria-current={page === "audio" ? "page" : undefined} onclick={() => selectPage("audio")}>
    <SlidersHorizontal size={17} />{msg("audio")}
    {#if dirty}<span class="pending" aria-label={msg("unsaved_audio_settings")}></span>{/if}
  </button>
  <button aria-current={page === "input" ? "page" : undefined} onclick={() => selectPage("input")}>
    <Hand size={17} />{msg("input")}
  </button>
  <button aria-current={page === "environment" ? "page" : undefined} onclick={() => selectPage("environment")}>
    <Scan size={17} />{msg("environment")}
    {#if alignmentAlert || armAlert}<span class="pending warning" aria-label={alignmentAlert ? msg("alignment_warning") : msg("arm_passthrough_warning")}></span>{/if}
  </button>
  <button aria-current={page === "settings" ? "page" : undefined} onclick={() => selectPage("settings")}>
    <Settings size={17} />{msg("settings")}
    {#if available}<span class="pending" aria-label={msg("update_available", available)}></span>{/if}
  </button>
</nav>

{#snippet offlineNotice(pending: string)}
  <div class="notice" role="status">
    <CircleAlert size={17}/><span>{#if failed}<Diagnostic raw={failed} action={msg("cannot_start_core")}/>{:else}{pending}{/if}</span>
    {#if failed}
      <button class="link" disabled={loading || saving || switching} onclick={() => refresh(true)}>{msg("reconnect")}</button>
    {/if}
  </div>
{/snippet}

<main bind:this={content}>
  {#if page === "overview"}
    <SessionCard {core} {steamVr} {canStart} {loading} busy={saving || switching}
      {failed} {streamError} {exitReminder} {toggleStream} refresh={() => refresh(true)} navigate={selectPage} />
    {#if alignmentAlert && core?.alignment?.applied}
      <div class="notice alignment-alert" role="alert" data-tooltip={locale() === "zh" ? alignmentAlert.detail : msg("review_alignment")}>
        <CircleAlert size={17}/>{alignmentAlert.text}
        <button id="overview-anchors-link" class="link" onclick={() => showSection("anchors")}>{msg("view_anchors")} <ArrowRight size={15}/></button>
      </div>
    {/if}
    {#if armAlert && headset?.armHint}
      <div class="notice arm-alert" role="alert" data-tooltip={locale() === "zh" ? armAlert : headset.armHint}>
        <CircleAlert size={17}/>{headset.armHint}
        <button id="overview-arms-link" class="link" onclick={() => showSection("passthrough")}>{msg("passthrough_settings")} <ArrowRight size={15}/></button>
      </div>
    {/if}
    {#if core?.phase === "streaming"}
      <Overview {core} {headset} {history} {visible} navigate={selectPage} busy={saving || switching}
        setBrightness={percent => editInput({ command: "set_headset_brightness", args: { percent } })} />
    {/if}
  {:else if page === "video"}
    <section class="settings picture" aria-label={msg("video_settings")}>
      {#if core}
        <VideoSettings
          video={videoDraft ?? core.video} {core}
          {videoError} edit={editVideo} commit={commitVideo}
        >
          {#if core.lab}
            <Lab {core} settings={core.lab} {setLab} busy={saving || switching || videoDraft !== null} />
          {/if}
        </VideoSettings>
      {:else}
        {@render offlineNotice(msg("loading_video_settings"))}
      {/if}
    </section>
  {:else if page === "input"}
    <section class="settings input" aria-label={msg("input_settings")}>
      {#if core}
        <InputSettings {core} error={gestureError} {dialError} {faceError} busy={saving || switching} edit={editInput}
          {showSection}
          fusionError={settingErrors.fusion_preset} setFusion={preset => saveSetting("fusion_preset", preset)} />
      {:else}
        {@render offlineNotice(msg("loading_input_settings"))}
      {/if}
    </section>
  {:else if page === "environment"}
    <section class="settings environment" aria-label={msg("environment_settings")}>
      {#if core?.passthrough && headset}
        <PassthroughSettings settings={core.passthrough} {headset} projection={projectionStatus(core)}
          streaming={core.phase === "streaming"}
          busy={saving || switching} error={passthroughError} edit={editHeadset}/>
      {/if}
      {#if !core}
        {@render offlineNotice(msg("loading_environment"))}
      {:else if core.alignment}
        <AlignmentSettings alignment={core.alignment} session={core.phase} {steamVrRunning} privateMode={steamVr.active ?? steamVr.saved}
          busy={saving || switching} error={alignmentError} edit={editAlignment} {readDetails}/>
      {/if}
    </section>
  {:else if page === "settings"}
    <section class="settings general" aria-label={msg("general_settings")}>
      <div class="settings-card appearance">
        <div class="option">
          <span class="tile"><Languages size={18}/></span>
          <label for="language">{msg("language")}</label>
          <select id="language" value={language} onchange={e => { language = e.currentTarget.value; updateLanguage(); }}>
            <option value="">{msg("system")}</option>
            <option value="zh">简体中文</option>
            <option value="en">English</option>
            <option value="ja">日本語</option>
            <option value="ko">한국어</option>
          </select>
        </div>
      </div>
      <div class="settings-card appearance">
        <div class="option">
          <span class="tile"><SunMoon size={18}/></span>
          <label for="theme">{msg("theme")}</label>
          <select id="theme" bind:value={theme}>
            <option value="">{msg("system")}</option>
            <option value="light">{msg("theme_light")}</option>
            <option value="dark">{msg("theme_dark")}</option>
          </select>
        </div>
      </div>
      {#if !core}
        {@render offlineNotice(msg("loading_settings"))}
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
            <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={settingErrors.private_steamvr} action={msg("retry_setting")}/></div>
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
            <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={settingErrors.share_inputs || core.sharing_error} action={msg("retry_setting")}/></div>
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
                  {#if wirelessAdb.message}
                    <Diagnostic raw={wirelessAdb.message} action={msg(wirelessAdb.busy ? "checking_headset" : "adb_verify")}/>
                  {:else}
                    {wirelessAdb.busy ? msg("checking_headset") : msg("connect_via_usb_and_allow_debugging_on")}
                  {/if}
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
              <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={wirelessAdbError || wirelessAdb.error} action={msg("retry_adb")}/></div>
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
          <div class="notice" role="alert"><CircleAlert size={17}/><span><Diagnostic raw={independentError} action={msg("core_mode_unknown")}/></span>
            {#if independent === null}<button class="link" onclick={() => updateCoreMode()}>{msg("reload")}</button>{/if}
          </div>
        {/if}
      </div>
      {#if network}
        <details class="settings-card appearance network">
          <summary>{msg("advanced_settings")}</summary>
          <div class="option">
            <span class="tile"><Network size={18}/></span>
            <label for="listen-interface">{msg("listen_interface")}</label>
            <select id="listen-interface" value={selected?.id ?? ""} disabled={saving || switching}
              aria-describedby="listen-note" onchange={e => {
                const id = e.currentTarget.value;
                e.currentTarget.value = selected?.id ?? "";
                void saveInterface(id);
              }}>
              <option value="">{msg("all_interfaces")}</option>
              {#if selected && offline}
                <option value={selected.id} disabled>{msg("interface_offline", selected.name)}</option>
              {/if}
              {#each network.adapters as adapter (adapter.id)}
                <option value={adapter.id}>{adapter.name} · {adapter.addresses.join(", ")}</option>
              {/each}
            </select>
          </div>
          <p id="listen-note">{msg("listen_note")}</p>
          {#if !canStart && network.active?.id !== selected?.id}
            <p class="pending" role="status">{msg("listen_pending", network.active?.name ?? msg("all_interfaces"))}</p>
          {/if}
          {#if listenError}
            <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={listenError} action={msg("retry_setting")}/></div>
          {/if}
        </details>
      {/if}
      {#if !dashboard}
        <section class="settings-card" aria-labelledby="updates-title">
          <div class="option">
            <div>
              <h2 id="updates-title">{available ? msg("update_available", available) : msg("software_update")}</h2>
              {#if updateMessage}<p role="status">{msg(updateMessage)}</p>{/if}
              {#if available}
                <p>{updateAllowed ? msg("update_effect") : msg("update_wait")}</p>
              {/if}
              <button class="link" onclick={() => invoke("open_release").catch(() => updateMessage = "check_failed")}>{msg("release_page")}</button>
            </div>
            {#if available}
              <button class="primary" disabled={checking || updating || !updateAllowed} onclick={installUpdate}>
                {updating ? msg("updating_now") : msg("update_restart")}
              </button>
            {:else}
              <button class="secondary" disabled={checking} onclick={() => checkUpdate(true)}>
                {checking ? msg("checking_update") : msg("check_update")}
              </button>
            {/if}
          </div>
        </section>
      {/if}
      <p class="panel-version">PICO SteamVR Pro · v{version}</p>
    </section>
  {:else}
    <section class="settings audio" aria-label={msg("audio_settings")}>
      {#if !core}
        {@render offlineNotice(msg("reading_audio"))}
      {:else if core.audio_error}
        <div class="notice" role="alert"><CircleAlert size={17} /><Diagnostic raw={core.audio_error} action={msg("audio_issue")}/></div>
      {/if}
      <AudioSettings {core} {audio} busy={saving || switching}
        edit={(patch) => { clearMessage(); audio = { ...audio, ...patch }; }}
      />

      <div class="actions">
        <div class={["feedback", { success: saved, error: message && !saved }]} role="status">
          {#if message}
            {#if saved}<Check size={16}/>{:else}<CircleAlert size={16}/>{/if}
            {#if saved}{msg("audio_settings_saved")}{:else}<Diagnostic raw={message} action={msg("save_failed_retry")}/>{/if}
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
</main>
{#if topic}
<dialog onclose={() => topic = null} class="first-notice" bind:this={notice} aria-labelledby="notice-title" aria-describedby="notice-body">
  <h2 id="notice-title">{topic === "stream" ? msg("stream_notice_title") : msg("passthrough")}</h2>
  <p id="notice-body">{topic === "stream" ? msg("stream_notice") : msg("passthrough_notice")}</p>
  <form method="dialog"><button class="primary">{msg("understood")}</button></form>
</dialog>
{/if}
<style>
  .first-notice { margin: auto; width: min(410px,90vw); color: inherit; padding: 24px; border: 0; border-radius: 16px; box-shadow: 0 16px 50px #10265030 }
  .first-notice h2 { font-size: 19px }
  .first-notice p { margin: 12px 0 22px; line-height: 1.65 }
  .first-notice form { display: flex; justify-content: end }
</style>
