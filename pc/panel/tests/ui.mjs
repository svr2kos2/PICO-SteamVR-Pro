// Isolated frontend smoke test. Edge is started headless with a disposable
// context. No commands are sent to the real core and no audio is recorded.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { chromium } from "playwright-core";
import { preview } from "vite";

const server = await preview({
  build: { outDir: process.env.PANEL_TEST_OUT_DIR ?? "dist" },
  preview: { host: "127.0.0.1" },
});
let browser;
try {
  browser = await chromium.launch({ channel: "msedge", headless: true });
  const page = await browser.newPage({ locale: "zh-CN", viewport: { width: 1024, height: 680 } });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));

  await page.addInitScript(() => {
    window.isTauri = true;
    window.testState = null;
    window.restartResult = null;
    window.calls = [];
    window.changes = [];
    window.shared = [];
    window.steamVrChanges = [];
    window.independent = false;
    window.independentChanges = [];
    window.wirelessAdbChanges = [];
    window.alignmentChanges = [];
    window.videoChanges = [];
    window.gestureChanges = [];
    window.dialChanges = [];
    window.headsetChanges = [];
    window.windowActions = [];
    window.subscriptions = 0;
    const callbacks = new Map();
    let nextCallback = 0;
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "panel" } },
      transformCallback(callback) {
        callbacks.set(++nextCallback, callback);
        return nextCallback;
      },
      unregisterCallback(id) { callbacks.delete(id); },
      invoke: async (command, args) => {
        if (command === "first_notice") {
          const key = "seen-" + args.topic;
          if (localStorage.getItem(key)) return false;
          localStorage.setItem(key, "1");
          return true;
        }
        if (command === "check_update") return window.latestVersion ?? null;
        if (command === "install_update") { window.installRequested = args.version; throw Error("locked"); }
        if (command === "tray_language") { window.tray = args; return; }
        if (command === "open_steamvr_bindings") {
          if (!window.bindingsRequested) {
            window.bindingsRequested = true;
            throw Error("SteamVR offline");
          }
          return;
        }
        if (command === "watch_inputs") {
          const callback = callbacks.get(args.channel.id);
          let index = 0;
          window.pushInputs = message => callback({ index: index++, message });
          return;
        }
        if (command === "unwatch_inputs") {
          window.pushInputs = null;
          return;
        }
        if (command === "watch_stream") {
          window.subscriptions++;
          const callback = callbacks.get(args.channel.id);
          let index = 0;
          window.pushStream = message => callback({ index: index++, message });
          const { phase, peer } = window.testState;
          window.pushStream({ phase, peer });
          return;
        }
        if (command === "unwatch_stream") {
          window.pushStream = null;
          return;
        }
        if (command.startsWith("plugin:window|")) {
          window.windowActions.push([command, args.label]);
          return;
        }
        window.calls.push(command);
        if (command === "core_independent") {
          if (window.rejectIndependentRead) throw "无法读取独立运行设置。";
          return window.independent;
        }
        if (command === "set_core_independent") {
          window.independentChanges.push(args);
          if (window.rejectIndependentWrite) throw "无法保存独立运行设置。";
          if (window.pauseIndependent) await new Promise(resolve => { window.releaseIndependent = resolve; });
          window.independent = args.enabled;
          return window.independent;
        }
        if (command === "restart_core") {
          if (!window.restartResult) throw "启动串流核心失败，找不到 psvrp-core.exe。";
          window.testState = window.restartResult;
          return structuredClone(window.testState);
        }
        if (!window.testState) throw "核心离线";
        if (command === "start_stream") {
          window.testState.phase = "listening";
          window.testState.stream = {
            address: "192.168.1.2", listen_port: 9944, error: null, active_video: null, vrs_supported: false,
            dynamic_supported: false, hevc_supported: false, video_error: null,
          };
        } else if (command === "stop_stream") {
          if (window.rejectStop) throw "关闭本次 SteamVR 会话失败。";
          window.testState.phase = "idle";
          window.testState.stream = null;
          window.testState.peer = null;
        } else if (command === "set_listen_interface") {
          const network = window.testState.network;
          const adapter = network.adapters.find(a => a.id === args.id);
          network.selected = adapter ? { id: adapter.id, name: adapter.name } : null;
        } else if (command === "set_lab") {
          window.testState.lab = args.settings;
        } else if (command === "set_video") {
          window.videoChanges.push(args.settings);
          if (window.rejectVideo) throw "无法保存画面设置。";
          if (window.pauseVideo) await new Promise(resolve => { window.releaseVideo = resolve; });
          window.testState.video = args.settings;
          const stream = window.testState.stream;
          if (stream?.active_video && !window.holdVideo) {
            stream.video_error = null;
            if (stream.dynamic_supported) {
              stream.active_video = { ...structuredClone(args.settings), quad_views: stream.active_video.quad_views,
                encoder: stream.active_video.encoder };
              if (!stream.hevc_supported) stream.active_video.codec = "avc";
            } else {
              stream.active_video.mbps = args.settings.mbps;
              stream.active_video.preset = args.settings.preset;
            }
          }
        } else if (command === "set_face") {
          if (window.rejectFace) throw "无法保存面部追踪设置。";
          const face = window.testState.face;
          face.settings = structuredClone(args.settings);
          if (!face.settings.enabled) face.state = "off";
          else if (face.state === "off") face.state = "not_negotiated";
          face.route = face.state !== "tracking" || face.settings.output === "paused" ? "none"
            : face.settings.output === "external" ? "external" : "native";
        } else if (command === "face_preview") {
          return structuredClone(window.faceSample);
        } else if (command === "set_dial") {
          if (window.rejectDial) throw "无法保存旋钮映射。";
          window.dialChanges.push(args.settings);
          window.testState.dial = args.settings;
        } else if (["configure_headset", "rebind_headset", "set_passthrough", "set_home_capture"].includes(command)) {
          window.headsetChanges.push([command, args]);
          const setup = window.testState.headset_setup;
          if (command === "configure_headset" || command === "rebind_headset") {
            if (command === "rebind_headset") {
              setup.rebind = true;
              setup.message = "正在等待头显确认输入服务绑定。";
            }
            setup.busy = true;
            setup.can_configure = false;
          } else if (command === "set_home_capture") {
            window.testState.capture.home = args.enabled;
            const input = window.testState.stream?.headset_input;
            if (input?.live && input.authorized && input.allow_input) input.pending = true;
          } else if (command === "set_passthrough") {
            if (window.rejectPassthrough) throw "无法保存透视设置。";
            window.testState.passthrough = args;
          }
          // These are PC preferences. The APK reports the actual layer and key interception separately.
        } else if (command === "set_headset_brightness") {
          // The command only queues an ADB write. Readback arrives in a later poll.
          window.brightnessTarget = args.percent;
          if (window.pauseBrightness) await new Promise(resolve => { window.releaseBrightness = resolve; });
          if (window.rejectBrightness) throw "亮度调整失败";
        } else if (command === "headset_control") {
          const input = window.testState.stream?.headset_input;
          window.dialChanges.push(args.action);
          if (args.action < 32) window.testState.capture.settings = args.action;
          if (input?.live && (args.action === 32 || (input.authorized && input.allow_input))) {
            input.pending = true;
            input.failed = false;
          }
        } else if (command.endsWith("_gesture") || command === "reset_gestures") {
          window.gestureChanges.push({ command, args });
          const gestures = window.testState.gestures;
          const { modules } = gestures;
          const selected = modules.find(module => module.id === args?.id);
          if (command === "import_gesture") {
            if (args?.path) throw "不接受网页指定的文件路径。";
            if (window.cancelPicker) return null;
            if (window.badFile) throw "无效的手势模块。";
            const inputs = [
              { id: "click", name: "开关", kind: "button" },
              { id: "stick", name: "摇杆输入", kind: "joystick" },
              { id: "pad", name: "触控输入", kind: "trackpad" },
            ];
            modules.push({
              id: "example.scroll", name: "手掌滚动", builtin: false, enabled: false, error: null,
              settings: [
                { id: "reverse", type: "bool", name: "反向", default: false },
                { id: "vertical", type: "bool", name: "上下翻转", default: false },
                { id: "steps", type: "int", name: "步数", min: 1, max: 10, default: 1 },
                { id: "gain", type: "float", name: "增益", min: 0, max: 1.5, default: 1 },
              ],
              ui: { hint: "自定义滚动方向", grid: { columns: ["横向","纵向"], labels: ["正向","反向"],
                rows: [{name: "方向", ids: ["reverse","vertical"]}] } },
              inputs,
              outputs: [
                { id: "rate", name: "滚动速度", kind: "joystick" },
                { id: "press", name: "单击", kind: "button" },
                { id: "point", name: "手掌朝向", kind: "pose" },
                { id: "touch", name: "触摸位置", kind: "trackpad" },
              ].map(port => ({ ...port, targets: [], active: false, value: 0 })),
            });
            for (const input of inputs) gestures.destinations.push({
              id: "module:example.scroll:" + input.id, name: "手掌滚动 · " + input.name, kinds: [input.kind],
            });
          } else if (command === "configure_gesture") {
            selected.values = args.values;
          } else if (command === "enable_gesture") {
            selected.enabled = args.enabled;
          } else if (command === "bind_gesture") {
            if (window.rejectBinding) throw "无法保存手势绑定。";
            selected.outputs.find(o => o.id === args.output).targets = args.targets;
            gestures.restart_required = true;
          } else if (command === "remove_gesture") {
            if (!selected || selected.builtin) throw "无法移除模块。";
            modules.splice(modules.indexOf(selected), 1);
            gestures.destinations = gestures.destinations.filter(d => !d.id.startsWith("module:" + args.id + ":"));
          } else if (command === "reset_gestures") {
            const imports = modules.filter(module => !module.builtin);
            for (const module of imports) {
              module.enabled = false;
              for (const output of module.outputs) output.targets = [];
            }
            window.testState.gestures.modules = [...structuredClone(window.defaults), ...imports];
          } else throw "未知手势命令。";
        } else if (command === "set_input_sharing") {
          window.shared.push(args);
          if (window.rejectSharing) throw "无法保存共享设置。";
          window.testState.share_inputs = args.enabled;
          window.testState.sharing_error = null;
        } else if (command === "set_auto_wireless_adb") {
          window.wirelessAdbChanges.push(args);
          if (window.rejectWirelessAdb) throw "无法保存无线 ADB 设置。";
          Object.assign(window.testState.wireless_adb, {
            automatic: args.enabled, busy: args.enabled, message: null, error: null,
          });
        } else if (command === "enable_wireless_adb") {
          Object.assign(window.testState.wireless_adb, { busy: true, message: "正在开启无线 ADB…", error: null });
        } else if (command === "set_private_steamvr") {
          window.steamVrChanges.push(args);
          if (window.rejectMode) throw "无法保存 SteamVR 启动设置。";
          if (window.pauseMode) await new Promise(resolve => { window.releaseMode = resolve; });
          // Keep the currently running SteamVR instance intact.
          window.testState.private_steamvr = args.enabled;
        } else if (command === "set_fusion_preset") {
          if (window.rejectFusion) throw "无法保存手柄预设。";
          window.testState.fusion_preset = args.preset;
        } else if (command === "alignment_details") {
          const result = structuredClone(window.testState);
          const item = result.alignment.anchors.find(a => a.target === args.target);
          if (!item) throw "锚点不存在";
          const pose = (x, y, z) => [1, 0, 0, x, 0, 1, 0, y, 0, 0, 1, z];
          result.alignment.details = {
            target: window.mismatchedTarget ? "f".repeat(32) : item.target,
            anchor: item.anchor + "-fcac-4314-a08b-4e65ab76caf0",
            format: item.saved ? "calibration_v2" : item.name ? "note_v1" : null,
            revision: item.saved ? 17 : item.name ? 1 : 0,
            center_m: item.saved ? [0, 0, .45] : null,
            station_check: structuredClone(window.stationCheck),
            stations: item.saved ? [
              { serial: "LHB-1", anchor_from_station: [0, 0, 1, -9.01, 0, 1, 0, 2.123, -1, 0, 0, 0.187] },
              { serial: "LHB-3", anchor_from_station: pose(0.0000123456789, -0.000011, -0.11) },
              { serial: "LHB-4", anchor_from_station: [1, 0, 0, 1.234567, 0, 0, -1, 2.5678, 0, 1, 0, -0.5432] },
              { serial: "LHB-5", anchor_from_station: [1, -1e-8, -1e-8, 3, -1e-8, -1, 0, 1, -1e-8, 0, -1, 5] },
            ] : [],
          };
          if (item.saved && window.stationPoseProfile) {
            Object.assign(result.alignment.details, {
              format: "calibration_v2",
              center_m: window.stationPoseProfile.center,
              stations: [
                { serial: "LHB-3", database: null, reported: null,
                  anchor_from_station: [0, 0, 1, -1.23, 0, 1, 0, 2.3456, -1, 0, 0, 0.187] },
                { serial: "LHB-5", database: null, reported: null, anchor_from_station: pose(1.8, 2.1, -3.2) },
              ],
            });
          }
          return result;
        } else if (command === "manual_calibration") {
          window.manualChanges.push(args.change);
          if (window.manualReply) Object.assign(window.testState.alignment, window.manualReply);
          window.manualReply = null;
        } else if (command === "set_alignment" || command === "alignment_action") {
          window.alignmentChanges.push(args);
          if (window.rejectAlignment) throw "未找到空间对齐模块。";
          const state = window.testState.alignment;
          const entry = state.anchors.find(a => a.target === args.target);
          if (command === "set_alignment") {
            const live = window.testState.phase === "streaming";
            const ready = args.enabled && live && (state.catalog_ready || state.cached);
            const current = ready && state.anchors.find(a => a.visible && a.saved);
            Object.assign(state, {
              enabled: args.enabled, phase: current ? "active" : args.enabled ? "waiting" : "disabled",
              applied: !!current, message: "",
              current: current ? { source: "anchor", transform: [1, 0, 0, 1.25, 0, 1, 0, 0, 0, 0, 1, -1.5] } : null,
              cached: !ready && (state.catalog_ready || state.cached), catalog_ready: ready,
            });
            for (const item of state.anchors) {
              item.selected = item === current;
              item.can_update = ready && item.visible;
            }
          } else if (args.action === "add" && state.can_add) {
            Object.assign(state, { phase: "creating", can_add: false, can_cancel: true });
          } else if (args.action === "cancel" && state.can_cancel) {
            Object.assign(state, { phase: state.applied ? "active" : "ready", can_add: true, can_cancel: false, message: "" });
          } else if (args.action === "rename" && entry) {
            entry.name = args.name;
          } else if (args.action === "preview" && entry?.visible && entry.can_preview) {
            state.phase = "previewing";
          } else if (args.action === "delete" && entry?.visible && entry.can_delete) {
            state.phase = "deleting";
            // Leave the row intact until the simulated headset acknowledges deletion.
            window.acknowledgeDelete = () => {
              state.phase = "ready";
              state.anchors = state.anchors.filter(a => a !== entry);
              if (entry.saved) state.saved--;
            };
          } else if (args.action === "forget" && entry?.saved) {
            Object.assign(entry, { name: "", saved: false, stations: 0, live_stations: 0 });
            state.saved--;
          } else if (args.action === "update" && entry?.can_update) {
            if (!entry.saved) state.saved++;
            Object.assign(entry, { saved: true, stations: 2, live_stations: 2, can_update: false, warning: "" });
          } else throw "无效的空间对齐操作。";
        } else if (command === "set_audio") {
          if (window.rejectAudio) throw "保存音频设置失败。";
          window.changes.push(args.settings);
          window.testState = { ...window.testState, ...args.settings };
        } else if (command !== "status") {
          throw "未预期的命令";
        }
        const result = structuredClone(window.testState);
        if (command === "status" && window.pausePoll) {
          await new Promise(resolve => { window.releasePoll = resolve; });
        }
        return result;
      },
    };
  });

  const tabs = ["概览", "画面", "音频", "输入", "环境", "设置"];
  const nav = page.getByRole("navigation");
  const text = label => (tabs.includes(label) ? nav : page).getByText(label, { exact: true });
  const refreshStatus = page.getByRole("button", { name: "刷新状态", exact: true });
  const playback = page.getByRole("switch", { name: "音频输出" });
  const mic = page.getByRole("switch", { name: "音频输入" });
  const sharing = page.getByRole("switch", { name: "共享输入数据" });
  const privateMode = page.getByRole("switch", { name: "使用私有 SteamVR 实例" });
  await page.goto(server.resolvedUrls.local[0]);
  await text("尚未连接核心").waitFor();
  assert.equal(await page.getByText(/关闭窗口后，可从系统托盘重新打开/).count(), 0);
  const back = page.getByRole("button", { name: "返回", exact: true });
  assert.equal(await back.count(), 0);
  await text("输入").click();
  assert.equal(await back.count(), 0);
  await text("概览").click();
  assert.equal(await back.count(), 0);
  const titlebar = page.locator("header");
  assert.equal(await titlebar.locator("[data-tauri-drag-region]").count(), 1);
  assert.deepEqual(await page.evaluate(() => window.calls), ["status"]);
  await titlebar.getByRole("button", { name: "最小化" }).click();
  await titlebar.getByRole("button", { name: "关闭", exact: true }).click();
  assert.deepEqual(await page.evaluate(() => window.windowActions), [
    ["plugin:window|minimize", "panel"], ["plugin:window|close", "panel"],
  ]);
  await text("重新连接").click();
  const failure = text("启动串流核心失败，找不到 psvrp-core.exe。");
  await failure.waitFor();
  // Observe another automatic poll. It must not spawn a core or hide the error.
  await page.waitForFunction(() => window.calls.at(-1) === "status");
  assert(await failure.isVisible());
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "restart_core").length), 1);
  for (const [width, height] of [[640, 480], [1024, 680]]) {
    await page.setViewportSize({ width, height });
    assert(await page.evaluate(fitsWindow));
  }
  const independent = page.getByRole("switch", { name: "核心独立运行" });
  await page.evaluate(() => { window.rejectIndependentRead = true; });
  await text("设置").click();
  await text("无法读取独立运行设置。").waitFor();
  assert(await independent.isDisabled());
  await page.evaluate(() => { window.rejectIndependentRead = false; });
  await text("重新读取").click();
  await text("核心随面板一起退出").waitFor();
  assert(await independent.isDisabled()); // Desktop preference is readable with the stream core offline.
  assert(await failure.isVisible());
  assert.equal(await sharing.count(), 0);
  assert.equal(await privateMode.count(), 0);
  await text("环境").click();
  assert(await failure.isVisible());
  assert.equal(await page.getByRole("switch", { name: "空间对齐" }).count(), 0);
  await text("输入").click();
  assert(await failure.isVisible());
  assert.equal(await text("导入模块").count(), 0);
  assert.equal(await text("SteamVR 绑定").count(), 0);
  await text("音频").click();
  assert(await playback.isDisabled());
  assert(await failure.isVisible());
  await page.evaluate(() => {
    window.restartResult = {
      phase: "listening", peer: null,
      share_inputs: false, sharing_error: null,
      alignment: { enabled: false, catalog_ready: false, phase: "disabled", message: "", devices: 0,
        anchors: [], stations: [], targets: [], saved: 0, applied: false, can_add: false, can_cancel: false },
      video: { quad_views: false, codec: "avc", preset: 1, render_size: 5184, mbps: 600 },
      stream: {
        address: "192.168.1.2", listen_port: 9944, error: null, active_video: null, gaze_active: false, hfov_deg: null,
        dynamic_supported: false, hevc_supported: false, video_error: null,
      },
      downlink: true, uplink: false,
      downlink_active: false, uplink_active: false,
      device_id: null, devices: [], mic_source: "UNPROCESSED",
      output_id: null, outputs: [{ id: "speaker-1", name: "Speakers" }],
      audio_error: null, active_audio: null,
    };
  });
  await text("重新连接").click();
  await text("重新连接").waitFor({ state: "hidden" });
  const firstStream = page.getByRole("dialog", { name: "串流服务已启动" });
  await firstStream.waitFor();
  assert.match(await firstStream.innerText(), /无需配对.*明文/);
  await firstStream.getByText("知道了").click();
  assert(await playback.isEnabled());
  await checkHelp(page, "音频输出", /全部声音.*默认设备保持不变/);
  await checkHelp(page, "音频输入", /VRChat.*VB-CABLE/);
  await checkHelp(page, "音频生效时间", /立即停止.*短暂中断.*下次连接/);
  const modeHelp = page.getByRole("button", { name: "处理模式说明" });
  await modeHelp.focus();
  await page.getByRole("tooltip").filter({ hasText: /原始采集.*UNPROCESSED/s }).waitFor();
  await page.keyboard.press("Escape");
  assert.equal(await page.getByRole("tooltip").count(), 0);
  await modeHelp.click();
  await page.getByRole("tooltip").waitFor();
  await page.keyboard.press("Tab");
  await page.getByRole("tooltip").filter({ hasText: /原始采集.*UNPROCESSED/s }).waitFor({ state: "hidden" });
  assert.equal(await page.getByRole("tooltip").innerText(), "UNPROCESSED");
  await page.keyboard.press("Escape");
  assert.equal(await page.getByRole("tooltip").count(), 0);
  assert(await playback.isChecked());
  assert(await mic.isDisabled());

  // A saved device is retained even when unplugged. New choices must be live.
  const output = page.getByLabel("Windows 播放设备");
  const source = page.getByLabel("麦克风处理模式");
  assert.equal(await output.inputValue(), "");
  assert.equal(await source.inputValue(), "UNPROCESSED");
  assert.equal(await source.locator("option:checked").innerText(), "原始采集");
  assert.equal(await source.locator("option").count(), 4);
  await output.selectOption("speaker-1");
  await page.evaluate(() => { window.testState.outputs = []; });
  await pollStatus(page);
  assert.equal(await output.inputValue(), "speaker-1");
  assert(await text("保存设置").isDisabled());
  await page.evaluate(() => window.testState.outputs.push({ id: "speaker-1", name: "Speakers" }));
  await pollStatus(page);
  assert.equal(await output.inputValue(), "speaker-1");
  assert(await text("保存设置").isEnabled());

  // Refreshes must preserve unapplied edits. No input is needed for playback.
  await playback.click();
  await pollStatus(page);
  assert(!(await playback.isChecked()));
  await text("保存设置").click();
  await text("音频设置已保存").waitFor();
  assert.deepEqual(await page.evaluate(() => window.changes), [
    { downlink: false, uplink: false, device_id: null, output_id: "speaker-1", mic_source: "UNPROCESSED" },
  ]);

  await page.evaluate(() => window.testState.devices.push({ id: "mic", name: "Virtual mic" }));
  await pollStatus(page);
  assert(await mic.isDisabled());
  await page.getByLabel("Windows 录音设备").selectOption("mic");
  await mic.click();
  assert(await mic.isChecked());
  await source.selectOption("VOICE_RECOGNITION");
  await page.evaluate(() => { window.rejectAudio = true; });
  await text("保存设置").click();
  await text("保存音频设置失败。").waitFor();
  assert.equal(await source.inputValue(), "VOICE_RECOGNITION");
  assert.equal(await page.evaluate(() => window.testState.mic_source), "UNPROCESSED");
  await page.evaluate(() => { window.rejectAudio = false; });
  await text("保存设置").click();
  await text("音频设置已保存").waitFor();
  assert.deepEqual(await page.evaluate(() => window.changes[1]), {
    downlink: false, uplink: true, device_id: "mic", output_id: "speaker-1", mic_source: "VOICE_RECOGNITION",
  });
  await text("概览").click();
  await text("等待头显连接").waitFor();
  await text("本机地址").waitFor();
  await text("192.168.1.2:9944").waitFor();
  assert.match(await page.locator("main").innerText(), /Wi-Fi/);
  assert.equal(await page.locator("main footer, .panel-version").count(), 0);
  assert.equal(await page.getByText(/上次检测/).count(), 0);
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async value => { window.copied = value; } } });
    window.testState.network = {
      selected: null, active: null,
      adapters: [
        { id: "eth", name: "以太网", addresses: ["192.168.1.2"] },
        { id: "vr", name: "VR 热点", addresses: ["192.168.137.1", "10.0.0.1"] },
      ],
    };
  });
  await pollStatus(page);
  const addresses = page.locator(".session details");
  await addresses.locator("summary").click();
  assert.equal(await addresses.locator("li").count(), 3);
  await page.getByRole("button", { name: "复制 192.168.137.1:9944" }).click();
  assert.equal(await page.evaluate(() => window.copied), "192.168.137.1:9944");
  await text("设置").click();
  await text("高级设置").click();
  const listener = page.getByLabel("监听接口", { exact: true });
  assert.equal(await listener.inputValue(), "");
  await listener.selectOption("vr");
  await page.getByText(/请在概览中关闭服务再重新开启/).waitFor();
  assert.equal(await listener.inputValue(), "vr");
  await page.evaluate(() => { window.testState.network.active = window.testState.network.selected; });
  await pollStatus(page);
  await text("概览").click();
  await addresses.locator("summary").click();
  assert.equal(await addresses.locator("li").count(), 2);
  assert.doesNotMatch(await addresses.innerText(), /以太网/);
  await page.evaluate(() => { window.testState.network.adapters.pop(); });
  await pollStatus(page);
  await text("等待 VR 热点 恢复可用的 IPv4 地址").waitFor();
  assert.doesNotMatch(await page.locator(".session").innerText(), /192\.168\.1\.2/);
  await text("设置").click();
  await text("高级设置").click();
  assert.equal(await listener.inputValue(), "vr");
  await listener.selectOption("");
  await page.getByText(/当前使用「VR 热点」/).waitFor();
  await page.evaluate(() => { window.testState.network.active = null; });
  await pollStatus(page);
  await text("概览").click();
  await page.getByRole("button", { name: "复制 192.168.1.2:9944" }).waitFor();
  assert.equal(await addresses.count(), 0);
  await page.evaluate(() => { delete window.testState.network; });
  await pollStatus(page);
  await text("概览").click();
  // No interval tick or manual refresh is needed to show the new session.
  await page.evaluate(() => {
    const s = window.testState;
    window.beforeFeed = structuredClone(s);
    s.phase = "streaming";
    s.peer = "192.168.1.3";
    Object.assign(s.stream, { peer_port: 51001, fps: 80, encode_us: 2100, hands_active: [false, false] });
    window.pushStream({ phase: s.phase, peer: s.peer });
  });
  await text("80.0 fps").waitFor({ timeout: 900 });
  await text("192.168.1.3:51001").waitFor();
  const performance = page.getByRole("region", { name: "串流性能" });
  assert.equal(await performance.getByText("—", { exact: true }).count(), 2);
  await page.evaluate(() => window.pushStream({
    phase: "streaming", peer: "192.168.1.3", fps: 89.5, encode_us: 1350, frames: 152, dropped: 1,
    telemetry: { actual_mbps: 489.2, fresh_fps: 89, decode_p95_ms: 3.2, reuse_pct: 0.5, tcp_rtt_ms: 4.1 },
  }));
  await text("89.5 fps").waitFor({ timeout: 900 });
  await text("489.2 Mbps").waitFor();
  await text("3.2 ms").waitFor();
  await performance.getByRole("button").click();
  await text("4.1 ms").waitFor();
  assert.equal(await performance.getByText(/曲线各自缩放|解码耗时取双眼/).count(), 0);
  await performance.getByRole("button").click();
  await page.setViewportSize({width: 640, height: 480});
  assert(await page.evaluate(fitsWindow));
  assert(await page.locator("#overview-environment").evaluate(el => el.getBoundingClientRect().bottom <= innerHeight));
  assert.equal(await page.evaluate(() => window.subscriptions), 1);
  await page.evaluate(() => {
    window.testState = window.beforeFeed;
    window.pushStream({ phase: "listening", peer: null });
  });
  await text("等待头显连接").waitFor({ timeout: 900 });
  assert.equal(await performance.count(), 0);
  assert.equal(await text("89.5 fps").count(), 0);
  await page.evaluate(() => {
    Object.defineProperty(document, "visibilityState", { configurable: true, value: "hidden" });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await page.waitForFunction(() => window.pushStream === null);
  await page.evaluate(() => {
    delete document.visibilityState;
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await page.waitForFunction(() => window.pushStream != null);
  assert.equal(await page.evaluate(() => window.subscriptions), 2);
  const overviewVideo = page.locator("#overview-video");
  const overviewAudio = page.locator("#overview-audio");
  assert.equal(await page.locator("main .overview, .setup-issue").count(), 0);
  await page.evaluate(() => { window.testState.device_id = null; });
  await pollStatus(page);
  await page.getByText("请为麦克风选择可用的录音设备").click();
  assert.equal(await text("音频").getAttribute("aria-current"), "page");
  await page.evaluate(() => { window.testState.device_id = "mic"; });
  await pollStatus(page);
  await text("概览").click();
  assert.equal(await page.locator(".setup-issue").count(), 0);
  assert.equal(await page.getByText(/等待连接|等待串流/).count(), 0);
  assert.equal(await page.locator("#overview-settings").count(), 0);
  for (const [width, height] of [[640, 480], [690, 680], [728, 680], [900, 680], [1440, 810], [1024, 680]]) {
    await page.setViewportSize({ width, height });
    assert.equal(await nav.evaluate(el => el.clientWidth), Math.min(152, width - 576));
    const panel = await page.locator("main").boundingBox();
    assert.equal(panel.x + panel.width, width);
    assert.equal(panel.y + panel.height, height);
    assert(await page.evaluate(fitsWindow));
    assert(await nav.evaluate((el, count) => {
      const sidebar = el.getBoundingClientRect();
      const buttons = Array.from(el.querySelectorAll("button"), button => button.getBoundingClientRect());
      return sidebar.right <= document.querySelector("main").getBoundingClientRect().left
        && sidebar.top >= document.querySelector("header").getBoundingClientRect().bottom
        && buttons.length === count
        && buttons.every((button, i) => button.bottom <= innerHeight
          && button.top >= (i ? buttons[i - 1].bottom : sidebar.top));
    }, tabs.length), `Expected a visible left sidebar at ${width}×${height}`);
    assert(await text("关闭服务").evaluate(el => el.getBoundingClientRect().bottom <= innerHeight));
  }
  for (const tab of tabs.slice(1)) {
    const name = tab === "设置" ? "通用设置" : tab + "设置";
    await text(tab).click();
    assert.equal(await text(tab).getAttribute("aria-current"), "page");
    const settings = page.getByRole("region", { name, exact: true });
    assert(await settings.isVisible());
    assert.equal(await page.locator(".panel-version").count(), tab === "设置" ? 1 : 0);
    if (tab === "设置") assert.match(await settings.innerText(), /PICO SteamVR Pro · v\d+\.\d+\.\d+/);
    assert.equal(await settings.locator("h1").count(), 0);
    assert.equal(await settings.getByRole("button", { name: /^(刷新状态|重新检测)$/ }).count(), 0);
    assert.equal(await back.count(), 0);
    await text("概览").click();
    assert.equal(await text("概览").getAttribute("aria-current"), "page");
  }
  const guidance = text("在头显上选择这台电脑");
  const exitReminder = page.getByText(/请先退出 SteamVR/);
  await guidance.waitFor(); // Older cores don't report SteamVR activity.
  assert.equal(await refreshStatus.count(), 0);
  const beforeRefresh = await page.evaluate(() => {
    window.testState.stream.steamvr_running = true;
    return window.calls.length;
  });
  await pollStatus(page);
  await exitReminder.waitFor();
  const reads = await page.evaluate(start => window.calls.slice(start), beforeRefresh);
  assert(reads.length > 0 && reads.every(command => command === "status"));
  await page.evaluate(() => { window.testState.stream.error = "头显连接失败。"; });
  await pollStatus(page);
  await text("头显连接失败。").waitFor();
  assert.equal(await exitReminder.count(), 0);
  await page.evaluate(() => { window.testState.stream.error = null; });
  await pollStatus(page);
  await exitReminder.waitFor();
  await page.evaluate(() => { window.testState.stream.steamvr_running = false; });
  await guidance.waitFor({ timeout: 6000 }); // Normal polling clears the warning.
  assert.equal(await exitReminder.count(), 0);
  assert(!(await page.evaluate(() => window.calls.includes("start_stream"))));
  await text("关闭服务").click();
  await text("串流服务已关闭").waitFor();
  await text("开启服务").click();
  await text("等待头显连接").waitFor();
  await text("画面").click();
  await text("5184 × 5184").waitFor();
  await text("2160 × 2160").waitFor();
  await text("参考视场 95°").waitFor();
  assert.equal(await page.getByText(/注视点编码|授权后高清区|双眼投影|AADT/).count(), 0);
  await text("自动保存，下次串流生效").waitFor();
  const labDefaults = {flags: 27, gaze_steps: 1};
  await page.evaluate(settings => { window.testState.lab = settings; }, labDefaults);
  await pollStatus(page);
  const labToggle = page.getByRole("button", { name: /串流实验室/ });
  const lab = page.locator("#lab-settings");
  await labToggle.waitFor();
  for (const width of [640, 926, 1024]) {
    await page.setViewportSize({ width, height: 680 });
    const left = await page.locator(".quad").boundingBox();
    const right = await labToggle.boundingBox();
    assert.equal(left.y, right.y);
    assert.equal(left.height, right.height);
    assert.equal(right.x, (await page.locator(".controls > section").last().boundingBox()).x);
    assert(await page.evaluate(fitsWindow));
  }
  await labToggle.click();
  assert.equal(await labToggle.getAttribute("aria-expanded"), "true");
  assert.equal((await lab.boundingBox()).width, (await page.locator(".controls").boundingBox()).width);
  const toggles = lab.getByRole("checkbox");
  const gazeMargin = lab.getByLabel("眼动中心滞回");
  const transport = lab.getByLabel("视频传输");
  const restoreLab = lab.getByRole("button", { name: "恢复默认", exact: true });
  await labToggle.getByText("5 项优化").waitFor();
  assert.equal(await toggles.count(), 3);
  assert.equal(await lab.getByRole("checkbox", { checked: true }).count(), 3);
  assert.equal(await gazeMargin.inputValue(), "1");
  assert.equal(await transport.inputValue(), "16");
  assert.equal(await lab.getByRole("button").count(), 1);
  assert.equal(await lab.getByRole("table").count(), 0);
  assert.equal(await lab.getByLabel("码率控制").count(), 0);
  assert.equal(await lab.getByText("刷新相位同步").count(), 0);
  assert.equal(await lab.getByLabel("视频传输").locator("option").count(), 2);
  await page.getByRole("slider", { name: "目标码率" }).waitFor();
  for (const toggle of await toggles.all()) await toggle.uncheck();
  await gazeMargin.selectOption("0");
  await transport.selectOption("0");
  await labToggle.getByText("优化已关闭").waitFor();
  assert.deepEqual(await page.evaluate(() => window.testState.lab), {flags: 0, gaze_steps: 0});
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.stream.telemetry = {
      samples:90, phase_samples:86, actual_mbps:552, fresh_fps:89, xr_fps:90,
      reuse_pct:1, pose_jitter_pct:2, encode_p95_ms:8, send_p95_ms:5, received_gap_p95_ms:15,
      decode_left_ms:7, decode_right_ms:8, pair_gap_p95_ms:2, decode_p95_ms:10, backlog:0,
      receive_to_pred_ms:36, receive_to_pred_p95_ms:48, pose_to_pred_ms:70, pick_to_pred_ms:24,
      phase_us:-500, phase_spread_us:600, opaque_pct:0, tcp_rtt_ms:3, tcp_in_flight:1024,
    };
  });
  await pollStatus(page);
  await lab.getByText("-0.50 ms", { exact:true }).first().waitFor();
  // Manual controls remain available while streaming, except during a pending edit.
  assert.equal(await lab.getByRole("button").count(), 1);
  await lab.getByRole("checkbox", { name: /事件唤醒/ }).check();
  await gazeMargin.selectOption("2");
  assert.deepEqual(await page.evaluate(() => window.testState.lab), {flags: 2, gaze_steps: 2});
  const pendingQuality = page.locator("#quality");
  const originalTier = await pendingQuality.inputValue();
  await pendingQuality.evaluate(el => {
    el.value = "3";
    el.dispatchEvent(new Event("input", {bubbles: true}));
  });
  assert(await restoreLab.isDisabled());
  assert(await transport.isDisabled());
  await pendingQuality.evaluate((el, tier) => {
    el.value = tier;
    el.dispatchEvent(new Event("input", {bubbles: true}));
    el.dispatchEvent(new Event("change", {bubbles: true}));
  }, originalTier);
  await restoreLab.click();
  await labToggle.getByText("5 项优化").waitFor();
  assert.deepEqual(await page.evaluate(() => window.testState.lab), labDefaults);
  assert.equal(await lab.getByRole("checkbox", { checked: true }).count(), 3);
  assert.equal(await gazeMargin.inputValue(), "1");
  assert.equal(await transport.inputValue(), "16");
  assert(await pendingQuality.isEnabled());
  await page.evaluate(() => {
    window.testState.phase = "listening";
    delete window.testState.stream.telemetry;
  });
  await pollStatus(page);
  assert.equal(await page.evaluate(() => window.videoChanges.length), 0);
  await labToggle.click();
  assert.equal(await labToggle.getAttribute("aria-expanded"), "false");
  assert.equal(await lab.count(), 0);
  await page.evaluate(() => { delete window.testState.lab; });
  await pollStatus(page);
  await checkHelp(page, "画面指标", /当前会话的实际参数.*PPD/);
  await checkHelp(page, "画质档位", /部分游戏会沿用原渲染尺寸/);
  await checkHelp(page, "目标码率", /左右眼平分总码率/);
  await checkHelp(page, "编码质量", /串流中可实时调整/);
  await checkHelp(page, "OpenXR 四视图", /SteamVR.*默认 OpenXR 运行时.*临时注册/);
  const format = page.getByRole("group", { name: "编码格式" });
  const preset = page.getByRole("group", { name: "编码质量" });
  const avc = format.getByRole("radio", { name: /AVC.*H\.264/ });
  const av1 = format.getByRole("radio", { name: /AV1.*NVENC/ });
  const hevc = format.getByRole("radio", { name: /HEVC.*H\.265/ });
  const p1 = preset.getByRole("radio", { name: /P1.*速度优先/ });
  const p3 = preset.getByRole("radio", { name: /P3.*均衡/ });
  const p5 = preset.getByRole("radio", { name: /P5.*质量优先/ });
  assert.equal(await format.getByRole("radio").count(), 3);
  assert.equal(await preset.getByRole("radio").count(), 3);
  assert(await avc.isChecked());
  assert(await p1.isChecked());
  const quad = page.getByRole("switch", { name: "OpenXR 四视图" });
  const syncResolution = page.getByRole("switch", { name: "同步 SteamVR 分辨率" });
  assert.equal(await page.getByRole("switch").count(), 2);
  assert(await syncResolution.isChecked());
  assert(!(await quad.isChecked()));
  await text("自动").waitFor();
  assert.equal(await page.getByRole("slider").count(), 2);
  assert.equal(await page.getByRole("spinbutton").count(), 0);
  assert.equal(await text("保存设置").count(), 0);
  assert.equal(await text("还原").count(), 0);
  const quality = page.getByRole("slider", { name: "画质档位" });
  const rate = page.getByRole("slider", { name: "目标码率" });
  const videoWrites = () => page.evaluate(() => window.videoChanges.length);
  assert.equal(await quality.inputValue(), "7");
  const names = ["流畅", "标清", "高清", "超清", "超高清", "超高清+", "传奇", "传奇+"];
  await quality.press("Home");
  for (const [i, name] of names.entries()) {
    if (i) await quality.press("ArrowRight");
    assert.equal(await quality.inputValue(), String(i));
    assert((await quality.getAttribute("aria-valuetext")).startsWith(name + "，"));
    assert.equal(await rate.inputValue(), "600");
  }

  // Drag through several tiers and pause longer than the keyboard debounce.
  // No intermediate resolution may reach the encoder before pointer release.
  const beforeDrag = await videoWrites();
  const track = await quality.boundingBox();
  const y = track.y + track.height / 2;
  await page.mouse.move(track.x + track.width - 8, y);
  await page.mouse.down();
  await page.mouse.move(track.x + track.width * 3 / 7, y, { steps: 6 });
  await text("2592 × 2592").waitFor();
  await text("1296 × 1296").waitFor();
  await text("27.3").waitFor();
  await page.waitForTimeout(230);
  assert.equal(await videoWrites(), beforeDrag);
  await page.mouse.up();
  await page.waitForFunction(() => window.testState.video.render_size === 2592);
  assert.equal(await videoWrites(), beforeDrag + 1);

  // Coalesce changes across both sliders even if the user leaves the page.
  const beforeKeys = await videoWrites();
  await rate.press("Home");
  await text("20 Mbps").waitFor();
  await rate.press("End");
  await text("1000 Mbps").waitFor();
  await rate.press("ArrowLeft");
  await text("每眼目标 499.5 Mbps").waitFor();
  await quality.press("End");
  await rate.fill("550");
  await text("音频").click();
  await page.waitForFunction(() => window.testState.video.mbps === 550);
  assert.equal(await videoWrites(), beforeKeys + 1);
  await text("画面").click();
  assert.deepEqual(await page.evaluate(() => window.testState.video), {
    quad_views: false, codec: "avc", preset: 1, render_size: 5184, mbps: 550,
  });
  await page.evaluate(() => {
    const state = window.testState;
    state.phase = "streaming";
    state.peer = "192.168.1.3";
    Object.assign(state.stream, {
      active_video: structuredClone(state.video), encoder_active: "nvenc", gaze_active: true, hfov_deg: 100, vrs_supported: true,
      hands_enabled: true, hands_active: [true, false],
      dynamic_supported: true, hevc_supported: true, av1_supported: true, ten_bit_supported: true, expanded_planar_supported: true, frames: 90, fps: 90, encode_us: 1250,
    });
  });
  await pollStatus(page);
  await text("眼动跟随").waitFor();
  await text("51.8").waitFor();
  await text("水平视场 100°").waitFor();
  await page.evaluate(() => {
    window.testState.phase = "listening";
    window.testState.peer = null;
    Object.assign(window.testState.stream, { active_video: null, hfov_deg: null, last_hfov_deg: 100 });
  });
  await pollStatus(page);
  await text("上次视场 100°").waitFor();
  await text("51.8").waitFor();
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.peer = "192.168.1.3";
    Object.assign(window.testState.stream, { active_video: structuredClone(window.testState.video), hfov_deg: 100 });
  });
  await pollStatus(page);
  await text("水平视场 100°").waitFor();
  await text("当前会话 · 传奇+ · 550 Mbps · AVC P1").waitFor();
  await page.evaluate(() => { window.testState.stream.steamvr_scale = 0.80000001192; });
  await pollStatus(page);
  await page.getByText(/SteamVR 全局分辨率为 80%/).waitFor();
  await text("单眼基准分辨率").waitFor();
  await syncResolution.click();
  await page.waitForFunction(() => window.testState.video.sync_steamvr_resolution === false);
  await page.getByText(/SteamVR 全局分辨率为 80%/).waitFor();
  await syncResolution.click();
  await page.waitForFunction(() => window.testState.video.sync_steamvr_resolution === true);
  await page.evaluate(() => { window.testState.stream.steamvr_scale = 1; });
  await pollStatus(page);
  assert.equal(await page.getByText(/SteamVR 全局分辨率为/).count(), 0);
  const backend = page.getByRole("combobox", { name: "硬件编码器" });
  await backend.selectOption("amf");
  await page.waitForFunction(() => window.testState.video.encoder === "amf");
  await text("下次启动 SteamVR 时切换编码器").waitFor();
  await text("正在使用 NVIDIA NVENC").waitFor();
  await backend.selectOption("auto");
  await page.waitForFunction(() => window.testState.video.encoder === "auto");
  assert.equal(await text("下次启动 SteamVR 时切换编码器").count(), 0);
  await page.getByText(/切换画质或编码格式可能短暂黑屏/).waitFor();
  await text("普通双眼").waitFor();
  await quad.click();
  await page.waitForFunction(() => window.testState.video.quad_views);
  await text("下次启动 SteamVR 时开启").waitFor();
  assert.equal(await text("正在应用…").count(), 0);
  assert.equal(await page.evaluate(() => window.testState.stream.active_video.quad_views), false);
  await page.evaluate(() => {
    window.testState.stream.active_video.quad_views = true;
    window.testState.stream.quad_mode = "fixed";
  });
  await pollStatus(page);
  await text("四视图 · 固定中心").waitFor();
  await text("眼动正在捕获").waitFor();
  await page.evaluate(() => { window.testState.stream.quad_mode = "gaze"; });
  await pollStatus(page);
  await text("四视图 · 眼动跟随").waitFor();
  await quad.click();
  await page.waitForFunction(() => !window.testState.video.quad_views);
  await text("下次启动 SteamVR 时关闭").waitFor();
  await text("四视图 · 眼动跟随").waitFor();
  await page.evaluate(() => {
    window.testState.stream.active_video.quad_views = false;
    window.testState.stream.quad_mode = "stereo";
  });
  await pollStatus(page);
  await text("普通双眼").waitFor();

  // The active snapshot stays authoritative until the encoder confirms a change.
  await page.evaluate(() => { window.holdVideo = true; });
  await hevc.check();
  await text("正在应用…").waitFor();
  await text("当前会话 · 传奇+ · 550 Mbps · AVC P1").waitFor();
  assert(await hevc.isChecked());
  await page.evaluate(() => {
    window.testState.stream.active_video = structuredClone(window.testState.video);
  });
  await text("当前会话 · 传奇+ · 550 Mbps · HEVC P1").waitFor({ timeout: 1200 });
  await quality.fill("2");
  await text("正在应用…").waitFor();
  await text("当前会话 · 传奇+ · 550 Mbps · HEVC P1").waitFor();
  await text("5184 × 5184").waitFor();
  const nextVideo = await page.evaluate(() => window.testState.video);
  assert.deepEqual(nextVideo, {
    ...await page.evaluate(() => window.testState.stream.active_video), render_size: 2208,
  });
  await page.evaluate(() => {
    window.holdVideo = false;
    window.testState.stream.active_video = structuredClone(window.testState.video);
  });
  await text("当前会话 · 高清 · 550 Mbps · HEVC P1").waitFor({ timeout: 1200 });
  await text("2208 × 2208").waitFor();
  await text("1104 × 1104").waitFor();
  await text("22.1").waitFor();

  const precision = page.getByRole("combobox", { name: "色深" });
  const sampling = page.getByRole("combobox", { name: "色度采样" });
  await sampling.selectOption("444");
  await text("当前会话 · 高清 · 550 Mbps · HEVC 8-bit 全色度 P1").waitFor();
  await precision.selectOption("10");
  await text("当前会话 · 高清 · 550 Mbps · HEVC 10-bit 全色度 P1").waitFor();
  await av1.check();
  await text("当前会话 · 高清 · 550 Mbps · AV1 10-bit 全色度 P1").waitFor();
  await precision.selectOption("8");
  await text("当前会话 · 高清 · 550 Mbps · AV1 8-bit 全色度 P1").waitFor();
  await sampling.selectOption("420");
  await text("当前会话 · 高清 · 550 Mbps · AV1 P1").waitFor();
  assert(await av1.isChecked());

  // New edits replace queued settings while one request is in flight.
  const beforeSlow = await videoWrites();
  await page.evaluate(() => { window.pauseVideo = true; });
  await quality.fill("4");
  await page.waitForFunction(() => !!window.releaseVideo);
  await quality.fill("2");
  await avc.check();
  await p1.press("ArrowRight");
  assert(await p3.isChecked());
  await rate.fill("625");
  await page.waitForTimeout(230);
  assert.equal(await videoWrites(), beforeSlow + 1);
  await page.evaluate(() => { window.pauseVideo = false; window.releaseVideo(); });
  await text("当前会话 · 高清 · 625 Mbps · AVC P3").waitFor();
  assert.equal(await videoWrites(), beforeSlow + 2);
  assert.equal(await rate.inputValue(), "625");
  assert.equal(await quality.inputValue(), "2");

  // An AVC-only headset keeps receiving AVC and accepts live bitrate and preset changes.
  await page.evaluate(() => {
    window.testState.stream.dynamic_supported = false;
    window.testState.stream.hevc_supported = false;
  });
  await pollStatus(page);
  await page.getByText(/画质档位与编码格式下次新会话生效/).waitFor();
  await hevc.check();
  await p5.check();
  await quality.fill("5");
  await rate.fill("575");
  await text("当前会话 · 高清 · 575 Mbps · AVC P5").waitFor();
  await text("头显不支持 HEVC，本次使用 AVC").waitFor();
  await checkHelp(page, "编码格式", /保留原偏好/);
  assert.equal(await page.getByText(/编码格式下次新会话生效/).count(), 0);
  assert.equal(await page.evaluate(() => window.testState.video.codec), "hevc");
  assert(await hevc.isChecked());
  assert.equal(await quality.inputValue(), "5");
  assert.equal(await text("正在应用…").count(), 0);
  // Show the actual AVC stream while the saved preference remains HEVC.
  await text("概览").click();
  assert(await overviewVideo.getByText("2208 × 2208").isVisible());
  assert(await overviewVideo.getByText("AVC").isVisible());
  assert.equal(await overviewVideo.getByText("HEVC").count(), 0);
  assert(await text("90.0 fps").isVisible());
  assert(await text("1.3 ms").isVisible());
  await text("画面").click();
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await pollStatus(page);
  await text("自动保存，等待头显重新连接").waitFor();
  assert.equal(await text("眼动跟随").count(), 0);
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.stream.video_error = "调整码率失败";
  });
  await pollStatus(page);
  await text("调整码率失败").waitFor();
  await page.evaluate(() => { window.rejectVideo = true; });
  await rate.fill("750");
  await text("无法保存画面设置。").waitFor();
  assert.equal(await rate.inputValue(), "575");

  // A status snapshot created before an edit must not overwrite it.
  await page.evaluate(() => {
    window.rejectVideo = false;
    window.testState.stream.dynamic_supported = true;
    window.testState.stream.hevc_supported = true;
    window.pausePoll = true;
  });
  await pollStatus(page);
  await page.waitForFunction(() => !!window.releasePoll);
  await rate.fill("625");
  await text("当前会话 · 超高清+ · 625 Mbps · HEVC P5").waitFor();
  assert.equal(await text("头显不支持 HEVC，本次使用 AVC").count(), 0);
  await page.evaluate(() => { window.pausePoll = false; window.releasePoll(); window.releasePoll = null; });
  assert.equal(await page.getByRole("alert").count(), 0);

  // Peripheral shading is a read-only result of negotiation.
  const beforeVrs = await page.evaluate(() => structuredClone(window.testState));
  const startVrs = await page.evaluate(() => window.calls.length);
  await text("VRS 2 × 2").waitFor();
  assert.equal(await page.getByRole("switch", { name: /VRS|外围/ }).count(), 0);
  await page.evaluate(() => { window.testState.stream.vrs_supported = false; });
  await pollStatus(page);
  await text("逐像素").waitFor();
  assert.equal(await page.getByRole("switch", { name: /VRS|外围/ }).count(), 0);
  await page.evaluate(() => { window.testState.stream.vrs_supported = true; });
  await pollStatus(page);
  await text("VRS 2 × 2").waitFor();
  assert(await page.evaluate(start => window.calls.slice(start).every(command => command === "status"), startVrs));
  assert.deepEqual(await page.evaluate(() => window.testState), beforeVrs);
  assert.equal(await rate.inputValue(), "625");
  assert.equal(await quality.inputValue(), "5");

  await page.evaluate(() => {
    const state = window.testState;
    state.active_audio = {
      downlink: false, uplink: true, device_id: "mic", output_id: "speaker-1", mic_source: "UNPROCESSED",
    };
    state.uplink_active = true;
  });
  await pollStatus(page);
  await text("概览").click();
  assert(await overviewAudio.locator('[aria-label*="传输中"]').first().isVisible());
  assert(await overviewAudio.locator('[data-tooltip*="原始采集"]').isVisible());
  assert.equal(await overviewAudio.locator('[data-tooltip*="语音识别"]').count(), 0);
  await text("音频").click();
  await text("当前使用 Virtual mic · 原始采集").waitFor();
  await text("新设置下次连接生效").waitFor();
  assert.equal(await source.inputValue(), "VOICE_RECOGNITION");
  await page.evaluate(() => {
    window.testState.active_audio.mic_source = "VOICE_RECOGNITION";
    window.testState.uplink_active = false;
    window.testState.audio_error = "头显未授权录音。";
    window.testState.outputs = [];
  });
  await pollStatus(page);
  await text("头显未授权录音。").waitFor();
  await text("未传输").waitFor();
  assert(await playback.isDisabled());
  await source.selectOption("MIC");
  await page.evaluate(() => {
    const { phase, peer } = window.testState;
    window.pushStream({ phase, peer, fps: 87.5, encode_us: 1550, telemetry: null });
  });
  assert.equal(await source.inputValue(), "MIC");
  assert(await text("保存设置").isEnabled());
  await text("还原").click();
  await page.evaluate(() => {
    window.testState.audio_error = null;
    window.testState.outputs.push({ id: "speaker-1", name: "Speakers" });
  });
  await pollStatus(page);
  assert.equal(await page.getByRole("alert").count(), 0);

  // Sharing changes apply immediately without modifying audio drafts or video.
  await playback.click();
  assert(await playback.isChecked());
  const before = await page.evaluate(() => structuredClone(window.testState));
  const offset = await page.evaluate(() => window.calls.length);
  await text("设置").click();
  await checkHelp(page, "共享输入数据", /Windows 登录会话.*共享内存.*授权.*双手关节与捏合强度/);
  assert.equal(await text("手势模块").count(), 0);
  assert.equal(await page.getByText(/注视点编码|双眼投影/).count(), 0);
  assert(!(await sharing.isChecked()));
  await page.setViewportSize({ width: 640, height: 480 });
  assert(await page.evaluate(fitsWindow));
  assert(await sharing.evaluate(button => button.getBoundingClientRect().right <= innerWidth));
  await page.evaluate(() => { window.rejectSharing = true; });
  await sharing.click();
  await text("无法保存共享设置。").waitFor();
  assert(!(await sharing.isChecked()));
  // A slow poll started before saving must not replace the confirmed setting.
  await page.evaluate(() => { window.rejectSharing = false; window.pausePoll = true; });
  await pollStatus(page);
  await page.waitForFunction(() => !!window.releasePoll);
  await sharing.click();
  assert(await sharing.isChecked());
  await page.evaluate(() => { window.pausePoll = false; window.releasePoll(); });
  assert(await sharing.isChecked());
  assert.equal(await page.getByRole("alert").count(), 0);
  assert.deepEqual(await page.evaluate(() => window.testState), { ...before, share_inputs: true });
  await page.evaluate(() => { window.testState.sharing_error = "共享内存不可用。"; });
  await pollStatus(page);
  await text("共享内存不可用。").waitFor();
  assert(await sharing.isChecked());
  await sharing.click();
  assert(!(await sharing.isChecked()));
  assert.equal(await page.getByRole("alert").count(), 0);
  assert.deepEqual(await page.evaluate(() => window.shared), [
    { enabled: true }, { enabled: true }, { enabled: false },
  ]);
  assert.deepEqual(await page.evaluate(() => window.testState), before);
  assert(await page.evaluate(start => window.calls.slice(start)
    .every(command => command === "status" || command === "set_input_sharing"), offset));
  await checkSteamVrMode(page, text, privateMode, sharing);
  await checkIndependentMode(page, text, independent, sharing);
  await checkWirelessAdb(page, text);
  await checkAlignment(page, text);
  await checkGestures(page, text);
  await checkHeadsetSetup(page, text);
  await checkFace(page, text);
  await text("音频").click();
  assert(await playback.isChecked());
  assert.equal(await output.inputValue(), "speaker-1");
  assert.equal(await source.inputValue(), "VOICE_RECOGNITION");
  assert(await page.evaluate(fitsWindow));
  await text("还原").click();
  await text("画面").click();
  assert.equal(await rate.inputValue(), "625");
  assert(await page.evaluate(fitsWindow));
  assert(await text("VRS 2 × 2").evaluate(label => label.getBoundingClientRect().right <= innerWidth));
  assert(await rate.evaluate(input => input.getBoundingClientRect().right <= innerWidth));
  assert(await quality.evaluate(input => input.getBoundingClientRect().right <= innerWidth));
  assert(await hevc.isChecked());
  assert(await p5.isChecked());
  assert(await p5.evaluate(input => input.getBoundingClientRect().bottom <= innerHeight));
  assert(await quad.evaluate(input => input.getBoundingClientRect().right <= innerWidth));
  assert(await text("VRS 2 × 2").evaluate(label => label.getBoundingClientRect().bottom <= innerHeight));
  assert.equal(await quality.inputValue(), "5");
  assert.equal(await page.evaluate(() => window.testState.video.mbps), 625);
  await page.evaluate(() => { window.testState.stream.gaze_active = false; });
  await pollStatus(page);
  await text("暂无眼动数据 · 固定中心").waitFor();
  await page.evaluate(() => {
    window.testState.stream.active_video = structuredClone(window.testState.video);
    window.testState.stream.gaze_active = true;
  });
  await pollStatus(page);
  await text("625 Mbps").waitFor();
  await text("眼动跟随").waitFor();
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "start_stream").length), 1);
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "stop_stream").length), 1);
  await text("概览").click();
  await text("停止串流").click();
  await page.getByRole("dialog", { name: "停止串流？" }).waitFor();
  await page.evaluate(() => {
    window.testState.phase = "reconnecting";
    window.testState.stream.error = "与头显的连接已中断。";
    window.rejectStop = true;
  });
  await pollStatus(page);
  await text("头显待机").waitFor();
  await text("192.168.1.2:9944").waitFor();
  await page.getByRole("dialog", { name: "停止串流？" }).waitFor({ state: "hidden" });
  assert(await text("等待头显重新连接").isVisible());
  assert.equal(await page.getByText(/休眠唤醒后|30 秒|头显驱动已就绪|192\.168\.1\.3|发送帧率|编码耗时/).count(), 0);
  const stop = text("停止串流");
  assert.match(await stop.getAttribute("data-tooltip"), /关闭.*SteamVR/);
  assert(await stop.isEnabled());
  assert(await stop.evaluate(button => button.getBoundingClientRect().bottom <= innerHeight));
  await stop.click();
  const confirmation = page.getByRole("dialog", { name: "停止串流？" });
  await confirmation.getByText("取消").click();
  await stop.click();
  await page.keyboard.press("Escape");
  await confirmation.waitFor({ state: "hidden" });
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "stop_stream").length), 1);
  await stop.click();
  await confirmation.getByText("确认停止").click();
  await text("关闭本次 SteamVR 会话失败。").waitFor();
  assert(await stop.isEnabled());
  await page.evaluate(() => { window.rejectStop = false; });
  await text("停止串流").click();
  await confirmation.getByText("确认停止").click();
  await text("串流服务已关闭").waitFor();
  await text("设置").click();
  await text("检查更新").click();
  await text("已是最新版本").waitFor();
  await page.evaluate(() => { window.latestVersion = "0.2.0"; });
  await text("检查更新").click();
  await text("发现新版本 v0.2.0").waitFor();
  await text("更新并重启").click();
  await page.getByText(/更新失败，请检查/).waitFor();
  assert.equal(await page.evaluate(() => window.installRequested), "0.2.0");
  await page.evaluate(() => { window.testState.phase = "streaming"; });
  await pollStatus(page);
  assert(await text("更新并重启").isDisabled());
  await text("概览").click();
  await page.evaluate(() => { window.testState = null; });
  // Let the regular poll detect the outage. Clicking here can race the poll
  // and hit the same button after it has already changed to "重新连接".
  await text("尚未连接核心").waitFor({ timeout: 6000 });
  assert(!(await failure.isVisible()));
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "restart_core").length), 2);
  assert.equal(await page.evaluate(() => window.calls.at(-1)), "status");
  assert.deepEqual(errors, []);
  console.log("Panel UI smoke test passed");
} finally {
  await browser?.close();
  server.httpServer.close();
}

// Trigger the same read-only poll as returning to the panel, without waiting for the timer.
async function pollStatus(page) {
  await page.evaluate(() => { document.dispatchEvent(new Event("visibilitychange")); });
}

function fitsWindow() {
  const main = document.querySelector("main");
  return document.documentElement.scrollWidth <= innerWidth && main.scrollWidth <= main.clientWidth;
}

async function checkHelp(page, label, pattern) {
  const button = page.getByRole("button", { name: label + "说明", exact: true });
  const tooltip = page.getByRole("tooltip");
  await button.hover();
  await tooltip.waitFor();
  assert.match(await tooltip.innerText(), pattern);
  assert.equal(await button.getAttribute("aria-describedby"), await tooltip.getAttribute("id"));
  assert(await tooltip.evaluate(node => {
    const rect = node.getBoundingClientRect();
    return rect.left >= 0 && rect.top >= 0 && rect.right <= innerWidth && rect.bottom <= innerHeight;
  }));
  await page.keyboard.press("Escape");
  await tooltip.waitFor({ state: "hidden" });
}

async function checkWirelessAdb(page, text) {
  const toggle = page.getByRole("switch", { name: "自动开启无线 ADB" });
  const once = page.getByRole("button", { name: "开启无线 ADB", exact: true });
  assert.equal(await toggle.count(), 0); // Older cores have no wireless ADB API.
  assert.equal(await once.count(), 0);
  const before = await page.evaluate(() => {
    window.testState.wireless_adb = { automatic: false, busy: false, message: null, error: null };
    return structuredClone(window.testState);
  });
  await pollStatus(page);
  await checkHelp(page, "自动开启无线 ADB", /USB.*授权.*重启.*未加密.*可信局域网.*关闭开关.*保留/);
  assert(!(await toggle.isChecked()));
  assert(await once.isEnabled());
  assert(await page.evaluate(fitsWindow));
  await once.click();
  await text("正在开启无线 ADB…").waitFor();
  assert(await once.isDisabled());
  assert(await toggle.isDisabled());
  await page.evaluate(() => {
    Object.assign(window.testState.wireless_adb, { busy: false, message: null, error: "请通过 USB 连接头显。" });
  });
  await text("请通过 USB 连接头显。").waitFor();
  assert(await once.isEnabled());
  await once.click();
  await page.evaluate(() => {
    Object.assign(window.testState.wireless_adb, { busy: false, message: "无线 ADB 已开启，可拔线。" });
  });
  await text("无线 ADB 已开启，可拔线。").waitFor();
  assert.equal(await page.getByRole("alert").count(), 0);
  assert(!(await toggle.isChecked()));
  assert(await once.isEnabled());
  await page.evaluate(() => { window.rejectWirelessAdb = true; });
  await toggle.click();
  await text("无法保存无线 ADB 设置。").waitFor();
  assert(!(await toggle.isChecked()));
  assert(await once.isEnabled());
  await page.evaluate(() => { window.rejectWirelessAdb = false; });
  await toggle.click();
  assert(await toggle.isChecked());
  assert.equal(await once.count(), 0);
  assert(await toggle.isEnabled()); // Automatic detection can be stopped while checking USB.
  await pollStatus(page);
  assert(await toggle.isChecked());
  await toggle.click();
  assert(await once.isEnabled());
  assert.deepEqual(await page.evaluate(() => window.wirelessAdbChanges), [
    { enabled: true }, { enabled: true }, { enabled: false },
  ]);
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "enable_wireless_adb").length), 2);
  assert.deepEqual(await page.evaluate(() => window.testState), before);
}

async function checkIndependentMode(page, text, toggle, sharing) {
  assert(!(await toggle.isChecked()));
  assert(await toggle.isEnabled());
  await checkHelp(page, "核心独立运行", /立即生效.*不会中断串流.*关闭窗口.*托盘.*仅退出控制面板.*意外退出.*自动接回.*退出 PSVRP/);
  const before = await page.evaluate(() => {
    window.rejectIndependentWrite = true;
    return structuredClone(window.testState);
  });
  assert.equal(before.phase, "streaming");
  await toggle.click();
  await text("无法保存独立运行设置。").waitFor();
  assert(!(await toggle.isChecked()));
  await page.evaluate(() => { window.rejectIndependentWrite = false; window.pauseIndependent = true; });
  await toggle.click();
  await page.waitForFunction(() => !!window.releaseIndependent);
  assert(await toggle.isDisabled());
  assert(!(await toggle.isChecked()));
  assert(await sharing.isDisabled());
  await page.evaluate(() => { window.pauseIndependent = false; window.releaseIndependent(); });
  await text("面板退出后核心继续运行").waitFor();
  assert(await toggle.isChecked());
  await pollStatus(page);
  assert(await toggle.isChecked());
  assert.equal(await page.getByRole("alert").count(), 0);
  assert(await page.evaluate(fitsWindow));
  await toggle.click();
  await text("核心随面板一起退出").waitFor();
  assert(!(await toggle.isChecked()));
  assert.deepEqual(await page.evaluate(() => window.independentChanges), [
    { enabled: true }, { enabled: true }, { enabled: false },
  ]);
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "core_independent").length), 2);
  assert.deepEqual(await page.evaluate(() => window.testState), before);
}

async function checkSteamVrMode(page, text, toggle, sharing) {
  const start = await page.evaluate(() => window.calls.length);
  const pending = page.getByText("下次启动 SteamVR 时生效", { exact: true });
  assert(!(await toggle.isChecked()));
  await checkHelp(page, "私有 SteamVR 实例", /默认沿用.*SteamVR 设置、输入绑定和其他驱动.*跳过 PICO Connect 驱动.*外部驱动只加载 PSVRP/);
  assert(await page.getByText(/下次启动将使用个人环境/).isVisible());
  assert.equal(await page.getByText(/请先退出 SteamVR/).count(), 0);
  assert.equal(await pending.count(), 0);

  await page.evaluate(() => {
    window.testState.stream.private_steamvr = false;
    window.rejectMode = true;
  });
  await pollStatus(page);
  await page.getByText(/本次使用个人环境/).waitFor();
  await toggle.click();
  await text("无法保存 SteamVR 启动设置。").waitFor();
  assert(!(await toggle.isChecked()));
  assert.equal(await pending.count(), 0);

  const before = await page.evaluate(() => {
    window.rejectMode = false;
    window.pauseMode = true;
    return structuredClone(window.testState);
  });
  await toggle.click();
  await page.waitForFunction(() => !!window.releaseMode);
  assert(await toggle.isDisabled());
  assert(!(await toggle.isChecked()));
  assert(await sharing.isDisabled());
  await page.evaluate(() => { window.pauseMode = false; window.releaseMode(); });
  await pending.waitFor();
  assert(await toggle.isChecked());
  assert(await page.getByText(/本次使用个人环境.*下次切换到私有实例/).isVisible());
  await checkHelp(page, "切换环境", /在概览页停止串流，再开启服务并重新连接头显/);
  assert.equal(await page.getByRole("alert").count(), 0);
  assert.deepEqual(await page.evaluate(() => window.testState), { ...before, private_steamvr: true });
  assert(await page.evaluate(fitsWindow));
  assert(await toggle.evaluate(b => b.getBoundingClientRect().right <= innerWidth));
  assert(await pending.evaluate(n => n.getBoundingClientRect().bottom <= innerHeight));

  // A short disconnect keeps the current SteamVR session, so the preference
  // must not be treated as active until the core reports that it is.
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await pollStatus(page);
  assert(await pending.isVisible());
  await page.evaluate(() => {
    window.testState.phase = "listening";
    window.testState.stream.private_steamvr = null;
    window.testState.stream.steamvr_running = true;
  });
  await pollStatus(page);
  await page.getByText(/下次启动将使用私有实例/).waitFor();
  await page.getByText(/请先退出 SteamVR/).waitFor();
  await page.evaluate(() => { window.testState.stream.steamvr_running = null; });
  await pollStatus(page);
  await page.getByText(/请先退出 SteamVR/).waitFor({ state: "detached" });
  assert.equal(await pending.count(), 0);
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.stream.private_steamvr = true;
  });
  await pollStatus(page);
  await page.getByText(/本次使用私有实例/).waitFor();
  assert.equal(await pending.count(), 0);
  await toggle.click();
  assert(!(await toggle.isChecked()));
  assert(await page.getByText(/本次使用私有实例.*下次切换到个人环境/).isVisible());
  assert(await pending.isVisible());
  assert.deepEqual(await page.evaluate(() => window.steamVrChanges), [
    { enabled: true }, { enabled: true }, { enabled: false },
  ]);
  assert(await page.evaluate(offset => window.calls.slice(offset)
    .every(command => command === "status" || command === "set_private_steamvr"), start));
}

async function checkAlignment(page, text) {
  const toggle = page.getByRole("switch", { name: "空间对齐" });
  await text("环境").click();
  assert(await page.getByRole("region", { name: "环境设置", exact: true }).isVisible());
  assert.equal(await text("环境").getAttribute("aria-current"), "page");
  const start = await page.evaluate(() => {
    window.beforeAlignment = structuredClone(window.testState);
    Object.assign(window.testState, {
      private_steamvr: true, phase: "listening",
      alignment: {
        enabled: false, catalog_ready: false, cached: false, phase: "disabled", message: "", devices: 0,
        saved: 1, applied: false, can_add: false, can_cancel: false, current: null,
        position_error_mm: null, angle_error_deg: null,
        station_universe: null, station_status_known: false, online_stations: 0, valid_stations: 0, stations: [],
        anchors: [{
          target: "1".repeat(32), anchor: "0a36fd28", name: "客厅", saved: true, visible: false,
          selected: false, stations: 3, live_stations: 0, can_update: false, can_delete: false, warning: "",
        }],
      },
    });
    window.testState.stream.private_steamvr = null;
    return window.calls.length;
  });
  await pollStatus(page);
  assert(await toggle.isDisabled());
  assert.equal(await page.getByRole("switch").count(), 1);
  await text("设置").click();
  assert.equal(await toggle.count(), 0);
  assert(await page.getByRole("switch", { name: "使用私有 SteamVR 实例" }).isVisible());
  assert(await page.getByRole("switch", { name: "共享输入数据" }).isVisible());
  await text("环境").click();
  assert(await toggle.isDisabled());
  assert(await text("添加锚点").isDisabled());
  assert.equal(await text("开始校准").count(), 0);
  const row = (name) => page.getByRole("listitem").filter({ hasText: name });
  const room = row("0a36fd28");
  const remove = room.getByRole("button", { name: "解除绑定" });
  const deleteAnchor = page.getByRole("button", { name: "删除锚点", exact: true });
  assert.equal(await deleteAnchor.count(), 0);
  assert.equal(await room.count(), 0);
  assert(await text("开启空间对齐后可用").isVisible());
  await checkHelp(page, "空间对齐", /多点校准.*自动恢复对齐.*关闭后撤销偏移并停止同步/);
  await checkHelp(page, "空间锚点", /添加、绑定或更新锚点.*当前变换.*保存到头显/);
  await page.evaluate(() => {
    window.testState.private_steamvr = false;
    window.rejectAlignment = true;
  });
  await pollStatus(page);
  await toggle.click();
  await text("未找到空间对齐模块。").waitFor();
  assert(!(await toggle.isChecked()));
  assert.equal(await page.getByText(/勾选空间锚点/).count(), 0);
  await page.evaluate(() => { window.rejectAlignment = false; });
  await toggle.click();
  assert(await toggle.isChecked());
  assert(await text("添加锚点").isDisabled());
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.stream.private_steamvr = false;
    Object.assign(window.testState.alignment, { phase: "waiting", can_add: true });
  });
  await pollStatus(page);
  assert.equal(await room.count(), 0);
  assert(await toggle.isEnabled());
  assert.equal(await page.getByText(/停止串流后可更改开关/).count(), 0);
  assert(await text("等待头显同步锚点").isVisible());
  await checkHelp(page, "空间锚点", /等待头显完成锚点同步/);
  // A permission prompt on the headset may keep the initial sync pending.
  // It must be possible to turn the feature off without waiting for it.
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { phase: "syncing", catalog_ready: false });
  });
  await pollStatus(page);
  assert(await toggle.isEnabled());
  await toggle.click();
  assert(!(await toggle.isChecked()));
  assert.equal(await room.count(), 0);
  await toggle.click();
  assert(await toggle.isChecked());
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { phase: "syncing", catalog_ready: true });
  });
  await pollStatus(page);
  assert(await text("正在同步锚点").isVisible());
  assert(await toggle.isEnabled());
  assert(await remove.isDisabled());
  assert(await room.getByRole("button", { name: "重命名" }).isDisabled());
  assert(await text("添加锚点").isDisabled());
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { phase: "ready", can_add: false });
  });
  await pollStatus(page);
  assert(await toggle.isEnabled());
  assert(await text("添加锚点").isDisabled());
  assert(await page.getByText(/保存锚点需要至少一台基站的有效位姿/).isVisible());
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { can_add: true, valid_stations: 1,
      current: { source: "identity", transform: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0] } });
  });
  await pollStatus(page);
  assert(await text("添加锚点").isEnabled());
  assert.equal(await page.getByText(/保存锚点需要至少一台基站/).count(), 0);
  assert(await text("单位变换").isVisible());
  assert(await text("使用当前变换").isVisible());
  assert.equal(await text("导入 Space Calibrator").count(), 0);
  await checkHelp(page, "空间锚点", /添加、绑定或更新锚点.*当前变换.*保存到头显/);
  assert(await page.getByText(/等待 Lighthouse 设备上线并识别当前房间/).isVisible());
  assert.equal(await page.getByText(/当前基站在线|基站移动/).count(), 0);
  assert(await room.getByText("未定位").isVisible());
  await checkAnchorDetails(page, room);
  await room.getByRole("button", { name: "重命名" }).click();
  const field = page.getByRole("textbox", { name: "锚点名称" });
  assert.equal(await field.inputValue(), "客厅");
  for (const value of ["   ", "a\tb", "😀".repeat(65)]) {
    await field.fill(value);
    assert(await text("保存名称").isDisabled());
  }
  const longName = "A".repeat(62) + "😀台";
  await field.fill("  " + longName + "  ");
  await page.evaluate(() => { window.rejectAlignment = true; });
  await text("保存名称").click();
  await page.getByRole("dialog").getByRole("alert").waitFor();
  assert.equal(await field.inputValue(), "  " + longName + "  ");
  await page.evaluate(() => { window.rejectAlignment = false; });
  await text("保存名称").click();
  await text(longName).waitFor();
  await remove.click();
  assert(await page.getByText(/空间锚点本身会保留/).isVisible());
  await text("取消").click();
  assert.equal(await page.evaluate(() => window.testState.alignment.saved), 1);
  await text("添加锚点").click();
  await text("正在创建锚点").waitFor();
  assert(await toggle.isDisabled());
  assert(await text("取消操作").isEnabled());
  assert(await remove.isDisabled());
  await page.evaluate(() => { window.testState.alignment.message = "等待头显确认新锚点"; });
  await text("等待头显确认新锚点").waitFor({ timeout: 2500 }); // No manual refresh.
  await text("取消操作").click();
  await text("已就绪").waitFor();

  await page.evaluate(() => {
    const state = window.testState.alignment;
    Object.assign(state, {
      phase: "active", applied: true, can_add: false,
      current: { source: "anchor", transform: [1, 0, 0, 1.25, 0, 1, 0, 0, 0, 0, 1, -1.5] },
      station_universe: "18446744073709551615", station_status_known: true, station_source: "openhouse", online_stations: 1, valid_stations: 0,
      stations: [
        { serial: "LHB-019ABE35", origin: true, connected: true, valid: false,
          openhouse_uncertainty_mm: 0.125, database_variance: 0,
          database: [1, 0, 0, 1.25, 0, 1, 0, 0, 0, 0, 1, -1.5], reported: null },
        { serial: "LHB-2", origin: false, connected: false, valid: false,
          openhouse_uncertainty_mm: null, database_variance: 0.0000240486934,
          database: null, reported: null },
        { serial: "LHB-3", origin: false, connected: null, valid: null,
          openhouse_uncertainty_mm: null, database_variance: null,
          database: null, reported: null },
      ],
    });
    Object.assign(state.anchors[0], {
      selected: true, visible: true, live_stations: 2,
      station_summary: "当前没有基站上报有效位姿，无法比对相对布局。",
    });
    state.anchors.push({
      target: "2".repeat(32), anchor: "abcd1234", name: "", saved: false, visible: true,
      selected: false, stations: 0, live_stations: 0, can_update: false, can_delete: false, warning: "",
      station_summary: "忽略未绑定的比对",
    });
  });
  await pollStatus(page);
  await text("已对齐").waitFor();
  assert(await text("当前使用").isVisible());
  assert(await room.getByText(/当前没有基站上报有效位姿/).isVisible());
  assert(await text("当前基站在线 1 台 · 位姿有效 0 台").isVisible());
  assert(await text("部分基站在线，驱动位姿待上报").isVisible());
  await checkHelp(page, "基站状态", /驱动暂未提供有效的位置和朝向/);
  assert(await text("已保存 3 台基站（保存时驱动位姿有效 2 台）").isVisible());
  assert.match(await text("暂时无法从头显删除锚点").getAttribute("data-tooltip"), /等待头显完成锚点同步/);
  assert.equal(await deleteAnchor.count(), 0);
  assert(await remove.isEnabled());
  assert(await text("添加锚点").isDisabled());
  assert(await page.getByText(/保存锚点需要至少一台基站的有效位姿/).isVisible());
  assert.equal(await text("绑定对齐").count(), 0);
  assert(await text("空间锚点 · " + longName).isVisible());
  const preview = page.getByRole("button", { name: "在头显中预览" });
  assert.equal(await preview.count(), 0); // Older connected headset.
  await page.evaluate(() => {
    window.testState.alignment.anchors.forEach(a => { a.can_preview = true; });
  });
  await pollStatus(page);
  assert.equal(await preview.count(), 2);
  assert(await page.getByText(/预览会暂停串流.*退出预览后自动恢复/).isVisible());
  assert.match(await preview.first().getAttribute("data-tooltip"), /预览会暂停串流.*退出预览后会自动恢复串流/);
  await row("abcd1234").getByRole("button", { name: "在头显中预览" }).click();
  await text("正在请求预览").waitFor();
  assert(await toggle.isDisabled());
  assert.equal(await preview.count(), 0);
  assert.equal(await page.getByRole("dialog").count(), 0);
  assert(await remove.isDisabled());
  await page.evaluate(() => { window.testState.alignment.phase = "active"; });
  await pollStatus(page);
  await checkAnchorComparison(page, room);
  await checkStations(page);
  assert(await text("添加锚点").isEnabled());
  assert(await text("使用当前变换").isVisible());
  assert.equal(await text("更新锚点").count(), 0);
  await text("绑定对齐").click();
  assert(await page.getByRole("dialog").getByText(/将保存当前变换.*位姿有效的基站.*位置和朝向/).isVisible());
  await text("确认绑定").click();
  await text("共 2 个 · 已绑定 2 · 已定位 2").waitFor();
  // One live switch controls both the active offset and anchor sync.
  assert.equal(await page.getByRole("button", { name: /暂停对齐|恢复自动对齐/ }).count(), 0);
  assert(await toggle.isChecked());
  await toggle.click();
  assert(!(await toggle.isChecked()));
  assert(await text("上次同步 · 只读").isVisible());
  assert(await text("基站状态").isVisible());
  assert(await remove.isDisabled());
  assert.equal(await preview.count(), 0);
  assert.equal(await text("当前使用").count(), 0);
  assert.equal(await text("重新校准").count(), 0);
  await text("概览").click();
  assert.equal(await page.locator("#overview-environment .aligned").count(), 0);
  assert.doesNotMatch(await page.locator("#overview-environment").innerText(), /基站|台在线|空间锚点|空间对齐/);
  await page.evaluate(() => {
    window.disabledAlignment = structuredClone(window.testState.alignment);
    Object.assign(window.testState.alignment, { enabled: true, applied: false, phase: "waiting", devices: 0, message: "" });
  });
  await pollStatus(page);
  const align = page.locator("#overview-environment .aligned");
  assert.equal(await align.innerText(), "等待设备");
  await page.evaluate(() => Object.assign(window.testState.alignment, { phase: "external", external_active: true }));
  await pollStatus(page);
  assert.equal(await align.innerText(), "外部校准生效");
  await align.hover();
  assert.match(await page.getByRole("tooltip").innerText(), /其他驱动/);
  await page.evaluate(() => Object.assign(window.testState.alignment,
    { phase: "blocked", external_active: false, message: "请检查驱动冲突。" }));
  await pollStatus(page);
  assert.equal(await align.innerText(), "暂时不可用");
  assert.match(await align.getAttribute("data-tooltip"), /驱动冲突/);
  await page.evaluate(() => { window.testState.alignment = window.disabledAlignment; });
  await pollStatus(page);
  await text("环境").click();
  await toggle.click();
  assert(await toggle.isChecked());
  assert(await text("已对齐").isVisible());
  assert(await remove.isEnabled());
  assert.equal(await page.evaluate(() => window.testState.phase), "streaming");
  await page.evaluate(() => {
    const state = window.testState.alignment;
    Object.assign(state, {
      phase: "active", applied: true, can_add: true,
      position_error_mm: 63.17, angle_error_deg: 4, message: "已按锚点对齐。", valid_stations: 1,
    });
    state.anchors.forEach(a => { a.can_delete = true; });
    state.stations[0].valid = true;
    Object.assign(state.anchors[0], { selected: true, can_update: true, warning: "此锚点与其他锚点的对齐结果冲突。", station_summary: "" });
  });
  await pollStatus(page);
  await text("已对齐").waitFor();
  assert(await text("添加锚点").isEnabled());
  assert(await text("当前使用").isVisible());
  assert(await text("63.2 mm").isVisible());
  assert(await text("4.00°").isVisible());
  assert(await text("此锚点与其他锚点的对齐结果冲突。").isVisible());
  assert(await text("当前基站在线 1 台 · 位姿有效 1 台").isVisible());
  assert.equal(await text("部分基站在线，驱动位姿待上报").count(), 0);
  assert(await text("已保存 3 台基站（保存时驱动位姿有效 2 台）").isVisible());
  assert.equal(await text("暂时无法从头显删除锚点").count(), 0);
  await text("概览").click();
  const alignmentAlert = page.getByRole("alert").filter({ hasText: "对齐仍生效" });
  assert(await alignmentAlert.isVisible());
  assert.equal(await alignmentAlert.getAttribute("data-tooltip"), "此锚点与其他锚点的对齐结果冲突。");
  const indicator = page.locator("#overview-environment .aligned");
  assert.equal(await indicator.innerText(), "已校准");
  await text("查看锚点").click();
  assert.equal(await page.evaluate(() => document.activeElement.id), "anchors-title");
  assert.equal(await page.getByRole("button", { name: "返回", exact: true }).count(), 0);
  assert(await text("空间锚点").evaluate(el => el.getBoundingClientRect().top < innerHeight));
  assert.equal(await text("重新校准").count(), 0);
  assert(await toggle.isChecked());
  assert(await room.getByRole("button", { name: "更新锚点" }).isEnabled());
  await pollStatus(page);
  for (const width of [1024, 700, 640]) {
    await page.setViewportSize({ width, height: 480 });
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth &&
      [...document.querySelectorAll("main, main li")].every(e => e.scrollWidth <= e.clientWidth + 1)));
  }
  await room.getByRole("button", { name: "更新锚点" }).click();
  assert(await page.getByText(/将替换此锚点的对齐和基站记录/).isVisible());
  assert(await page.getByRole("dialog").getByText(/将保存当前变换/).isVisible());
  await text("确认更新").click();
  await text("此锚点与其他锚点的对齐结果冲突。").waitFor({ state: "detached" });
  assert(await toggle.isChecked());
  assert(await text("已对齐").isVisible());
  const second = row("abcd1234");
  const deleteSecond = second.getByRole("button", { name: "删除锚点" });
  await deleteSecond.click();
  assert(await page.getByText(/永久删除头显中的空间锚点、名称和校准数据.*无法恢复/).isVisible());
  // The pending destructive action must close on loss of visibility or support.
  await page.evaluate(() => { window.testState.alignment.anchors[1].can_delete = false; });
  await text("确认删除锚点").waitFor({ state: "detached", timeout: 2500 });
  await page.evaluate(() => {
    const state = window.testState.alignment;
    Object.assign(state, { phase: "ready", applied: false, can_add: true, message: "" });
    state.anchors[0].selected = false;
    state.anchors[1].can_delete = true;
    state.anchors.push({
      target: "4".repeat(32), anchor: "bef00461", name: "", saved: false, visible: false,
      selected: false, stations: 0, live_stations: 0, can_update: true, can_delete: true, can_preview: true, warning: "",
    });
  });
  await pollStatus(page);
  await deleteSecond.click();
  await text("确认删除锚点").click();
  await text("正在删除锚点").waitFor();
  assert(await toggle.isDisabled());
  assert(await remove.isDisabled());
  assert(await text("添加锚点").isDisabled());
  assert(await second.isVisible());
  assert.equal(await deleteAnchor.count(), 0);
  await page.evaluate(() => { window.acknowledgeDelete(); });
  await pollStatus(page);
  assert.equal(await second.count(), 0);
  const unbound = row("bef00461");
  assert.equal(await unbound.getByRole("button", { name: "解除绑定" }).count(), 0);
  assert.equal(await unbound.getByRole("button", { name: "删除锚点" }).count(), 0);
  assert.equal(await unbound.getByRole("button", { name: "绑定对齐" }).count(), 0);
  assert.equal(await unbound.getByRole("button", { name: "在头显中预览" }).count(), 0);
  assert(await unbound.getByText("未定位").isVisible());
  const dialog = page.getByRole("dialog");
  await unbound.getByRole("button", { name: "详细信息" }).click();
  await dialog.getByText("未写入").waitFor();
  assert(await dialog.getByText("修订号 0", { exact: true }).isVisible());
  await page.keyboard.press("Escape");
  await unbound.getByRole("button", { name: "重命名" }).click();
  await field.fill("另一间房");
  await text("保存名称").click();
  await text("另一间房").waitFor();
  await unbound.getByRole("button", { name: "详细信息" }).click();
  await dialog.getByText("note_v1").waitFor();
  assert(await dialog.getByText("修订号 1", { exact: true }).isVisible());
  assert(await dialog.getByText("未定位 · 未绑定").isVisible());
  assert(await dialog.getByText(/尚未绑定对齐，暂无相对变换/).isVisible());
  assert.equal(await dialog.locator("details").count(), 0);
  await page.keyboard.press("Escape");
  await page.evaluate(() => { window.testState.alignment.anchors[1].visible = true; });
  await pollStatus(page);
  await unbound.getByRole("button", { name: "删除锚点" }).click();
  assert(await page.getByText(/尚未绑定对齐/).isVisible());
  await text("确认删除锚点").click();
  await text("正在删除锚点").waitFor();
  await page.evaluate(() => { window.acknowledgeDelete(); });
  await pollStatus(page);
  assert.equal(await unbound.count(), 0);
  await text("共 1 个 · 已绑定 1 · 已定位 1").waitFor();
  await remove.click();
  // A pending confirmation must not transfer to another record with the same short ID.
  await page.evaluate(() => { window.testState.alignment.anchors[0].target = "3".repeat(32); });
  await text("确认解除绑定").waitFor({ state: "detached", timeout: 2500 });
  await page.evaluate(() => { window.testState.alignment.anchors[0].visible = false; });
  await pollStatus(page);
  assert.equal(await deleteAnchor.count(), 0);
  await remove.click();
  await text("确认解除绑定").click();
  await text("共 1 个 · 已绑定 0 · 已定位 0").waitFor();
  assert(await room.getByText("未绑定对齐").isVisible());
  assert.equal(await text(longName).count(), 0);
  await room.getByRole("button", { name: "详细信息" }).click();
  await dialog.waitFor();
  // Never carry a stale live list across sessions without an explicit cache.
  await page.evaluate(() => {
    window.testState.phase = "reconnecting";
    Object.assign(window.testState.stream, { server_pid: null, private_steamvr: null });
  });
  await dialog.waitFor({ state: "detached", timeout: 2500 });
  assert.equal(await room.count(), 0);
  assert(await toggle.isEnabled());
  await toggle.click();
  assert(!(await toggle.isChecked()));
  assert(await text("基站状态").isVisible());
  await toggle.click();
  assert(await toggle.isChecked());
  assert.equal(await page.evaluate(() => window.testState.phase), "reconnecting");
  await checkCachedAnchors(page, text, room);
  assert.deepEqual(await page.evaluate(() => window.alignmentChanges), [
    { enabled: true }, { enabled: true }, { enabled: false }, { enabled: true },
    { action: "rename", target: "1".repeat(32), name: longName },
    { action: "rename", target: "1".repeat(32), name: longName },
    { action: "add" }, { action: "cancel" },
    { action: "preview", target: "2".repeat(32) },
    { action: "update", target: "2".repeat(32) }, { enabled: false }, { enabled: true },
    { action: "update", target: "1".repeat(32) }, { action: "delete", target: "2".repeat(32) },
    { action: "rename", target: "4".repeat(32), name: "另一间房" },
    { action: "delete", target: "4".repeat(32) }, { action: "forget", target: "3".repeat(32) },
    { enabled: false }, { enabled: true },
  ]);
  assert(await page.evaluate(offset => window.calls.slice(offset)
    .every(cmd => ["status", "set_alignment", "alignment_action", "alignment_details"].includes(cmd)), start));
  await checkManualCalibration(page, text);
  await page.evaluate(() => { window.testState = window.beforeAlignment; });
  await pollStatus(page);
}

async function checkManualCalibration(page, text) {
  const serial = "LHR-TRACKER";
  const id = 17;
  const target = "a".repeat(32);
  await page.evaluate(({ serial, target }) => {
    window.manualChanges = [];
    window.testState.phase = "streaming";
    Object.assign(window.testState.alignment, {
      enabled: true, catalog_ready: false, cached: false, phase: "syncing", can_manual: true,
      current: { source: "identity", transform: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0] },
      position_error_mm: null, angle_error_deg: null, applied: false,
      message: "", valid_stations: 0, can_add: false, can_cancel: false,
      targets: [
        { serial: "LHR-INDEX", role: "left", tracker: false, valid: false },
        { serial, role: "", tracker: true, valid: true },
      ],
      anchors: [],
    });
  }, { serial, target });
  await pollStatus(page);
  const reply = state => page.evaluate(s => { window.manualReply = s; }, state);
  const refresh = async state => {
    await page.evaluate(s => { Object.assign(window.testState.alignment, s); }, state);
    await pollStatus(page);
  };
  const choose = page.getByLabel("Lighthouse 采样设备");
  const start = text("开始校准");
  const sample = text("采样");
  const alignment = page.getByRole("region", { name: "空间对齐", exact: true });
  assert.deepEqual(await alignment.getByRole("heading", { level: 3 }).allTextContents(),
    ["当前变换", "手动多点校准", "基站状态", "空间锚点"]);
  assert.equal(await alignment.locator(".settings-card").count(), 0);
  assert.equal(await page.getByRole("combobox", { name: "起点" }).count(), 0);
  const current = page.getByRole("region", { name: "当前变换", exact: true });
  await checkHelp(page, "当前变换", /Lighthouse 到 PICO.*调平.*基站回读/);
  await checkHelp(page, "手动多点校准", /从当前变换开始.*无需锚点.*手追接管.*实体手柄.*自动解除/);
  assert(await current.getByText("单位变换").isVisible());
  assert.equal(await text("导入 Space Calibrator").count(), 0);
  assert(await text("添加锚点").isDisabled());
  assert(await start.isDisabled());
  await choose.selectOption("LHR-INDEX");
  assert(await choose.getByText(/左手柄.*LHR-INDEX.*未定位/).count());
  assert(await start.isDisabled());
  await choose.selectOption(serial);
  assert(await start.isEnabled());
  const manual = { id, serial, offset_mm: [0, 0, 0], ready: true, fitted: false, points: [], message: "" };
  // The current transform and manual calibration work without catalog sync.
  await page.evaluate(() => { window.testState.alignment.targets[0].valid = true; });
  const previous = { source: "manual", transform: [1, 0, 0, 1.234567, 0, 1, 0, -0.02, 0, 0, 1, -0.1] };
  await refresh({ phase: "active", applied: true, current: previous });
  assert(await text("已对齐").isVisible());
  assert.equal(await choose.inputValue(), serial);
  assert(await current.getByText(/X1.235/).isVisible());
  await current.locator("summary").click();
  assert.match(await current.locator("pre").innerText(), /1\.234567/);
  await current.locator("summary").click();
  await reply({ phase: "manual", can_manual: false,
    manual: { ...manual, measuring: true, ready: false } });
  await start.click();
  assert.equal(await choose.count(), 0);
  assert(await alignment.getByRole("switch", { name: "空间对齐" }).isDisabled());
  assert(await text("当前操作结束后可切换").isVisible());
  assert(await text("正在准备校准，请放稳设备").isVisible());
  assert(await text("取消校准").isEnabled());
  assert(await sample.isDisabled());
  assert(await text("归零").isDisabled());
  assert(await page.getByRole("button", { name: "X 轴加100 毫米" }).isDisabled());
  await page.evaluate(m => { window.testState.alignment.manual = m; }, manual);
  await text("正在准备校准，请放稳设备").waitFor({ state: "detached" });
  assert.match(await text("归零").getAttribute("data-tooltip"), /回到起点/);
  await checkHelp(page, "手动多点校准", /对准实物.*不共线/);
  assert(await text("添加锚点").isDisabled());
  const x = page.getByLabel("X 轴偏移（毫米）");
  await reply({ manual: { ...manual, offset_mm: [100, 0, 0], ready: false } });
  await page.getByRole("button", { name: "X 轴加100 毫米" }).click();
  assert.equal(await x.inputValue(), "100");
  assert(await sample.isDisabled()); // Agent has not acknowledged this offset.
  assert(await text("移到眼前").isDisabled());
  manual.offset_mm = [105.5, 0, 0];
  await reply({ manual });
  await x.fill("105.5");
  await page.waitForFunction(from => window.calls.slice(from).includes("status"), await page.evaluate(() => window.calls.length));
  assert.equal(await x.inputValue(), "105.5"); // Polls must not overwrite unfinished typing.
  await x.press("Enter");
  manual.offset_mm = [105.5, -10, 0];
  await reply({ manual });
  await page.getByRole("button", { name: "Y 轴减10 毫米" }).click();
  manual.offset_mm = [105.5, -10, 1];
  await reply({ manual });
  await page.getByRole("button", { name: "Z 轴加1 毫米" }).click();
  manual.offset_mm = [0, 0, 0];
  await reply({ manual });
  await text("归零").click();
  assert.equal(await x.inputValue(), "0");
  manual.offset_mm = [95, 5, -2];
  await reply({ manual });
  await text("移到眼前").click();
  assert.equal(await x.inputValue(), "95");
  manual.points.push({ source_m: [0, 0, 0], target_m: [0.095, 0.005, -0.002] });
  await reply({ manual });
  await sample.click();
  await text("采样点 · 1").waitFor();
  assert.equal(await text("应用拟合").count(), 0);
  manual.points.push({ source_m: [1, 0, 0], target_m: [0.097, 0.005, -1] });
  await reply({ manual });
  await sample.click();
  manual.points.push({ source_m: [0, 1, 0], target_m: [0.094, 1.005, 0], error_mm: 1.6 });
  manual.fit = { transform: [0, 0, 1, 0.095, 0, 1, 0, 0.005, -1, 0, 0, -0.002], rms_mm: 1.23, max_mm: 1.57 };
  await reply({ manual });
  await sample.click();
  await text("均方根 1.2 mm").waitFor();
  assert(await text("最大 1.6 mm").isVisible());
  assert(await page.getByText(/偏航90.00°/).isVisible());
  for (const width of [640, 1024]) {
    await page.setViewportSize({ width, height: 560 });
    assert(await page.evaluate(fitsWindow));
  }
  await checkHelp(page, "拟合结果", /立即使用拟合结果.*自动解除手柄锁定/);
  await reply({ manual: { ...manual, fitted: true } });
  await text("应用拟合").click();
  assert(await text("正在确认拟合").isVisible());
  assert(await text("取消校准").isEnabled());
  assert.equal(await sample.count(), 0);
  assert.equal(await text("继续调整").count(), 0);
  assert(await text("添加锚点").isDisabled());
  const fitted = { source: "manual", transform: manual.fit.transform, external: false };
  await refresh({ manual: null, current: fitted, phase: "active", can_manual: true });
  assert.equal(await choose.inputValue(), serial);
  assert(await start.isEnabled());
  assert(await current.getByText("手动校准").isVisible());
  assert(await current.getByText(/偏航90.00°/).isVisible());
  await refresh({ phase: "external", external_active: true, applied: false, catalog_ready: true,
    current: { ...fitted, source: "external", external: true }, can_manual: false, can_add: true });
  assert(await current.getByText("外部校准", { exact: true }).isVisible());
  assert(await page.getByText(/已暂停自动对齐和手动校准/).isVisible());
  assert(await start.isDisabled() && await choose.isDisabled());
  assert(await text("添加锚点").isEnabled());
  await checkHelp(page, "外部偏移", /实测变换.*自动对齐会恢复/);
  await refresh({ phase: "active", external_active: false, applied: true, catalog_ready: false,
    current: fitted, can_manual: true, can_add: false });
  assert(await text("添加锚点").isDisabled());
  await refresh({ phase: "error", message: "锚点档案无法同步" });
  assert(await text("已对齐").isVisible());
  assert(await text("锚点档案无法同步").isVisible());
  assert(await start.isEnabled());
  await refresh({ phase: "active", message: "" });

  // Stale anchor selection or station polls cannot override a manual transform.
  const targets = await page.evaluate(() => window.testState.alignment.targets);
  await refresh({ station_universe: null, targets: [], can_manual: false });
  assert(await start.isDisabled());
  assert(await choose.isDisabled());
  await refresh({ station_universe: "42", targets, can_manual: true });
  assert.equal(await choose.inputValue(), serial);
  assert(await start.isEnabled());
  await refresh({ catalog_ready: true, can_add: true, valid_stations: 1,
    anchors: [{ target, name: "测试", visible: true, saved: true, anchor: "aa", can_delete: true, can_update: true,
      selected: true, stations: 1, live_stations: 1 }] });
  assert.equal(await text("当前使用").count(), 0);
  assert(await text("添加锚点").isEnabled());
  await text("更新锚点").click();
  assert(await page.getByRole("dialog").getByText(/将保存当前变换/).isVisible());
  // A confirmation must not silently save a different source.
  await page.evaluate(value => { window.testState.alignment.current = value; }, { ...previous, source: "external", external: true });
  await text("确认更新").waitFor({ state: "detached", timeout: 2500 });
  await refresh({ current: fitted });
  await text("更新锚点").click();
  await text("确认更新").click();
  await text("添加锚点").click();
  await text("取消操作").click();
  assert.deepEqual(await page.evaluate(() => window.alignmentChanges.slice(-3)), [
    { action: "update", target }, { action: "add" }, { action: "cancel" },
  ]);
  assert.equal(await choose.inputValue(), serial);
  // A tracked physical controller is usable even while hand input is active.
  await choose.selectOption("LHR-INDEX");
  const second = { ...manual, id: id + 1, serial: "LHR-INDEX" };
  await reply({ manual: second, phase: "manual", can_manual: false });
  await start.click();
  assert(await text("添加锚点").isDisabled());
  assert(await text("解除绑定").isDisabled());
  assert.equal(await text("删除锚点").count(), 0);
  assert.equal(await text("更新锚点").count(), 0);
  await reply({ manual: { ...second, points: second.points.slice(0, 2), fit: null } });
  await page.getByRole("button", { name: "删除采样点 2" }).click();
  await text("取消校准").click();
  assert(await sample.isDisabled());
  await reply({ manual: null, phase: "active", can_manual: true });
  await text("确认放弃").click();
  await choose.waitFor();
  assert.equal(await choose.inputValue(), second.serial);
  assert(await current.getByText("手动校准").isVisible());
  assert(await current.getByText(/偏航90.00°/).isVisible());
  await reply({ manual: { ...second, id: id + 2, points: [], fit: null }, phase: "manual" });
  await start.click();
  assert(await text("取消校准").isVisible());
  assert.equal(await text("确认放弃").count(), 0);
  assert(await text("采样点 · 0").isVisible());
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await pollStatus(page);
  assert.equal(await sample.count(), 0);
  assert.equal(await text("手动多点校准").count(), 0);
  assert.deepEqual(await page.evaluate(() => window.manualChanges), [
    { action: "start", serial }, { action: "offset", id, offset_mm: [100, 0, 0] },
    { action: "offset", id, offset_mm: [105.5, 0, 0] }, { action: "offset", id, offset_mm: [105.5, -10, 0] },
    { action: "offset", id, offset_mm: [105.5, -10, 1] }, { action: "offset", id, offset_mm: [0, 0, 0] }, { action: "center", id },
    ...Array(3).fill({ action: "sample", id }), { action: "apply", id },
    { action: "start", serial: second.serial }, { action: "remove", id: second.id, index: 1 },
    { action: "end", id: second.id }, { action: "start", serial: second.serial },
  ]);
}

async function checkAnchorComparison(page, room) {
  const dialog = page.getByRole("dialog", { name: "锚点详细信息" });
  const check = dialog.getByRole("region", { name: /基站比对.*查看时快照/ });
  const inspect = room.getByRole("button", { name: "详细信息" });
  assert.equal(await page.getByText("忽略未绑定的比对").count(), 0);
  const original = await page.evaluate(() => window.testState.alignment);
  for (const count of [0, 1, 2]) {
    const summary = await page.evaluate(n => {
      const state = window.testState.alignment;
      const matrix = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0];
      const labels = ["当前没有基站上报有效位姿，无法比对相对布局。", "只有 1 台共同基站，无法比对相对布局。",
        "2 台共同基站，最大相对偏差 36.0 mm / 0.60°。"];
      const rows = ["LHB-3", "LHB-5", "LHB-4", "LHB-019ABE35"].map((serial, i) => {
        const compared = n === 2 && i < 2;
        const note = i === 3 ? "仅当前房间有记录，锚点未保存这台基站。" :
          i === 2 ? "保存时没有驱动上报的有效位姿。" :
          i >= n ? "当前离线，没有可用的驱动位姿。" :
          compared ? "与 " + (i === 0 ? "LHB-5" : "LHB-3") + " 的相对位置差超限。" : "缺少第二台共同基站。";
        return { serial, note, position_mm: compared ? 36.018 : null, angle_deg: compared ? 0.598 : null,
          exceeded: compared };
      });
      state.stations = rows.map(({ serial }, i) => ({
        serial, connected: i < n, valid: i < n, origin: i === 0, database: matrix, reported: i < n ? matrix : null,
        openhouse_uncertainty_mm: null, database_variance: 0,
      }));
      Object.assign(state, { online_stations: n, valid_stations: n, can_add: n > 0 });
      window.stationCheck = { summary: labels[n], rows };
      Object.assign(state.anchors[0], {
        station_summary: labels[n],
        warning: n === 2 ? "LHB-3 与 LHB-5 的相对位姿偏差为 36.0 mm / 0.60°，位置偏差超过 30 mm。请核对基站和校准。" : "",
      });
      return labels[n];
    }, count);
    await pollStatus(page);
    assert(await room.getByText(summary).isVisible());
    assert.equal(await room.locator(".row-warning").count(), count === 2 ? 1 : 0);
    if (count === 2) {
      assert(await page.getByText("已对齐", { exact: true }).isVisible());
      assert(await room.getByText("当前使用").isVisible());
      assert(await page.getByRole("switch", { name: "空间对齐" }).isEnabled());
      assert.equal(await room.getByRole("button", { name: "重新校准" }).count(), 0);
      const warning = await room.locator(".row-warning").innerText();
      await page.getByText("概览", { exact: true }).click();
      const notice = page.getByRole("alert").filter({ hasText: "对齐仍生效" });
      assert(await notice.isVisible());
      assert.equal(await notice.getAttribute("data-tooltip"), warning.trim());
      await notice.getByText("查看锚点").click();
    }
    await inspect.click();
    await check.getByText(summary).waitFor();
    if (count < 2) {
      assert.equal(await check.getByText("未比对").count(), 4);
      assert.equal(await check.getByText("超限").count(), 0);
      assert(!/mm|°/.test(await check.innerText()));
      assert(await check.getByText(count ? /缺少第二台/ : /当前离线/).first().isVisible());
      await page.keyboard.press("Escape");
    }
  }
  const summary = await page.evaluate(() => window.stationCheck.summary);
  const rows = check.getByRole("listitem");
  assert.equal(await rows.count(), 4);
  assert.equal(await check.getByText("超限", { exact: true }).count(), 2);
  await checkHelp(page, "基站比对", /相对其他共同基站的最大位置和角度偏差/);
  assert.match(await rows.first().innerText(), /相对位置差.*36\.0 mm.*相对角度差.*0\.60°.*与 LHB-5/s);
  assert.match(await rows.nth(1).innerText(), /与 LHB-3/);
  assert.equal(await check.getByText("未比对").count(), 2);
  assert.match(await rows.last().innerText(), /LHB-019ABE35.*仅当前房间有记录/s);
  assert(!/mm|°/.test(await rows.last().innerText()));
  assert(await check.evaluate(el => el.scrollWidth <= el.clientWidth + 1 &&
    [...el.querySelectorAll("li")].every(row => row.scrollWidth <= row.clientWidth + 1)));
  assert.deepEqual(page.viewportSize(), { width: 640, height: 480 });
  assert.deepEqual(await dialog.locator("h3").allTextContents().then(headings =>
    headings.map(h => h.trim().slice(0, 4))), ["基站比对", "基站位姿"]);
  const before = await page.evaluate(() => {
    window.stationCheck.summary = "轮询不应改写快照";
    return window.calls.length;
  });
  await page.waitForFunction(n => window.calls.slice(n).includes("status"), before, { timeout: 2500 });
  assert(await check.getByText(summary).isVisible());
  assert(!(await page.evaluate(n => window.calls.slice(n).includes("alignment_details"), before)));
  // A lost location invalidates the comparison until the user explicitly reopens the dialog.
  await page.evaluate(() => { window.testState.alignment.anchors[0].visible = false; });
  await dialog.getByText("未定位 · 已绑定").waitFor({ timeout: 2500 });
  assert.equal(await check.count(), 0);
  await page.evaluate(() => { window.testState.alignment.anchors[0].visible = true; });
  await dialog.getByText("已定位 · 已绑定").waitFor({ timeout: 2500 });
  assert.equal(await check.count(), 0);
  await page.keyboard.press("Escape");
  await page.evaluate(value => { window.testState.alignment = value; }, original);
  await pollStatus(page);
}

async function checkStations(page) {
  const table = page.getByRole("table", { name: "基站状态" });
  const row = serial => table.getByRole("row").filter({ hasText: serial });
  const first = row("LHB-019ABE35");
  assert(await page.getByText("当前房间 18446744073709551615").isVisible());
  const header = table.getByRole("columnheader", { name: /位置不确定度/ });
  assert.equal(await header.count(), 1);
  assert.match(await header.innerText(), /OpenHouse/);
  assert.equal(await table.getByRole("columnheader").count(), 5);
  assert(await first.getByText("原点").isVisible());
  assert(await first.getByText("已连接").isVisible());
  assert(await first.getByText("待上报").isVisible());
  assert.equal(await first.getByRole("cell").nth(2).innerText(), "—");
  assert(await first.getByText("查看历史").isVisible());
  await checkHelp(page, "基站状态", /仅驱动上报的有效位姿参与比对/);
  assert(await row("LHB-2").getByText("未连接").isVisible());
  assert(await row("LHB-2").getByText("离线").isVisible());
  assert.equal(await row("LHB-2").getByRole("cell").nth(2).innerText(), "—");
  assert.equal(await row("LHB-2").getByRole("button").count(), 0);
  assert.equal(await row("LHB-3").getByText("未知").count(), 2);
  assert.equal(await row("LHB-3").getByRole("cell").nth(2).innerText(), "—");
  assert.equal(await table.getByText("0 mm", { exact: true }).count(), 0);
  const expand = first.getByRole("button");
  await expand.click();
  assert(await table.getByText("历史数据库", { exact: true }).isVisible());
  assert.equal(await table.getByText("当前驱动", { exact: true }).count(), 0);
  await page.evaluate(() => {
    const state = window.testState.alignment;
    state.valid_stations = 1;
    state.can_add = true;
    state.anchors[1].can_update = true;
    Object.assign(state.stations[0], { valid: true, reported: [0, 0, 1, 0, 0, 1, 0, 0, -1, 0, 0, 0],
      standing: [1, 0, 0, -2.25, 0, 1, 0, 1.5, 0, 0, 1, 0.125] });
  });
  await table.getByText("当前驱动", { exact: true }).waitFor({ timeout: 2500 });
  assert.equal(await first.getByRole("cell").nth(2).innerText(), "0.125 mm");
  assert(await first.getByText("有效", { exact: true }).isVisible());
  assert.match(await table.locator("summary").first().innerText(), /SteamVR 站姿.*-2\.250.*1\.500.*0\.125/s);
  assert(await table.getByText(/SteamVR 实际回读.*位置（米）.*内旋（度）/).isVisible());
  assert(await table.getByText(/Lighthouse 原始空间/).isVisible());
  const pose = table.locator("summary").filter({ hasText: "驱动" });
  assert.match(await pose.innerText(), /偏航\s*90\.00°/);
  assert.match(await table.locator("summary").filter({ hasText: "历史数据库" }).innerText(), /1\.250.*-1\.500/s);
  await pose.click();
  assert.deepEqual(page.viewportSize(), { width: 640, height: 480 });
  assert(await table.evaluate(t => t.scrollWidth <= t.clientWidth + 1 &&
    [...t.querySelectorAll("summary")].every(row => row.scrollWidth <= row.clientWidth + 1)));
  // An actual zero differs from an unavailable value. Polling keeps rows open.
  await page.evaluate(() => {
    window.testState.alignment.stations[0].openhouse_uncertainty_mm = 0;
  });
  await first.getByText("0 mm", { exact: true }).waitFor({ timeout: 2500 });
  assert(await table.locator("details[open] pre").isVisible());
  // An offline station keeps its historical coordinates, never its live pose or uncertainty.
  await page.evaluate(() => {
    const state = window.testState.alignment;
    Object.assign(state, { station_source: "openhouse", online_stations: 0, valid_stations: 0 });
    Object.assign(state.stations[0], { connected: false, valid: false });
  });
  await first.getByText("离线").waitFor({ timeout: 2500 });
  assert.equal(await table.getByText("SteamVR 站姿", { exact: true }).count(), 0);
  assert(await first.getByText("原点").isVisible());
  assert(await table.getByText("历史数据库", { exact: true }).isVisible());
  assert.equal(await table.getByText("当前驱动", { exact: true }).count(), 0);
  assert.match(await header.innerText(), /OpenHouse/);
  assert.equal(await first.getByRole("cell").nth(2).innerText(), "—");
  assert.equal(await first.getByRole("cell").nth(2).getAttribute("data-tooltip"), null);
  // Even a valid pose cannot turn a missing OpenHouse estimate into a database value.
  await page.evaluate(() => {
    const state = window.testState.alignment;
    Object.assign(state, { online_stations: 1, valid_stations: 1 });
    Object.assign(state.stations[0], { connected: true, valid: true, openhouse_uncertainty_mm: null });
  });
  await first.getByText("未提供").waitFor({ timeout: 2500 });
  assert.match(await header.innerText(), /OpenHouse/);
  await page.evaluate(() => {
    const state = window.testState.alignment;
    state.station_source = "database";
    state.stations[0].openhouse_uncertainty_mm = 12.3;
  });
  await first.getByText("约 0 mm", { exact: true }).waitFor({ timeout: 2500 });
  assert.equal(await header.count(), 1);
  assert.match(await header.innerText(), /数据库历史参考/);
  assert(await page.getByText(/历史估值仅供参考，无法确认当前精度/).isVisible());
  await checkHelp(page, "历史不确定度", /历史方差估算，不代表当前精度.*平方米.*尚未确认/);
  const estimate = row("LHB-2").getByRole("cell").nth(2);
  assert.equal(await estimate.innerText(), "—");
  assert.equal(await estimate.getAttribute("data-tooltip"), null);
  assert.equal(await row("LHB-3").getByRole("cell").nth(2).innerText(), "—");
  await page.evaluate(() => { window.testState.alignment.stations[0].database_variance = 0.0000240486934; });
  await first.getByText("约 4.904 mm").waitFor({ timeout: 2500 });
  assert.match(await first.getByRole("cell").nth(2).getAttribute("data-tooltip"), /历史方差原值.*0\.0000240486934/);
  assert(await table.evaluate(t => t.scrollWidth <= t.clientWidth + 1));
  // A stale list must disappear as soon as the active room is unknown.
  await page.evaluate(() => { window.testState.alignment.station_universe = null; });
  await table.waitFor({ state: "detached", timeout: 2500 });
  assert.equal(await page.getByText(/LHB-019ABE35|当前基站在线/).count(), 0);
  assert(await page.getByText(/等待 Lighthouse 设备上线并识别当前房间/).isVisible());
  await page.evaluate(() => { window.testState.alignment.station_universe = "37"; });
  await page.getByText("当前房间 37", { exact: true }).waitFor({ timeout: 2500 });
  assert.equal(await table.locator("summary").count(), 0);
}

async function checkCachedAnchors(page, text, room) {
  // SteamVR can still supply live station information after the headset leaves.
  assert(await page.getByRole("table", { name: "基站状态" }).isVisible());
  await page.evaluate(() => {
    window.testState.phase = "listening";
    const state = window.testState.alignment;
    Object.assign(state, { cached: true, saved: 1, catalog_ready: false, phase: "waiting", can_cancel: true });
    Object.assign(state.anchors[0], {
      saved: true, name: "缓存客厅", selected: true, visible: true, warning: "已过期的警告",
      can_update: true, can_delete: true, can_preview: true, station_summary: "已过期的比对",
    });
    Object.assign(window.testState.stream, { server_pid: null, private_steamvr: null });
  });
  await pollStatus(page);
  await text("上次同步 · 只读").waitFor();
  assert.equal(await text("基站状态").count(), 0);
  for (const label of ["已过期的警告", "已过期的比对", "当前使用", "已定位", "删除锚点", "更新锚点", "取消操作", "在头显中预览"]) {
    assert.equal(await text(label).count(), 0);
  }
  assert(await text("添加锚点").isDisabled());
  assert(await room.getByRole("button", { name: "重命名" }).isDisabled());
  assert(await text("解除绑定").isDisabled());
  const inspect = room.getByRole("button", { name: "详细信息" });
  await inspect.click();
  const dialog = page.getByRole("dialog");
  await dialog.getByText("上次同步 · 只读 · 已绑定").waitFor();
  assert.equal(await dialog.getByRole("heading", { name: /基站比对/ }).count(), 0);
  assert.equal(await dialog.getByText("基站 → 锚点", { exact: true }).count(), 4);
  await page.keyboard.press("Escape");
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    // A new connection must not edit cached entries even if other flags allow it.
    Object.assign(window.testState.alignment, { phase: "syncing", catalog_ready: true });
  });
  await pollStatus(page);
  assert(await inspect.isEnabled());
  assert(await text("解除绑定").isDisabled());
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { phase: "ready", can_cancel: false, can_add: true });
  });
  await pollStatus(page);
  assert(await text("添加锚点").isDisabled());
  assert(await text("解除绑定").isDisabled());
  assert.equal(await text("在头显中预览").count(), 0);
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { cached: false, saved: 0, anchors: [] });
  });
  await pollStatus(page);
  await text("共 0 个 · 已绑定 0 · 已定位 0").waitFor();
  assert.equal(await text("上次同步 · 只读").count(), 0);
  assert.equal(await room.count(), 0);
}

async function checkAnchorDetails(page, room) {
  const dialog = page.getByRole("dialog", { name: "锚点详细信息" });
  const open = room.getByRole("button", { name: "详细信息" });
  await open.click();
  await dialog.getByText("0a36fd28-fcac-4314-a08b-4e65ab76caf0").waitFor();
  assert(await dialog.getByText("calibration_v2").isVisible());
  assert(await dialog.getByText("修订号 17").isVisible());
  assert(await dialog.getByText("未定位 · 已绑定").isVisible());
  assert(await dialog.getByText("LHB-3").isVisible());
  assert(await dialog.getByText("LHB-5").isVisible());
  const matrix = dialog.locator("details").first();
  const coordinates = await matrix.locator("summary").innerText();
  assert.match(coordinates, /-9\.010.*2\.123.*0\.187/s);
  assert.match(coordinates, /偏航\s*90\.00°.*俯仰\s*0\.00°.*滚转\s*0\.00°/s);
  assert(await dialog.getByText(/Y-X-Z 内旋/).isVisible());
  assert(await dialog.getByText(/滚转合并到偏航/).isVisible());
  const previews = dialog.locator("summary");
  assert.equal(await previews.count(), 4);
  assert.equal(await dialog.locator("details[open]").count(), 0);
  assert.match(await previews.last().innerText(), /偏航\s*-180\.00°.*滚转\s*-180\.00°/s);
  assert(!(await previews.nth(1).innerText()).includes("-0.000"));
  assert.deepEqual(page.viewportSize(), { width: 640, height: 480 });
  assert(await previews.evaluateAll(rows => rows.every(row => row.scrollWidth <= row.clientWidth + 1)));
  await matrix.locator("summary").click();
  assert(await matrix.locator("pre").isVisible());
  const driver = previews.nth(1).locator("..");
  await driver.locator("summary").click();
  const raw = await driver.locator("pre").innerText();
  assert(raw.includes("0.0000123456789"));
  assert.equal(raw.split("\n").length, 3);
  assert.equal(raw.trim().split(/\s+/).length, 12);
  assert(await dialog.evaluate(d => d.scrollWidth <= d.clientWidth + 1 &&
    [...d.querySelectorAll("*")].some(e => e.scrollHeight > e.clientHeight && getComputedStyle(e).overflowY === "auto")));
  const before = await page.evaluate(() => window.calls.length);
  await page.waitForFunction(n => window.calls.slice(n).includes("status"), before, { timeout: 2500 });
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "alignment_details").length), 1);
  assert(await driver.locator("pre").isVisible());
  await dialog.getByRole("button", { name: "关闭详细信息" }).click();
  await page.evaluate(() => { window.stationPoseProfile = { center: [0.01954, -0.00004, 0.45] }; });
  await open.click();
  await dialog.getByText("calibration_v2").waitFor();
  assert(await dialog.getByText("校准中心").isVisible());
  assert.match(await dialog.locator(".center").innerText(), /X 0\.020.*Y 0\.000.*Z 0\.450/s);
  assert.equal(await dialog.getByText(/房间编号|原点基站|历史数据库|保存时驱动|Lighthouse → 锚点/).count(), 0);
  await checkHelp(page, "基站位姿", /多台匹配时联合计算/);
  const stationPoses = dialog.locator("details").filter({ hasText: "基站 → 锚点" });
  assert.equal(await stationPoses.count(), 2);
  const sample = stationPoses.first();
  assert.match(await sample.locator("summary").innerText(), /-1\.230.*2\.346.*0\.187.*偏航\s*90\.00°/s);
  assert.equal(await dialog.locator("details[open]").count(), 0);
  await sample.locator("summary").click();
  assert.match(await sample.locator("pre").innerText(), /2\.3456/);
  assert(await dialog.evaluate(d => d.scrollWidth <= d.clientWidth + 1));
  await page.keyboard.press("Escape");
  await page.evaluate(() => { window.stationPoseProfile.center = null; });
  await open.click();
  await dialog.getByText("calibration_v2").waitFor();
  assert.equal(await dialog.locator(".center").innerText(), "未记录");
  await page.keyboard.press("Escape");
  await page.evaluate(() => { window.stationPoseProfile = null; window.mismatchedTarget = true; });
  await open.click();
  await dialog.getByText(/锚点已变化/).waitFor();
  assert.equal(await dialog.getByText("LHB-3").count(), 0);
  await page.keyboard.press("Escape");
  await page.evaluate(() => { window.mismatchedTarget = false; });
}

async function checkFusionPresets(page, text) {
  const select = page.getByRole("combobox", { name: "手柄自动融合" });
  const refresh = () => pollStatus(page);
  // A previously disabled user opens the panel before starting SteamVR.
  await page.evaluate(() => {
    window.testState.fusion_preset = "off";
    window.testState.fusion_presets = [
      { id: "fixture", name: "本机手柄" }, { id: "wand", name: "另一种手柄" },
    ];
    window.testState.stream.fusion_preset = null;
    window.testState.stream.index_fusion = null;
  });
  await refresh();
  await select.waitFor();
  assert.equal(await page.getByRole("switch", { name: "手柄自动融合" }).count(), 0);
  assert.deepEqual(await select.locator("option").allTextContents(), ["关闭", "自动识别", "本机手柄", "另一种手柄"]);
  assert.equal(await select.inputValue(), "off");
  assert.equal(await page.evaluate(() => window.calls.includes("set_fusion_preset")), false);
  await checkHelp(page, "手柄自动融合", /只匹配该型号.*自动识别.*学习未知手柄/);
  await page.evaluate(() => { window.rejectFusion = true; });
  await select.selectOption("wand");
  await text("无法保存手柄预设。").waitFor();
  assert.equal(await select.inputValue(), "off");
  await page.evaluate(() => { window.rejectFusion = false; });
  await select.selectOption("fixture");
  await text("无法保存手柄预设。").waitFor({ state: "detached" });
  assert.equal(await page.evaluate(() => window.testState.fusion_preset), "fixture");
  await page.evaluate(() => {
    window.testState.stream.fusion_preset = "fixture";
    window.testState.stream.index_fusion = ["preset", "unavailable"];
    window.testState.stream.fusion_sources = [2, 1];
  });
  await refresh();
  await page.getByText(/本次启动 · 本机手柄.*左手已启用手柄预设.*右手预设已不可用/).waitFor();
  const live = page.getByRole("status", { name: "当前输入来源" });
  await live.getByText("左手 · 实体手柄").waitFor();
  assert.equal(await live.getByText(/右手/).count(), 0);
  await select.selectOption("wand");
  await page.getByText(/本次启动 · 本机手柄.*下次启动将使用「另一种手柄」/).waitFor();
  assert.equal(await select.inputValue(), "wand");
  await page.evaluate(() => { window.testState.fusion_presets = []; });
  await refresh();
  await page.getByText(/已保存的预设在本机不可用/).waitFor();
  assert.equal(await select.inputValue(), "wand");
  assert(await select.locator("option[value=wand]").isDisabled());
  assert.deepEqual(await select.locator("option").allTextContents(), ["关闭", "自动识别", "不可用（wand）"]);
  await select.selectOption("auto");
  await page.getByText(/下次启动将使用「自动识别」/).waitFor();
  assert.equal(await select.inputValue(), "auto");
  assert(await select.evaluate(el => el.getBoundingClientRect().right <= innerWidth));
  await page.evaluate(() => { window.testState.private_steamvr = true; });
  await refresh();
  await page.getByText(/请先在「设置」关闭私有/).waitFor();
  assert(await select.locator("option[value=auto]").isDisabled());
  await select.selectOption("off");
  await page.getByText(/下次启动将关闭融合/).waitFor();
  assert(await select.isDisabled());
  assert.equal(await select.inputValue(), "off");
  await page.evaluate(() => { window.testState.private_steamvr = false; });
  await refresh();
}

async function checkHeadsetSetup(page, text) {
  const switchFor = name => page.getByRole("switch", { name, exact: true });
  const passthrough = switchFor("透视");
  const arms = switchFor("手臂透视");
  const overlay = switchFor("排除浮窗");
  const projection = switchFor("透视投影");
  const vrchat = switchFor("同步透视挡位到 VRChat");
  const home = switchFor("接管返回主菜单");
  const back = page.getByRole("button", { name: "返回", exact: true });
  const armWarning = page.locator(".arm-alert");
  const mismatch = page.locator("#arms-requirements");
  const jump = text("查看透视设置");
  const configure = page.getByRole("button", { name: "通过 ADB 开启" });
  const addPower = page.getByRole("button", { name: "通过 ADB 加入白名单" });
  const powerNote = page.locator("#dial-setup-note");
  const powerReady = text("「PSVRP 头显输入」已加入电池优化白名单。");
  const refresh = () => pollStatus(page);
  const report = async changes => {
    await page.evaluate(value => Object.assign(window.testState.stream.headset_input, value), changes);
    await refresh();
  };
  const changes = () => page.evaluate(() => window.headsetChanges);
  await text("设置").click();
  assert.equal(await page.locator("#headset-settings").count(), 0);
  await text("环境").click();
  await page.evaluate(() => {
    window.testState.headset_setup = {
      can_configure: true, busy: false, arm_sync_busy: false, arm_sync_pending: false,
      error: null, arm_sync_error: null, message: null,
    };
    window.testState.stream.passthrough_supported = true;
    window.testState.stream.headset_input = {
      live: true, settings: 0, allow_input: true, accessibility: false,
      service_bound: false, can_open_by_app: true, mask_enabled: null, home: false, passthrough: false,
      arm_supported: true, arm_unavailable: false, arm_active: false,
      focused: true, authorized: false, bound: false, rotating: false, pending: false, failed: false,
      paused: false, navigation: false, intercept: 0, held: 0, events: 0, presses: 0,
    };
  });
  await refresh();
  await passthrough.click();
  const notice = page.getByRole("dialog", { name: "透视", exact: true });
  await notice.waitFor();
  assert.match(await notice.innerText(), /着色器.*异常退出/);
  await notice.getByText("知道了").click();
  assert(await passthrough.isChecked());
  assert.equal(await text("环境").getAttribute("aria-current"), "page");
  await arms.click();
  assert(await arms.isChecked());
  assert.match(await mismatch.innerText(), /正在同步/);
  await report({ can_open_by_app: null });
  assert.match(await mismatch.innerText(), /尚未确认/);
  assert.equal(await page.locator("#arms-requirements.warning").count(), 0);
  assert.equal(await page.getByLabel("手臂透视提醒").count(), 0);
  await report({ can_open_by_app: false, mask_enabled: false });
  assert.match(await mismatch.innerText(), /正在同步/);
  await page.evaluate(() => { window.testState.headset_setup.arm_sync_needs_adb = true; });
  await refresh();
  assert.match(await mismatch.innerText(), /连接 ADB 同步手臂透视/);
  assert.match(await mismatch.getAttribute("data-tooltip"), /与电脑设置不一致.*ADB.*无法修改/);
  await checkHelp(page, "手臂透视", /关闭透视总开关或结束串流后恢复原值/);
  assert.equal(await page.getByText(/debug\.pxr\.seg\.mask/).count(), 0);
  assert.equal(await page.getByRole("button", { name: /立即应用|前往头显配置/ }).count(), 0);
  await text("概览").click();
  assert.match(await armWarning.innerText(), /连接 ADB 同步手臂透视/);
  assert.match(await armWarning.getAttribute("data-tooltip"), /与电脑设置不一致.*ADB.*无法修改/);
  await jump.click();
  await mismatch.waitFor();
  assert.equal(await page.evaluate(() => document.activeElement.id), "passthrough-title");
  assert.equal(await back.count(), 0);
  await page.evaluate(() => Object.assign(window.testState.headset_setup, {
    can_configure: false, arm_sync_needs_adb: false,
  }));
  await refresh();
  assert.match(await mismatch.innerText(), /未匹配到头显/);
  assert.match(await mismatch.getAttribute("data-tooltip"), /无法匹配头显.*重新连接串流/);
  await text("输入").click();
  await page.getByText(/无法匹配头显.*重新连接串流后再通过 ADB 开启无障碍服务/).waitFor();
  assert.equal(await configure.count(), 0);
  await page.evaluate(() => { window.testState.headset_setup.can_configure = true; });
  await refresh();
  await configure.waitFor();
  assert.match(await powerNote.innerText(), /安装「PSVRP 头显输入」.*无障碍服务.*开启时仅将输入组件加入电池优化白名单.*待机耗电/s);
  assert.equal(await addPower.count(), 0);
  await report({ power_allowlisted: true });
  assert.equal(await powerReady.count(), 0);
  assert(await configure.isEnabled());
  assert.doesNotMatch(await powerNote.innerText(), /加入电池优化白名单/);
  await report({ power_allowlisted: false });
  assert.equal(await powerReady.count(), 0);
  assert(await home.isEnabled());
  assert.deepEqual(await changes(), [
    ["set_passthrough", { enabled: true, arms: false, protect_overlay: false, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: false, projection_correction: false, vrchat_osc: false }],
  ]);
  await configure.click();
  await text("正在开启…").waitFor();
  await page.evaluate(() => Object.assign(window.testState.headset_setup, {
    busy: false, can_configure: true, message: "已发送配置，等待头显确认。",
  }));
  await text("已发送配置，等待头显确认。").waitFor();
  assert.deepEqual((await changes()).slice(2), [["configure_headset", {}]]);
  await page.evaluate(() => Object.assign(window.testState.headset_setup, { message: null, error: "未找到对应头显。" }));
  await refresh();
  await text("未找到对应头显。").waitFor();
  await page.evaluate(() => { window.testState.headset_setup.error = null; });
  await report({ can_open_by_app: false, mask_enabled: true });
  await text("概览").click();
  assert.equal(await armWarning.count(), 0); // Accessibility can still be off.
  await text("输入").click();
  // The headset may confirm the grant without reporting its power setting.
  await page.evaluate(() => {
    delete window.testState.stream.headset_input.power_allowlisted;
    window.testState.headset_setup.message = "无障碍已授权，头显未回报电池优化状态。";
  });
  await report({ accessibility: true, authorized: true, service_bound: false });
  assert.equal(await configure.count(), 0);
  await text("无障碍服务已授权，正在等待服务绑定。").waitFor();
  await text("无障碍已授权，头显未回报电池优化状态。").waitFor();
  assert.equal(await addPower.count(), 0);
  assert.equal(await powerReady.count(), 0);
  await page.evaluate(() => { window.testState.headset_setup.message = null; });
  await report({ power_allowlisted: null });
  assert.equal(await addPower.count(), 0);
  assert.equal(await powerReady.count(), 0);
  // Already authorized users can add the missing exception independently of service binding.
  await page.evaluate(() => { window.testState.headset_setup.can_configure = false; });
  await report({ power_allowlisted: false });
  await page.getByText(/无法匹配头显.*通过 ADB 加入电池优化白名单/).waitFor();
  assert.equal(await addPower.count(), 0);
  await page.evaluate(() => { window.testState.headset_setup.can_configure = true; });
  await refresh();
  await addPower.waitFor();
  assert.equal(await configure.count(), 0);
  assert.match(await powerNote.innerText(), /将「PSVRP 头显输入」加入电池优化白名单.*待机耗电/);
  await addPower.click();
  assert(await text("正在加入…").isDisabled());
  assert.deepEqual((await changes()).slice(3), [["configure_headset", {}]]);
  await page.evaluate(() => Object.assign(window.testState.headset_setup, {
    busy: false, can_configure: true, error: "无法加入电池优化白名单。",
  }));
  await refresh();
  await text("无法加入电池优化白名单。").waitFor();
  assert(await text("无障碍服务已授权，正在等待服务绑定。").isVisible());
  assert(await addPower.isEnabled());
  await page.evaluate(() => Object.assign(window.testState.headset_setup, {
    error: null, message: "头显已确认配置。",
  }));
  await report({ power_allowlisted: true });
  assert.equal(await powerReady.count(), 0);
  assert.equal(await addPower.count(), 0);
  assert.equal(await text("头显已确认配置。").count(), 0);
  assert(await text("无障碍服务已授权，正在等待服务绑定。").isVisible());
  await page.evaluate(() => { window.testState.headset_setup.message = null; });
  await text("环境").click();
  await checkHelp(page, "手臂透视", /debug\.pxr\.seg\.mask\.canopenbyapp=0\s+debug\.pxr\.seg\.mask\.enable=1\s+单独关闭时只将 enable 设为 0/);
  await checkHelp(page, "排除浮窗", /SteamVR 单独合成的浮窗和菜单.*游戏画面.*100% 后再拧约 1\/10 圈.*反向拧先恢复浮窗/);
  await passthrough.click();
  await overlay.click();
  assert(await arms.isChecked());
  assert(await overlay.isChecked());
  assert(!(await passthrough.isChecked()));
  await report({ mask_enabled: false });
  assert.equal(await mismatch.count(), 0);
  await text("概览").click();
  assert.equal(await armWarning.count(), 0);
  await text("环境").click();
  await page.evaluate(() => { window.testState.headset_setup.arm_sync_error = "无法恢复原有手臂设置。"; });
  await refresh();
  await text("无法恢复原有手臂设置。").waitFor();
  await page.evaluate(() => { window.testState.headset_setup.arm_sync_error = null; });
  await report({ mask_enabled: true });
  await page.evaluate(() => { window.rejectPassthrough = true; });
  await passthrough.click();
  await text("无法保存透视设置。").waitFor();
  assert(!(await passthrough.isChecked()));
  await page.evaluate(() => { window.rejectPassthrough = false; });
  await passthrough.click();
  assert(await passthrough.isChecked());
  await text("当前为全虚拟画面").waitFor();
  await text("输入").click();
  assert.equal(await text("前往「环境 → 透视」").count(), 0);
  await text("环境").click();
  await report({ passthrough: true, arm_active: true });
  await text("手臂透视已生效").waitFor();
  await report({ arm_active: false, arm_unavailable: true });
  await text("当前无法使用手臂透视").waitFor();
  await checkHelp(page, "手臂透视", /无法使用手臂透视，仍可使用全景透视/);
  await text("概览").click();
  assert.match(await armWarning.innerText(), /无法使用手臂透视/);
  await text("环境").click();
  assert.equal(await page.getByText(/不支持排除浮窗/).count(), 0);
  await report({ arm_supported: false, mask_enabled: false });
  await page.getByText(/不支持排除浮窗/).waitFor();
  await page.evaluate(() => {
    window.savedInput = window.testState.stream.headset_input;
    delete window.testState.stream.headset_input;
    window.testState.stream.passthrough_supported = false;
  });
  await refresh();
  await page.getByText(/当前头显应用不支持透视/).waitFor();
  assert.equal(await text("等待头显回报画面状态").count(), 0);
  await page.evaluate(() => {
    window.testState.stream.headset_input = window.savedInput;
    window.testState.stream.passthrough_supported = true;
  });
  await refresh();
  assert(await passthrough.isChecked());
  await overlay.click(); // A lost prerequisite must not block suboption edits.
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await refresh();
  await arms.click();
  assert(!(await arms.isChecked()));
  await passthrough.click();
  assert(!(await passthrough.isChecked()));
  await overlay.click();
  await passthrough.click();
  assert(await passthrough.isChecked());
  await arms.click();
  assert(await arms.isChecked());
  assert.equal(await page.getByText(/请先连接头显|不支持排除浮窗|无法使用手臂透视/).count(), 0);
  await text("概览").click();
  assert.equal(await armWarning.count(), 0);
  assert.deepEqual((await changes()).slice(4), [
    ["set_passthrough", { enabled: false, arms: true, protect_overlay: false, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: false, arms: true, protect_overlay: true, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: true, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: true, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: false, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: true, arms: false, protect_overlay: false, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: false, arms: false, protect_overlay: false, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: false, arms: false, protect_overlay: true, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: true, arms: false, protect_overlay: true, projection_correction: false, vrchat_osc: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: true, projection_correction: false, vrchat_osc: false }],
  ]);
  await page.evaluate(() => { window.testState.phase = "streaming"; });
  await page.evaluate(() => { window.testState.headset_setup.arm_sync_needs_adb = true; });
  await report({ arm_supported: true, arm_unavailable: false, mask_enabled: false });
  await armWarning.waitFor();
  await report({ mask_enabled: true, allow_input: true, accessibility: true, authorized: true,
    service_bound: true, bound: true, passthrough: false });
  await armWarning.waitFor({ state: "detached" });
  // Turning arms off while headset mask_enabled=true prompts disable, hides while syncing, and clears once confirmed.
  await text("环境").click();
  await arms.click();
  assert(!(await arms.isChecked()));
  assert.match(await mismatch.getAttribute("data-tooltip"), /ADB.*无法修改/);
  await text("概览").click();
  assert.match(await armWarning.innerText(), /连接 ADB 同步手臂透视/);
  assert.match(await armWarning.getAttribute("data-tooltip"), /ADB.*无法修改/);
  await page.evaluate(() => Object.assign(window.testState.headset_setup, {
    arm_sync_busy: true, arm_sync_error: null, arm_sync_needs_adb: false,
  }));
  await refresh();
  await armWarning.waitFor({ state: "detached" });
  await text("环境").click();
  await text("正在通过 ADB 同步…").waitFor();
  await page.evaluate(() => Object.assign(window.testState.headset_setup, { arm_sync_busy: false, arm_sync_pending: true }));
  await refresh();
  await text("等待头显确认…").waitFor();
  await page.evaluate(() => Object.assign(window.testState.headset_setup, { arm_sync_error: "请在头显中允许 USB 调试。" }));
  await refresh();
  await text("请在头显中允许 USB 调试。").waitFor();
  assert.equal(await text("等待头显确认…").count(), 0);
  await page.evaluate(() => Object.assign(window.testState.headset_setup, { arm_sync_pending: false, arm_sync_error: null }));
  await report({ mask_enabled: false });
  assert.equal(await mismatch.count(), 0);
  // Projection is manual even with passthrough off and an old or absent headset.
  const driver = async mode => {
    await page.evaluate(value => { window.testState.stream.projection_mode = value; }, mode);
    await refresh();
  };
  assert(!(await projection.isChecked()));
  await checkHelp(page, "透视投影", /^开启后，虚拟画面将与透视画面对齐。$/);
  await passthrough.click();
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await driver(null);
  assert(!(await vrchat.isChecked()));
  await vrchat.click();
  assert(await vrchat.isChecked());
  assert.equal((await changes()).at(-1)[1].vrchat_osc, true);
  await projection.click();
  assert(await projection.isChecked());
  assert.deepEqual((await changes()).at(-1), ["set_passthrough", {
    enabled: false, arms: false, protect_overlay: true, projection_correction: true, vrchat_osc: true,
  }]);
  await text("已选透视投影，等待驱动回报。").waitFor();
  await page.evaluate(() => { window.testState.phase = "streaming"; });
  await report({ live: false });
  await driver("native");
  await text("已选透视投影，驱动正在使用头显原始投影。").waitFor();
  await driver("unavailable");
  await text("透视投影不可用，驱动正在使用头显原始投影。").waitFor();
  assert(await projection.isChecked());
  await driver("calibrated");
  await text("驱动正在使用透视投影。").waitFor();
  await passthrough.click();
  await report({ live: true, passthrough: true });
  assert(await projection.isChecked());
  await report({ passthrough: false });
  await text("驱动正在使用透视投影。").waitFor();
  await projection.click();
  await text("已选头显原始投影，驱动正在使用透视投影。").waitFor();
  await driver("native");
  await text("驱动正在使用头显原始投影。").waitFor();
  assert(await overlay.isChecked());
  assert(!(await arms.isChecked()));
  await text("输入").click();
  await checkHelp(page, "接管返回主菜单", /返回主菜单弹窗.*主菜单图标.*长按旋钮 3 秒/);
  await home.click();
  await text("正在同步到头显…").waitFor();
  assert(await home.isChecked());
  assert(await home.isEnabled());
  await report({ pending: false, home: true, navigation: true });
  await text("正在屏蔽返回主菜单。").waitFor();
  assert(await home.isChecked());
  assert.equal(await page.evaluate(() => window.testState.stream.headset_input.settings), 0);
  await text("已拦截系统菜单").waitFor();
  await page.locator(".capture").getByText(/长按旋钮 3 秒/).waitFor();
  await home.click();
  await report({ pending: false, home: false, navigation: false });
  assert(!(await home.isChecked()));
  assert.deepEqual((await changes()).slice(-2), [
    ["set_home_capture", { enabled: true }], ["set_home_capture", { enabled: false }],
  ]);
  const rebind = page.getByRole("button", { name: "通过 ADB 重新绑定" });
  const previous = (await changes()).length;
  await report({ service_bound: false, bound: false });
  assert.equal(await rebind.count(), 0); // Older desktop core has no command.
  await page.evaluate(() => { window.testState.headset_setup.rebind = false; });
  await report({ service_bound: null });
  assert.equal(await rebind.count(), 0);
  await report({ service_bound: false, authorized: false, accessibility: false });
  assert.equal(await rebind.count(), 0);
  await report({ authorized: true, accessibility: true, power_allowlisted: true });
  await rebind.waitFor();
  assert.equal((await changes()).length, previous);
  assert(await page.evaluate(fitsWindow));
  await rebind.click();
  await text("正在等待头显确认输入服务绑定。").waitFor();
  await report({ authorized: false, accessibility: false });
  assert.equal(await configure.count(), 0); // Temporary release cannot trigger a fresh grant.
  assert.equal(await rebind.count(), 0);
  await page.evaluate(() => Object.assign(window.testState.headset_setup, {
    busy: false, can_configure: true, message: null, error: "未连接 ADB，请检查连接。",
  }));
  await report({ authorized: true, accessibility: true });
  await text("未连接 ADB，请检查连接。").waitFor();
  assert(await rebind.isEnabled());
  await page.evaluate(() => Object.assign(window.testState.headset_setup, {
    error: null, message: "头显已确认输入服务重新绑定。",
  }));
  await report({ service_bound: true, bound: true });
  await text("头显已确认输入服务重新绑定。").waitFor();
  assert.equal(await rebind.count(), 0);
  assert.deepEqual((await changes()).slice(previous), [["rebind_headset", {}]]);
  await page.evaluate(() => Object.assign(window.testState.headset_setup, { rebind: false, message: null }));
  assert(await page.evaluate(fitsWindow));
}

async function checkFace(page, text) {
  const section = page.getByRole("region", { name: "面部追踪", exact: true });
  assert.equal(await section.count(), 0); // Older core
  const defaults = {
    enabled: false, output: "vrchat", direct_gaze: true, gain_x: 100, gain_up: 100, gain_down: 100,
    pitch_offset: 0, yaw_offset: 0, jaw_gain: 100, smile_gain: 100, wink_latch: true, smoothing_ms: 0,
  };
  const old = await page.evaluate(settings => {
    const before = structuredClone(window.testState);
    window.testState.face = {
      settings, state: "off", route: "none", upper: false, lower: false, gaze: false,
      face_active: null, eye_active: null,
    };
    window.faceSample = { blob: Array(102).fill(0), pitch: -1.5, yaw: 8.2 };
    Object.assign(window.faceSample.blob, { 9: 255, 32: 123, 36: 128, 71: 204 });
    return before;
  }, defaults);
  await pollStatus(page);
  const enabled = section.getByRole("switch", { name: "面部追踪", exact: true });
  const gaze = section.getByRole("switch", { name: "独立视线" });
  const output = section.getByRole("combobox", { name: "面捕输出" });
  const expand = section.getByRole("button", { name: "校准与预览" });
  const saved = () => page.evaluate(() => window.testState.face.settings);
  const previewCount = () => page.evaluate(() => window.calls.filter(c => c === "face_preview").length);
  await enabled.waitFor();
  assert(!(await enabled.isChecked()));
  assert.deepEqual(await output.locator("option").allTextContents(), ["暂停输出", "输出到 VRChat", "输出到 VRCFT"]);
  assert.equal(await output.inputValue(), "vrchat");
  assert(await gaze.isChecked());
  await checkHelp(page, "面部追踪", /头显系统提示.*面部追踪、录音和眼动权限.*麦克风回传需单独开启/);
  await output.selectOption("paused");
  await enabled.click();
  await section.getByText(/更新电脑和头显应用.*从头显连接页重新连接/).waitFor();
  assert.deepEqual(await saved(), { ...defaults, enabled: true, output: "paused" });
  await page.evaluate(() => Object.assign(window.testState.face, {
    state: "tracking", gaze: true, lower: true, upper: true,
  }));
  await section.getByText(/已暂停输出，仍在采集/).waitFor();
  assert.equal(await previewCount(), 0);
  await expand.click();
  const preview = section.getByRole("figure");
  await preview.scrollIntoViewIfNeeded();
  await preview.getByText("水平 8.2° · 垂直 -1.5°").waitFor();
  await preview.getByText("张嘴 50% · 微笑 40%").waitFor();
  assert(await page.evaluate(fitsWindow));
  const angle = section.getByRole("slider", { name: "垂直偏移" });
  await angle.press("ArrowLeft");
  await section.getByText("-0.1°").waitFor();
  assert.equal((await saved()).pitch_offset, -1);
  await section.getByRole("switch", { name: "单眼眨眼保持" }).click();
  assert.equal((await saved()).wink_latch, false);
  await section.getByRole("button", { name: "恢复校准" }).click();
  assert.deepEqual(await saved(), { ...defaults, enabled: true, output: "paused" });
  await output.selectOption("vrchat");
  await section.getByText(/发送原生面捕/).waitFor();
  await page.evaluate(() => { window.rejectFace = true; });
  await gaze.click();
  await section.getByRole("alert").waitFor();
  assert(await gaze.isChecked());
  await page.evaluate(() => { window.rejectFace = false; });
  await gaze.click();
  await section.getByText(/EyeLook.*10 秒/).waitFor();
  assert.deepEqual(await saved(), { ...defaults, enabled: true, direct_gaze: false });
  await page.evaluate(() => Object.assign(window.testState.face, {
    route: "parameters", eye_active: true, face_active: false,
  }));
  await section.getByText(/发送 avatar v2 参数/).waitFor();
  await section.getByText(/视线和眼睑形态键/).waitFor();
  assert.equal(await section.getByText(/VRChat 面捕未激活|VRChat 眼动已激活|EyeLook.*10 秒/).count(), 0);
  assert.equal(await gaze.count(), 0);
  assert.deepEqual(await saved(), { ...defaults, enabled: true, direct_gaze: false });
  await page.evaluate(() => Object.assign(window.testState.face, { route: "eyes", eye_active: false }));
  await section.getByText(/未发现兼容的 v2 参数.*仅发送原生眼动/).waitFor();
  await section.getByText("VRChat 眼动未激活").waitFor();
  assert.equal(await gaze.count(), 0);
  await page.evaluate(() => Object.assign(window.testState.face, { route: "native" }));
  await section.getByText("VRChat 面捕未激活").waitFor();
  assert(!(await gaze.isChecked()));
  await output.selectOption("external");
  await section.getByText(/PICO 1.0.1/).waitFor();
  assert.equal(await gaze.count(), 0);
  assert.equal(await section.getByRole("slider", { name: "微笑倍率" }).count(), 0);
  await page.evaluate(() => { window.faceSample.blob = []; });
  await preview.scrollIntoViewIfNeeded();
  await preview.getByText("等待有效追踪数据").waitFor();
  await expand.click();
  await preview.waitFor({ state: "detached" });
  const count = await previewCount();
  await enabled.click();
  assert(!(await enabled.isChecked()));
  await page.waitForTimeout(200);
  assert.equal(await previewCount(), count);
  assert.deepEqual(await page.evaluate(() => {
    delete window.testState.face;
    return window.testState;
  }), old);
}

async function checkDial(page, text) {
  const dial = page.getByRole("region", { name: "头显按键" });
  const rotation = dial.getByRole("combobox", { name: "旋转" });
  const press = dial.getByRole("combobox", { name: "短按" });
  const rotate = dial.getByRole("checkbox", { name: "旋转控制" });
  const tap = dial.getByRole("checkbox", { name: "拦截旋钮按下" });
  const home = dial.getByRole("switch", { name: "接管返回主菜单" });
  const back = page.getByRole("button", { name: "返回", exact: true });
  const ai = dial.getByRole("checkbox", { name: "拦截 AI 键" });
  const pause = dial.getByRole("button", { name: "暂停本次接管" });
  const resume = dial.getByRole("button", { name: "恢复接管" });
  const next = dial.getByRole("button", { name: "前往「环境 → 透视」" });
  const update = changes => page.evaluate(value => Object.assign(window.testState.stream.headset_input, value), changes);
  const refresh = () => pollStatus(page);

  assert.equal(await dial.count(), 0); // Older core.
  await page.evaluate(() => {
    window.savedStream = window.testState.stream;
    Object.assign(window.testState, {
      phase: "idle", stream: null, dial: { rotation: "passthrough", press: "off" },
      capture: { settings: 0, home: false },
      passthrough: { enabled: false, arms: false, protect_overlay: false, projection_correction: false, vrchat_osc: false },
      headset_setup: { can_configure: false, busy: false, arm_sync_busy: false, error: null, arm_sync_error: null, message: null },
    });
  });
  await refresh();
  await rotation.waitFor();
  assert.equal(await dial.getByRole("switch").count(), 1);
  assert.equal(await pause.count(), 0);
  for (const select of [rotation, press]) {
    assert(await select.isDisabled());
    assert.equal(await select.inputValue(), "");
    assert.equal(await select.locator("option:checked").textContent(), "开启下方旋钮控制");
  }
  assert.equal(await next.count(), 0);
  await rotate.click();
  assert(await rotation.isEnabled());
  assert(await press.isDisabled());
  assert.equal(await rotation.inputValue(), "passthrough");
  await next.waitFor();
  await page.evaluate(() => { window.rejectDial = true; });
  await rotation.selectOption("volume");
  await text("无法保存旋钮映射。").waitFor();
  assert.equal(await rotation.inputValue(), "passthrough");
  await page.evaluate(() => { window.rejectDial = false; });
  assert.deepEqual(await rotation.locator("option").evaluateAll(opts => opts.map(o => o.value)), ["passthrough", "volume"]);
  await rotation.selectOption("volume");
  await checkHelp(page, "头显按键", /顺时针调高串流音量/);
  assert.equal(await next.count(), 0);
  await tap.click();
  assert(await press.isEnabled());
  assert.equal(await press.inputValue(), "off");
  await press.selectOption("passthrough_toggle");
  await tap.click();
  assert(await press.isDisabled());
  assert.equal(await next.count(), 0);
  await tap.click();
  assert.equal(await press.inputValue(), "passthrough_toggle");
  await next.scrollIntoViewIfNeeded();
  const inputTop = await page.locator("main").evaluate(el => el.scrollTop);
  const logo = page.locator(".brand img");
  const logoLeft = (await logo.boundingBox()).x;
  await next.click(); // A short press alone also needs the feature enabled.
  assert.equal(await page.evaluate(() => document.activeElement.id), "passthrough-title");
  assert.equal(await text("环境").getAttribute("aria-current"), "page");
  assert.equal(await back.innerText(), "");
  await page.waitForFunction(x => document.querySelector(".brand img").getBoundingClientRect().left > x + 30, logoLeft);
  await back.click();
  assert.equal(await text("输入").getAttribute("aria-current"), "page");
  assert.equal(await page.evaluate(() => document.activeElement.id), "dial-environment-link");
  assert.equal(await back.count(), 0);
  assert.equal(await page.locator("main").evaluate(el => el.scrollTop), inputTop);
  await page.waitForFunction(x => document.querySelector(".brand img").getBoundingClientRect().left === x, logoLeft);
  await next.click();
  await text("音频").click();
  assert.equal(await back.count(), 0);
  await text("输入").click();
  assert.deepEqual(await page.evaluate(() => window.dialChanges.filter(c => typeof c !== "number")), [
    { rotation: "volume", press: "off" },
    { rotation: "volume", press: "passthrough_toggle" },
  ]);
  const switches = dial.getByRole("checkbox");
  assert.equal(await switches.count(), 5);
  for (const checkbox of await switches.all()) {
    if (!(await checkbox.isChecked())) await checkbox.click();
    assert(await checkbox.isChecked());
  }
  assert.deepEqual(await page.evaluate(() => window.dialChanges.filter(c => typeof c === "number")), [16, 18, 16, 18, 19, 23, 31]);
  const before = await page.evaluate(() => window.dialChanges.length);
  await home.click();
  assert(await home.isChecked());
  assert.deepEqual(await page.evaluate(() => window.testState.capture), { settings: 31, home: true });
  assert.equal(await page.getByText(/允许电脑控制|打开无障碍设置/).count(), 0);
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.stream = window.savedStream;
    window.testState.stream.headset_input = {
      live: true, allow_input: true, settings: 0, home: false, focused: true, authorized: false, bound: false,
      rotating: false, pending: false, failed: false, paused: false, navigation: false,
      intercept: 0, held: 0, events: 0, presses: 0,
    };
  });
  await refresh();
  await text("等待无障碍授权").waitFor();
  const level = page.getByRole("slider", { name: "头显亮度" });
  await update({ brightness: { percent: 51, adb_connected: true } });
  await refresh();
  assert.equal(await level.count(), 0);
  await text("概览").click();
  await level.waitFor();
  assert(await page.evaluate(fitsWindow));
  await update({ brightness: { percent: 51, adb_connected: false } });
  await refresh();
  await level.waitFor({ state: "detached" });
  await update({ brightness: { percent: 51, adb_connected: true } });
  await refresh();
  await level.waitFor();
  assert.equal(await level.inputValue(), "51");
  assert.equal(await page.getByText(/修改系统设置/).count(), 0);
  assert(await level.isEnabled());
  const readout = page.locator("output[for=headset-level]");
  const checkLevel = async value => {
    assert.equal(await level.inputValue(), String(value));
    assert.equal(await readout.textContent(), value + "%");
  };
  const commitLevel = value => level.evaluate((el, n) => {
    el.valueAsNumber = n;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    el.blur();
  }, value);
  const reportLevel = async (percent, failed = false) => {
    await update({ brightness: { percent, adb_connected: true, failed } });
    await refresh();
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  };
  await page.evaluate(() => { window.pauseBrightness = true; });
  await commitLevel(20);
  await page.waitForFunction(() => window.brightnessTarget === 20 && !!window.releaseBrightness);
  await checkLevel(20);
  await page.evaluate(() => { window.pauseBrightness = false; window.releaseBrightness(); });
  await page.waitForFunction(() => !document.querySelector("#headset-level").disabled);
  await checkLevel(20);
  await reportLevel(51);
  await checkLevel(20);
  await level.press("ArrowRight");
  await checkLevel(21);
  await reportLevel(20); // The first write completes after the second request.
  await checkLevel(21);
  await reportLevel(21);
  await reportLevel(52); // Follow external changes again after confirmation.
  await checkLevel(52);
  await commitLevel(30);
  await reportLevel(52, true);
  await page.getByText(/亮度调整失败/).waitFor();
  await checkLevel(52);
  await reportLevel(52);
  await page.evaluate(() => { window.rejectBrightness = true; });
  await commitLevel(40);
  await page.getByText(/亮度调整失败/).waitFor();
  await checkLevel(52);
  await page.evaluate(() => { window.rejectBrightness = false; });
  await commitLevel(44);
  await checkLevel(44);
  // Repeated unconfirmed reports must not keep the optimistic value forever.
  await page.waitForFunction(() => document.querySelector("#headset-level").value === "52", undefined, { timeout: 6000 });
  await checkLevel(52);
  await commitLevel(37);
  await checkLevel(37);
  await update({ live: false });
  await refresh();
  await level.waitFor({ state: "detached" });
  await update({ live: true, brightness: { percent: 52, adb_connected: true, failed: false } });
  await refresh();
  await level.waitFor();
  await checkLevel(52);
  assert.equal(await page.getByText(/需要通过 ADB 调节亮度|亮度调整失败/).count(), 0);
  await text("输入").click();
  assert.equal(await level.count(), 0);
  assert(await rotate.isChecked()); // The APK hasn't applied the saved preferences yet.
  assert.equal(await dial.getByText(/允许电脑控制|打开无障碍设置|前三项/).count(), 0);
  await ai.click();
  assert(!(await ai.isChecked()));
  assert.equal(await text("正在同步到头显…").count(), 0); // Not sent until authorized.
  await update({ authorized: true, accessibility: true, bound: true, pending: true });
  await text("正在同步到头显…").waitFor();
  await ai.click(); // Edits during a pending acknowledgement replace the desired mask.
  assert(await ai.isChecked());
  await update({ pending: false, failed: true });
  await dial.locator(".capture").getByText(/头显尚未确认/).waitFor();
  assert(await rotate.isChecked());
  await update({ failed: false, settings: 31, home: true, authorized: true, bound: true, rotating: true,
    intercept: 15, navigation: true, events: 8 });
  await text("已拦截系统菜单").waitFor();
  assert.equal(await dial.getByText(/正在接管旋转控制|旋转 8 次/).count(), 0);
  assert.equal(await pause.count(), 0);
  assert.equal(await resume.count(), 0);
  await ai.click();
  await update({ pending: false, failed: true });
  await dial.getByText(/头显尚未确认接管操作/).waitFor();
  assert.equal(await dial.getByText(/设置已保存，头显尚未确认/).count(), 0);
  // A long press on the headset can still pause capture. Only then offer resume.
  await update({ pending: false, failed: false, paused: true, rotating: false, intercept: 0, navigation: false });
  await text("本次接管已暂停").waitFor();
  await rotate.click();
  assert(!(await rotate.isChecked()));
  await update({ pending: false, settings: 14 });
  await dial.getByText("正在同步到头显…", { exact: true }).first().waitFor({ state: "detached" });
  await resume.click();
  assert(await resume.isDisabled());
  assert.deepEqual(await page.evaluate(idx => window.dialChanges.slice(idx), before), [30, 31, 30, 14, 33]);
  await update({ pending: false, paused: false, focused: false });
  await text("等待串流回到前台").waitFor();
  await update({ focused: true, intercept: 14, navigation: true, presses: 2 });
  await text("已拦截系统菜单").waitFor();
  assert.equal(await dial.getByText(/旋钮按下 2 次/).count(), 0);
  assert.equal(await resume.count(), 0);
  await dial.locator(".capture").getByText(/长按旋钮 3 秒/).waitFor();
  assert(await dial.evaluate(el => el.scrollWidth <= el.clientWidth));
  await update({ live: false });
  await text("头显输入已中断").waitFor();
  assert.equal(await pause.count(), 0);
  assert.equal(await dial.getByText(/正在接管/).count(), 0);
  assert(await rotate.isEnabled());
  await page.evaluate(() => {
    delete window.testState.stream.headset_input;
    window.testState.capture = { settings: 0, home: false };
    window.headsetChanges = [];
  });
}

async function checkGestures(page, text) {
  await text("输入").click();
  await page.evaluate(() => {
    window.testState.fusion_preset = "auto";
    window.testState.stream.fusion_preset = "auto";
    window.testState.stream.index_fusion = ["matched", "ambiguous"];
    window.testState.stream.fusion_sources = [1, 2];
  });
  await pollStatus(page);
  await page.getByText(/左手已启用 Index 1.0 内置配置.*右手配置冲突/).waitFor();
  const live = page.getByRole("status", { name: "当前输入来源" });
  await live.getByText("左手 · PICO 手追").waitFor();
  assert.equal(await live.getByText(/右手/).count(), 0);
  await page.evaluate(() => {
    window.testState.stream.index_fusion = ["matched", "stock_profile"];
    window.testState.stream.fusion_sources = [2, 4];
  });
  await live.getByText("左手 · 实体手柄").waitFor();
  await live.getByText("右手 · 实体手柄已接管输入，位姿无效").waitFor();
  await page.evaluate(() => {
    window.testState.stream.index_fusion = ["learning", "incompatible"];
  });
  await pollStatus(page);
  await page.getByText(/左手正在学习手柄输入.*右手学习配置与本机资源不兼容，保留普通输入/).waitFor();
  await live.waitFor({ state: "detached" });
  await page.evaluate(() => {
    window.testState.stream.index_fusion = ["learned", "learned"];
    window.testState.stream.fusion_sources = [2, 1];
  });
  await pollStatus(page);
  await page.getByText(/已启用学习配置/).waitFor();
  await live.getByText("左手 · 实体手柄").waitFor();
  await live.getByText("右手 · PICO 手追").waitFor();
  assert(await live.isVisible());
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await pollStatus(page);
  await live.waitFor({ state: "detached" });
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.stream.fusion_sources = [5, 3];
  });
  await pollStatus(page);
  await live.getByText("左手 · 注册失败，已回退普通手追").waitFor();
  await live.getByText("右手 · 暂无有效追踪").waitFor();
  await checkFusionPresets(page, text);
  await checkDial(page, text);
  await page.evaluate(() => {
    const output = (id, name, kind, device) => ({ id, name, kind, targets: ["steamvr." + device], active: false, value: 0 });
    const builtin = (id, name, outputs) => ({ id, name, outputs, inputs: [], builtin: true, enabled: true, error: null });
    window.defaults = [
      builtin("psvrp.swipes", "双指滑动", [
        output("down", "左手双指下滑", "button", "left"), output("up", "左手双指上滑", "button", "left"),
      ]),
      builtin("psvrp.middle", "中指捏合", [
        output("pinch", "右手中指捏合", "button", "right"), output("movement", "右手掌摇杆", "joystick", "right"),
        output("left_pinch", "左手中指捏合", "button", "left"), output("left_movement", "左手掌摇杆", "joystick", "left"),
      ]),
      builtin("psvrp.index", "食指捏合", [
        output("pinch", "右手食指捏合", "button", "right"), output("strength", "右手食指力度", "trigger", "right"),
        output("left_pinch", "左手食指捏合", "button", "left"), output("left_strength", "左手食指力度", "trigger", "left"),
      ]),
    ];
    const steam = (id, name) => ({ id: "steamvr." + id, name: "SteamVR · " + name,
      kinds: ["button", "trigger", "joystick", "trackpad", "pose"] });
    window.testState.gestures = {
      modules: structuredClone(window.defaults), error: null, restart_required: false,
      destinations: [
        steam("hmd", "头显"), steam("left", "左手"), steam("right", "右手"),
        { id: "psvrp.passthrough_toggle", name: "PSVRP · 切换全屏透视", kinds: ["button"] },
        { id: "psvrp.passthrough_opacity", name: "PSVRP · 透视不透明度", kinds: ["trigger"] },
        { id: "psvrp.volume", name: "PSVRP · 串流音量", kinds: ["trigger"] },
        { id: "psvrp.mic_mute", name: "PSVRP · 切换麦克风静音", kinds: ["button"] },
      ],
    };
  });
  await text("导入模块").waitFor({ timeout: 1500 });
  const bindingsButton = page.getByRole("button", { name: "SteamVR 绑定", exact: true });
  const bindingsError = text("无法打开绑定编辑器，请确认 SteamVR 已启动后重试。");
  await bindingsButton.click();
  await bindingsError.waitFor();
  await bindingsButton.click();
  await bindingsError.waitFor({ state: "hidden" });
  assert.equal(await text("手部与眼动").count(), 0);
  assert.equal(await text("左手已追踪").count(), 0);
  await page.evaluate(() => {
    window.testState.peer = "192.168.1.3";
    window.testState.stream.fusion_sources = null;
    window.testState.stream.headset_input = { ...window.testState.stream.headset_input, intercept: 0, held: 0 };
  });
  await pollStatus(page);
  const tracking = page.locator(".devices");
  await text("概览").click();
  const leftHand = tracking.locator(".hand").first(), rightHand = tracking.locator(".hand").last();
  assert(await leftHand.getByRole("img", { name: "左手 · PICO 手追" }).isVisible());
  assert(await rightHand.getByRole("img", { name: "右手 · 未追踪" }).isVisible());
  assert(await tracking.getByRole("img", { name: "眼动正在捕获" }).isVisible());
  assert.equal(await tracking.locator(".dial").count(), 0);
  const handIcon = leftHand.locator(".source");
  assert.equal(await handIcon.getAttribute("title"), null);
  await handIcon.hover();
  assert(await page.getByRole("tooltip", { name: "左手 · PICO 手追" }).isVisible());
  await page.keyboard.press("Escape");
  assert.equal(await page.getByRole("tooltip").count(), 0);
  await page.waitForFunction(() => !!window.pushInputs);
  await page.evaluate(() => {
    window.exampleInput = {
      peer: window.testState.peer, fusion_sources: [1, 2], controller_buttons: [null, 5],
      headset_buttons: 2, dial_turn: 1, passthrough_pct: 62, hands_active: [true, true], gaze_active: true, gestures: [["psvrp.index", 4, 0]],
      face: { state: "tracking", settings: { output: "vrchat" }, route: "parameters", parameter_count: 82 }
    };
    window.pushInputs(window.exampleInput);
  });
  await rightHand.getByRole("img", { name: "右手 · 实体手柄" }).waitFor();
  const ring = page.getByRole("progressbar", { name: "全景透视度" });
  assert.equal(await ring.getAttribute("aria-valuenow"), "62");
  assert.equal(await ring.innerText(), "62%");
  assert(await tracking.getByRole("img", { name: "旋钮顺时针，已按下" }).isVisible());
  assert.equal(await tracking.getByText("旋钮", { exact: true }).count(), 0);
  const circle = await ring.locator("svg").boundingBox(), percent = await ring.locator("span").boundingBox();
  assert(circle.height <= 22 && circle.x + circle.width < percent.x);
  const meter = await ring.boundingBox(), headset = await tracking.locator(".headset").boundingBox();
  const left = await leftHand.boundingBox(), right = await rightHand.boundingBox();
  assert(left.x + left.width <= right.x + 1 && right.x + right.width <= headset.x + 1);
  assert(left.y === headset.y && right.y === headset.y && meter.y >= headset.y + headset.height);
  assert((await tracking.locator(".hands").boundingBox()).height <= 44);
  const inkHeights = await tracking.locator(".source svg, .headset > span:first-child svg").evaluateAll(
    icons => icons.map(icon => {
      // A rotated group's bounding box includes empty corners. Measure the painted paths.
      const ys = [...icon.querySelectorAll("path,circle")].flatMap(path => {
        const length = path.getTotalLength(), matrix = path.getScreenCTM();
        return Array.from({length: 101}, (_, i) => path.getPointAtLength(i * length / 100).matrixTransform(matrix).y);
      });
      const stroke = parseFloat(getComputedStyle(icon.querySelector("path")).strokeWidth) * icon.getScreenCTM().d;
      return Math.max(...ys) - Math.min(...ys) + stroke;
    }));
  assert.equal(inkHeights.length, 3);
  assert(Math.max(...inkHeights) - Math.min(...inkHeights) < 1);
  assert.doesNotMatch(await tracking.innerText(), /左手|右手|手追|手柄/);
  assert(await leftHand.getByText("食指捏合").isVisible());
  for (const value of ["A", "扳机", "v2 · 82 个参数"]) {
    assert(await tracking.getByText(value, { exact: true }).isVisible());
  }
  await page.evaluate(() => window.pushInputs({
    ...window.exampleInput, controller_buttons: [null, 0], headset_buttons: 0, dial_turn: -1, gestures: [["psvrp.index", 0, 4]],
  }));
  await leftHand.locator(".released").waitFor();
  assert.equal(await tracking.getByText(/刚触发/).count(), 0);
  assert.equal(await tracking.locator(".dial.pressed").count(), 0);
  assert(await tracking.getByRole("img", { name: "旋钮逆时针" }).isVisible());
  await page.evaluate(() => window.pushInputs({
    ...window.exampleInput, controller_buttons: [null, 0], headset_buttons: 0, dial_turn: 0, gestures: [["psvrp.index", 0, 4]],
  }));
  await tracking.locator(".dial").waitFor({state: "detached", timeout: 1200});
  await page.waitForFunction(() => getComputedStyle(document.querySelector("#overview-input .released")).opacity === "0");
  await page.evaluate(() => window.pushInputs(window.exampleInput));
  await tracking.locator(".dial.pressed").waitFor();
  await page.evaluate(() => window.pushInputs({ ...window.exampleInput, headset_buttons: 15 }));
  assert.equal(await tracking.getByText("旋钮", { exact: true }).count(), 0);
  for (const key of ["AI", "音量 +", "音量 −"]) {
    await tracking.getByText(key, { exact: true }).waitFor();
  }
  assert.equal(await page.evaluate(() => window.testState.stream.headset_input.intercept), 0);
  assert.equal(await leftHand.locator(".released").count(), 0);
  assert(await tracking.getByText("全景透视", { exact: true }).isVisible());
  for (const room_only of [false, true, false]) {
    await page.evaluate(room_only => window.pushInputs({ ...window.exampleInput,
      passthrough_pct: 100, room_only, passthrough_shown: true }), room_only);
    await tracking.getByText(room_only ? "纯透视" : "全景透视", { exact: true }).waitFor();
    assert.equal(await ring.innerText(), "100%");
  }
  await page.evaluate(() => window.pushInputs({ ...window.exampleInput,
    arm_only: true, arm_active: true, passthrough_pct: 0, gaze_sampling: true, gaze_active: false }));
  await tracking.getByText("手臂透视", { exact: true }).waitFor();
  assert.equal(await ring.count(), 0);
  assert(await tracking.locator(".waiting[aria-label='眼动无数据']").isVisible());
  await page.evaluate(() => window.pushInputs({ ...window.exampleInput,
    arm_only: true, arm_active: false, arm_unavailable: true, passthrough_pct: 0, gaze_sampling: false, gaze_active: false }));
  await tracking.getByText("手臂透视未生效").waitFor();
  assert(await tracking.locator(".stopped[aria-label='眼动已停止']").isVisible());
  await page.evaluate(() => window.pushInputs({ ...window.exampleInput, passthrough_pct: 0, arm_active: false }));
  await tracking.getByText("透视关闭").waitFor();
  await page.locator("#overview-input").click();
  await page.waitForFunction(() => window.pushInputs === null);
  const toggle = name => page.getByRole("switch", { name: "启用" + name });
  const route = name => page.getByRole("button", { name: name + " 的目标" });
  const down = route("双指滑动 · 左手双指下滑");
  const rate = route("手掌滚动 · 滚动速度");
  const dialog = page.getByRole("dialog");
  const target = name => dialog.getByRole("checkbox", { name });
  const apply = dialog.getByRole("button", { name: "应用" });
  assert.equal(await down.innerText(), "SteamVR · 左手");
  const checkHandDefaults = async () => {
    for (const hand of ["右手", "左手"]) {
      for (const name of [`食指捏合 · ${hand}食指捏合`, `食指捏合 · ${hand}食指力度`,
        `中指捏合 · ${hand}中指捏合`, `中指捏合 · ${hand}掌摇杆`]) {
        assert.equal(await route(name).innerText(), "SteamVR · " + hand);
      }
    }
  };
  await checkHandDefaults();
  await checkHelp(page, "手势模块", /导入的 .wasm 模块默认停用.*多个目标.*SteamVR Input/);
  await checkHelp(page, "双指滑动", /下滑打开 Dashboard.*上滑关闭/);
  await checkHelp(page, "食指捏合", /Dashboard 看向目标，左右手.*点击.*拖动/);
  await checkHelp(page, "中指捏合", /左右手各有一个虚拟摇杆.*Dashboard.*锁定光标.*连续滚动.*下移或前伸为前推，上移或后收为后拉，左右同向，松手回中.*VRChat.*左手移动（Move）.*右手转向（Turn，动作名 Rotate）.*实体手柄/);
  assert.equal(await page.getByRole("button", { name: /移除/ }).count(), 0);
  await page.evaluate(() => {
    window.testState.stream.hands_active = [false, true];
    window.testState.gestures.modules[1].outputs[0].active = true;
  });
  await text("已触发").waitFor({ timeout: 1500 });
  await text("概览").click();
  assert(await leftHand.getByRole("img", { name: "左手 · 未追踪" }).isVisible());
  assert(await rightHand.getByRole("img", { name: "右手 · PICO 手追" }).isVisible());
  await text("输入").click();
  await toggle("食指捏合").click();
  assert(!(await toggle("食指捏合").isChecked()));
  await toggle("食指捏合").click();
  await down.click();
  assert(await target("SteamVR · 左手").isChecked());
  assert.equal(await target("PSVRP · 串流音量").count(), 0);
  assert(await apply.isDisabled());
  await text("清空").click();
  await page.keyboard.press("Escape");
  assert.equal(await down.innerText(), "SteamVR · 左手");
  assert.equal(await page.evaluate(() => window.gestureChanges.length), 2);
  await down.click();
  await text("清空").click();
  await page.evaluate(() => { window.rejectBinding = true; });
  await apply.click();
  await dialog.getByText("无法保存手势绑定。").waitFor();
  assert.equal(await page.evaluate(() => window.testState.gestures.modules[0].outputs[0].targets[0]), "steamvr.left");
  await page.evaluate(() => { window.rejectBinding = false; });
  await apply.click();
  await page.getByText(/SteamVR 输入设备的配置已更改/).waitFor();
  assert.equal(await down.innerText(), "未绑定");
  await page.evaluate(() => { window.cancelPicker = true; });
  await text("导入模块").click();
  assert.equal(await page.getByRole("alert").count(), 0);
  assert.equal(await toggle("手掌滚动").count(), 0);
  await page.evaluate(() => { window.cancelPicker = false; window.badFile = true; });
  await text("导入模块").click();
  await text("无效的手势模块。").waitFor();
  await page.evaluate(() => { window.badFile = false; });
  await text("导入模块").click();
  assert(!(await toggle("手掌滚动").isChecked()));
  assert.equal(await rate.innerText(), "未绑定");

  const configure = page.getByRole("region", { name: "手掌滚动" }).getByRole("button", { name: "设置" });
  await configure.click();
  await dialog.getByText("自定义滚动方向").waitFor();
  const reverse = dialog.getByRole("switch", { name: "反向", exact: true });
  assert.equal(await reverse.innerText(), "正向");
  await reverse.click();
  assert.equal(await reverse.innerText(), "反向");
  await dialog.getByRole("slider", { name: "步数" }).press("ArrowRight");
  await dialog.getByRole("slider", { name: "增益" }).press("End");
  await apply.click();
  assert.deepEqual(await page.evaluate(() => window.gestureChanges.at(-1)),
    { command: "configure_gesture", args: { id: "example.scroll", values: { reverse: true, steps: 2, gain: 1.5 } } });
  await configure.click();
  assert(await reverse.isChecked());
  await dialog.getByText("恢复默认").click();
  assert(!(await reverse.isChecked()));
  await page.keyboard.press("Escape");
  await configure.click();
  assert(await reverse.isChecked());
  await page.keyboard.press("Escape");

  // All selected destinations must survive polling and be saved in one request.
  await down.click();
  await target("SteamVR · 左手").check();
  await target("PSVRP · 切换全屏透视").check();
  await target("手掌滚动 · 开关").check();
  const offset = await page.evaluate(() => window.calls.length);
  await page.waitForFunction(start => window.calls.slice(start).includes("status"), offset);
  assert.equal(await dialog.getByRole("checkbox", { checked: true }).count(), 3);
  await apply.click();
  await text("双指滑动 · 左手双指下滑").waitFor();
  assert.deepEqual(await page.evaluate(() => window.gestureChanges.at(-1)),
    { command: "bind_gesture", args: { id: "psvrp.swipes", output: "down",
      targets: ["steamvr.left", "psvrp.passthrough_toggle", "module:example.scroll:click"] } });
  await route("双指滑动 · 左手双指上滑").click();
  assert(await target("手掌滚动 · 开关").isDisabled());
  assert(await target("PSVRP · 切换全屏透视").isEnabled());
  await text("取消").click();
  await route("手掌滚动 · 单击").click();
  assert.equal(await target("手掌滚动 · 开关").count(), 0);
  await text("取消").click();
  await route("食指捏合 · 右手食指力度").click();
  assert.equal(await target("PSVRP · 切换全屏透视").count(), 0);
  await target("PSVRP · 串流音量").check();
  await apply.click();
  const scrollHint = dialog.getByRole("button", { name: "摇杆与滚动说明" });
  assert.equal(await scrollHint.count(), 0);
  await route("中指捏合 · 右手中指捏合").click();
  assert(await scrollHint.isVisible());
  await checkHelp(page, "摇杆与滚动", /右手中指捏合.*右手掌摇杆.*SteamVR 右手.*自然方向连续滚动.*VRChat.*转向.*Rotate.*SteamVR Input/);
  await text("取消").click();
  await route("中指捏合 · 右手掌摇杆").click();
  assert(await text("中指捏合 · 右手掌摇杆 · 摇杆").isVisible());
  assert(await target("手掌滚动 · 摇杆输入").isEnabled());
  assert.equal(await target("手掌滚动 · 触控输入").count(), 0);
  // A custom destination on one hand must survive edits to the other hand.
  await target("SteamVR · 右手").uncheck();
  await target("SteamVR · 头显").check();
  assert(await scrollHint.isVisible());
  await apply.click();
  assert.deepEqual(await page.evaluate(() => window.gestureChanges.at(-1)),
    { command: "bind_gesture", args: { id: "psvrp.middle", output: "movement", targets: ["steamvr.hmd"] } });
  assert.equal(await route("中指捏合 · 右手掌摇杆").innerText(), "SteamVR · 头显");
  await route("中指捏合 · 左手中指捏合").click();
  await checkHelp(page, "摇杆与滚动", /左手中指捏合.*左手掌摇杆.*SteamVR 左手.*连续滚动.*VRChat.*移动（Move）/);
  await text("取消").click();
  await route("中指捏合 · 左手掌摇杆").click();
  assert(await scrollHint.isVisible());
  assert(await target("SteamVR · 左手").isChecked());
  await target("手掌滚动 · 摇杆输入").check();
  await apply.click();
  assert.deepEqual(await page.evaluate(() => window.gestureChanges.at(-1)), {
    command: "bind_gesture", args: { id: "psvrp.middle", output: "left_movement",
      targets: ["steamvr.left", "module:example.scroll:stick"] },
  });
  assert.equal(await route("中指捏合 · 右手掌摇杆").innerText(), "SteamVR · 头显");
  await route("食指捏合 · 左手食指力度").click();
  assert(!(await target("PSVRP · 串流音量").isChecked()));
  assert.equal(await dialog.getByText(/串流亮度/).count(), 0);
  await target("PSVRP · 串流音量").check();
  await apply.click();
  assert.deepEqual(await page.evaluate(() => window.gestureChanges.at(-1)), {
    command: "bind_gesture", args: { id: "psvrp.index", output: "left_strength",
      targets: ["steamvr.left", "psvrp.volume"] },
  });
  assert.match(await route("食指捏合 · 右手食指力度").innerText(), /串流音量/);
  assert.equal(await scrollHint.count(), 0);
  assert(await text("输出 · 触控板").isVisible());
  for (const control of [route("手掌滚动 · 手掌朝向"), route("手掌滚动 · 触摸位置"), rate]) {
    await control.click();
    assert.equal(await scrollHint.count(), 0);
    assert.equal(await dialog.getByRole("checkbox").count(), 3);
    await target("SteamVR · 左手").check();
    await apply.click();
  }
  await toggle("手掌滚动").click();
  assert(await toggle("手掌滚动").isChecked());
  await page.evaluate(() => {
    Object.assign(window.testState.gestures.modules.at(-1).outputs[0], { active: true, value: -0.36 });
  });
  await text("-0.36").waitFor({ timeout: 1500 });
  await page.evaluate(() => { window.testState.gestures.modules.at(-1).error = "模块执行已暂停。"; });
  await text("模块执行已暂停。").waitFor();
  assert.equal(await text("-0.36").count(), 0);
  for (const width of [640, 730, 731, 850, 851, 990, 991, 1024]) {
    await page.setViewportSize({ width, height: 480 });
    assert(await page.evaluate(fitsWindow), "input width " + width);
    assert(await page.locator(".window-controls").evaluate(el =>
      el.getBoundingClientRect().right <= innerWidth - parseFloat(getComputedStyle(el.parentElement).paddingRight) + 1
    ), "header width " + width);
    assert(await down.evaluate(element => element.getBoundingClientRect().right <= innerWidth));
  }
  await page.setViewportSize({ width: 640, height: 480 });
  await down.click();
  assert(await apply.evaluate(e => e.getBoundingClientRect().bottom <= innerHeight));
  assert(await target("手掌滚动 · 开关").isEnabled());
  await text("取消").click();
  await text("恢复默认").click();
  await text("确认恢复").click();
  assert.equal(await down.innerText(), "SteamVR · 左手");
  await checkHandDefaults();
  assert.equal(await rate.innerText(), "未绑定");
  assert(!(await toggle("手掌滚动").isChecked()));
  await page.getByRole("button", { name: "移除手掌滚动" }).click();
  await text("取消").click();
  assert.equal(await rate.count(), 1);
  await page.getByRole("button", { name: "移除手掌滚动" }).click();
  await text("确认移除").click();
  assert.equal(await rate.count(), 0);
  assert.deepEqual(await page.evaluate(() => window.testState.gestures.modules), await page.evaluate(() => window.defaults));

  // The real bundled schema must remain usable in the minimum-size window.
  const manifest = JSON.parse(readFileSync(new URL("../../../modules/gestures/pinch.rs", import.meta.url),
    "utf8").split('r#"')[1].split('"#')[0]);
  await page.evaluate(m => {
    window.testState.gestures.modules = [{ ...m, builtin: true, enabled: true, inputs: [], error: null,
      outputs: m.outputs.map(o => ({ ...o, kind: o.kind === "pinch" ? "button" : o.kind,
        active: false, value: 0, targets: [o.id.startsWith("left_") ? "steamvr.left" : "steamvr.right"] })) }];
  }, manifest);
  await text("四指捏合").waitFor();
  await text("兼容输出").click();
  await route("四指捏合 · 右手掌摇杆").waitFor();
  await text("兼容输出").click();
  await page.getByRole("region", { name: "四指捏合" }).getByRole("button", { name: "设置" }).click();
  assert.equal(await dialog.getByRole("slider").count(), 8);
  for (const [finger, mm] of [["食指",22],["中指",20],["无名指",20],["小指",20]]) {
    const control = dialog.getByRole("slider", { name: finger + "触发距离（毫米）" });
    assert.equal(await control.inputValue(), String(mm));
  }
  const reset = dialog.getByRole("slider", {name:"捏合重置距离（+ 毫米）"});
  assert.equal(await reset.inputValue(), "3");
  await reset.press("ArrowLeft");
  const gap = dialog.getByRole("slider", {name:"松开距离（+ 毫米）"});
  assert.equal(await gap.inputValue(), "5");
  await gap.press("ArrowRight");
  assert.equal(await gap.inputValue(), "6");
  const fingerMode = (name) => dialog.getByRole("switch", { name, exact: true });
  await fingerMode("右手 食指作为扳机").click();
  assert.equal(await fingerMode("左手 食指作为扳机").innerText(), "摇杆");
  assert.equal(await fingerMode("右手 食指作为扳机").innerText(), "扳机");
  await fingerMode("左手 中指作为扳机").click();
  assert.equal(await dialog.getByRole("switch").count(), 12);
  assert.equal(await fingerMode("右手 中指作为扳机").innerText(), "摇杆");
  assert(await apply.evaluate(e => e.getBoundingClientRect().bottom <= innerHeight));
  await apply.click();
  assert.deepEqual(await page.evaluate(() => window.gestureChanges.at(-1)),
    { command: "configure_gesture", args: { id: "psvrp.pinch", values: { left_middle_trigger: true, right_index_trigger: true, release_gap_mm: 6, rearm_gap_mm: 2 } } });
  await page.evaluate(() => { window.testState.gestures.modules = structuredClone(window.defaults); });
  await down.waitFor();

  // At both limits, existing routes remain editable. Switching to a different
  // device in a single operation must not require two SteamVR restarts.
  await page.evaluate(() => {
    const g = window.testState.gestures;
    window.beforeLimits = structuredClone(g);
    const inputs = Array.from({ length: 12 }, (_, i) => ({ id: "p" + i, name: "端口 " + i, kind: "button" }));
    const ports = inputs.map(p => ({ id: "module:demo.0:" + p.id, name: p.name, kinds: [p.kind] }));
    g.destinations.push(...ports);
    g.modules[0].outputs[0].targets.push(...ports.slice(0, 11).map(p => p.id));
    // Fill the remaining SteamVR slots after counting both hands' defaults.
    const devices = ["steamvr.left", "steamvr.right", "steamvr.hmd"];
    const used = g.modules.flatMap(m => m.outputs.flatMap(o => o.targets)).filter(t => devices.includes(t)).length;
    const slots = Array.from({ length: 96 - used }, (_, i) => devices[i % devices.length]);
    for (let i = 0; i < 3; i++) {
      g.modules.push({
        id: "demo." + i, name: "演示 " + i, inputs: i === 0 ? inputs : [],
        enabled: true, builtin: false, error: null,
        outputs: Array.from({ length: 10 }, (_, j) => ({
          id: "o" + j, name: "按键 " + j, kind: "button", active: false, value: 0,
          targets: slots.splice(0, devices.length),
        })),
      });
    }
  });
  await text("演示 0").waitFor();
  await down.click();
  assert(await target("SteamVR · 头显").isDisabled());
  assert(await target("PSVRP · 切换全屏透视").isDisabled());
  await target("端口 11").waitFor();
  await target("端口 10").uncheck();
  assert(await target("PSVRP · 切换全屏透视").isEnabled());
  assert(await target("SteamVR · 头显").isDisabled());
  await target("SteamVR · 左手").uncheck();
  await target("SteamVR · 头显").check();
  assert(await apply.isEnabled());
  await text("取消").click();
  await page.evaluate(() => { window.testState.gestures = window.beforeLimits; });
  await text("演示 0").waitFor({ state: "hidden" });
}
