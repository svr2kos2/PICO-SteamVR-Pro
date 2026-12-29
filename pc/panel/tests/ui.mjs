// Isolated frontend smoke test. Edge is started headless with a disposable
// context. No commands are sent to the real core and no audio is recorded.
import assert from "node:assert/strict";
import { chromium } from "playwright-core";
import { preview } from "vite";

const server = await preview({ preview: { host: "127.0.0.1" } });
let browser;
try {
  browser = await chromium.launch({ channel: "msedge", headless: true });
  const page = await browser.newPage({ viewport: { width: 1024, height: 680 } });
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
    window.alignmentChanges = [];
    window.videoChanges = [];
    window.gestureChanges = [];
    window.dialChanges = [];
    window.headsetChanges = [];
    window.__TAURI_INTERNALS__ = {
      invoke: async (command, args) => {
        window.calls.push(command);
        if (command === "restart_core") {
          if (!window.restartResult) throw "启动串流核心失败，找不到 psvrp-core.exe。";
          window.testState = window.restartResult;
          return structuredClone(window.testState);
        }
        if (!window.testState) throw "核心离线";
        if (command === "start_stream") {
          window.testState.phase = "listening";
          window.testState.stream = {
            address: "192.168.1.2", error: null, active_video: null, vrs_supported: false,
            dynamic_supported: false, hevc_supported: false, video_error: null,
          };
        } else if (command === "stop_stream") {
          if (window.rejectStop) throw "关闭本次 SteamVR 会话失败。";
          window.testState.phase = "idle";
          window.testState.stream = null;
          window.testState.peer = null;
        } else if (command === "set_video") {
          window.videoChanges.push(args.settings);
          if (window.rejectVideo) throw "无法保存画面设置。";
          if (window.pauseVideo) await new Promise(resolve => { window.releaseVideo = resolve; });
          window.testState.video = args.settings;
          const stream = window.testState.stream;
          if (stream?.active_video && !window.holdVideo) {
            stream.video_error = null;
            if (stream.dynamic_supported) {
              stream.active_video = structuredClone(args.settings);
              if (!stream.hevc_supported) stream.active_video.codec = "avc";
            } else {
              stream.active_video.mbps = args.settings.mbps;
              stream.active_video.preset = args.settings.preset;
            }
          }
        } else if (command === "set_dial") {
          if (window.rejectDial) throw "无法保存旋钮映射。";
          window.dialChanges.push(args.settings);
          window.testState.dial = args.settings;
        } else if (["configure_headset", "set_passthrough", "set_home_capture"].includes(command)) {
          window.headsetChanges.push([command, args]);
          const setup = window.testState.headset_setup;
          if (command === "configure_headset") {
            setup.busy = true;
            setup.can_configure = false;
          } else if (command === "set_home_capture") {
            window.testState.capture.home = args.enabled;
            const input = window.testState.stream?.headset_input;
            if (input?.live && input.extended && input.authorized && input.allow_input) input.pending = true;
          } else if (command === "set_passthrough") {
            if (window.rejectPassthrough) throw "无法保存透视设置。";
            window.testState.passthrough = args;
          }
          // These are PC preferences. The APK reports the actual layer and key interception separately.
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
        } else if (command === "set_private_steamvr") {
          window.steamVrChanges.push(args);
          if (window.rejectMode) throw "无法保存 SteamVR 启动设置。";
          if (window.pauseMode) await new Promise(resolve => { window.releaseMode = resolve; });
          // Keep the currently running SteamVR instance intact.
          window.testState.private_steamvr = args.enabled;
        } else if (command === "set_index_fusion") {
          if (window.rejectFusion) throw "无法保存融合设置。";
          window.testState.index_fusion = args.enabled;
        } else if (command === "set_fusion_preset") {
          if (window.rejectFusion) throw "无法保存手柄预设。";
          window.testState.fusion_preset = args.preset;
          window.testState.index_fusion = args.preset !== "off";
        } else if (command === "alignment_details") {
          const result = structuredClone(window.testState);
          const item = result.alignment.anchors.find(a => a.target === args.target);
          if (!item) throw "锚点不存在";
          const pose = (x, y, z) => [1, 0, 0, x, 0, 1, 0, y, 0, 0, 1, z];
          result.alignment.details = {
            target: window.mismatchedTarget ? "f".repeat(32) : item.target,
            anchor: item.anchor + "-fcac-4314-a08b-4e65ab76caf0",
            format: item.saved ? "calibration_v1" : item.name ? "note_v1" : null,
            revision: item.saved ? 17 : item.name ? 1 : 0,
            universe: item.saved ? "18446744073709551615" : null, origin: item.saved ? "LHB-3" : null,
            anchor_from_lighthouse: item.saved ? [0, 0, 1, -9.01, 0, 1, 0, 2.123, -1, 0, 0, 0.187] : null,
            station_check: structuredClone(window.stationCheck),
            stations: item.saved ? [
              { serial: "LHB-3", database: pose(0, 0, 0), reported: pose(0.0000123456789, -0.000011, -0.11) },
              { serial: "LHB-4", database: [1, 0, 0, 1.234567, 0, 0, -1, 2.5678, 0, 1, 0, -0.5432], reported: null },
              { serial: "LHB-5", database: null, reported: [1, -1e-8, -1e-8, 3, -1e-8, -1, 0, 1, -1e-8, 0, -1, 5] },
            ] : [],
          };
          if (item.saved && window.stationPoseProfile) {
            Object.assign(result.alignment.details, {
              format: "calibration_v2", universe: null, origin: null,
              anchor_from_lighthouse: null, center_m: window.stationPoseProfile.center,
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
            Object.assign(state, { enabled: args.enabled, phase: args.enabled ? "waiting" : "disabled" });
          } else if (args.action === "add" && state.can_add) {
            Object.assign(state, { phase: "creating", can_add: false, can_cancel: true });
          } else if (args.action === "cancel" && state.can_cancel) {
            Object.assign(state, { phase: "ready", can_add: true, can_cancel: false });
          } else if (args.action === "pause" && state.can_pause) {
            Object.assign(state, { phase: "paused", applied: false, can_pause: false, can_resume: true });
          } else if (args.action === "resume" && state.can_resume) {
            Object.assign(state, { phase: "active", applied: true, can_pause: true, can_resume: false });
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

  const text = (label) => page.getByText(label, { exact: true });
  const playback = page.getByRole("switch", { name: "音频输出" });
  const mic = page.getByRole("switch", { name: "音频输入" });
  const sharing = page.getByRole("switch", { name: "共享输入数据" });
  const privateMode = page.getByRole("switch", { name: "使用私有 SteamVR 实例" });
  await page.goto(server.resolvedUrls.local[0]);
  await text("尚未连接核心").waitFor();
  const back = page.getByRole("button", { name: "返回", exact: true });
  assert(await back.isDisabled());
  await text("输入").click();
  await text("输入").click(); // a repeated tab does not add a history entry
  await back.click();
  assert.equal(await text("概览").getAttribute("aria-current"), "page");
  assert(await back.isDisabled());
  await text("核心离线").first().waitFor();
  assert.deepEqual(await page.evaluate(() => window.calls), ["status"]);
  await text("重新连接").click();
  const failure = text("启动串流核心失败，找不到 psvrp-core.exe。");
  await failure.waitFor();
  // Observe another automatic poll. It must not spawn a core or hide the error.
  await page.waitForFunction(() => window.calls.at(-1) === "status");
  assert(await failure.isVisible());
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "restart_core").length), 1);
  for (const [width, height] of [[640, 480], [1024, 680]]) {
    await page.setViewportSize({ width, height });
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }
  await text("设置").click();
  assert(await failure.isVisible());
  assert.equal(await sharing.count(), 0);
  assert.equal(await privateMode.count(), 0);
  await text("环境").click();
  assert(await failure.isVisible());
  assert.equal(await page.getByRole("switch", { name: "空间对齐" }).count(), 0);
  await text("输入").click();
  assert(await failure.isVisible());
  assert.equal(await text("导入模块").count(), 0);
  await text("音频").click();
  assert(await playback.isDisabled());
  assert(await failure.isVisible());
  await page.evaluate(() => {
    window.restartResult = {
      phase: "listening", peer: null,
      share_inputs: false, sharing_error: null,
      video: { scale: 200, foveated: true, quad_views: false, legend_plus: true, outer: 40, inner: 100, codec: "avc", preset: 1, render_size: 5184, mbps: 600 },
      stream: {
        address: "192.168.1.2", error: null, active_video: null, gaze_active: false, hfov_deg: null,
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
  await text("重新检测").waitFor();
  assert(await playback.isChecked());
  assert(await mic.isDisabled());

  // A saved device is retained even when unplugged. New choices must be live.
  const output = page.getByLabel("Windows 播放设备");
  const source = page.getByLabel("麦克风处理模式");
  assert.equal(await output.inputValue(), "");
  assert.equal(await source.inputValue(), "UNPROCESSED");
  assert.equal(await source.locator("option").count(), 4);
  await output.selectOption("speaker-1");
  await page.evaluate(() => { window.testState.outputs = []; });
  await text("重新检测").click();
  assert.equal(await output.inputValue(), "speaker-1");
  assert(await text("保存设置").isDisabled());
  await page.evaluate(() => window.testState.outputs.push({ id: "speaker-1", name: "Speakers" }));
  await text("重新检测").click();
  assert.equal(await output.inputValue(), "speaker-1");
  assert(await text("保存设置").isEnabled());

  // Refreshes must preserve unapplied edits. No input is needed for playback.
  await playback.click();
  await text("重新检测").click();
  assert(!(await playback.isChecked()));
  await text("保存设置").click();
  await text("音频设置已保存").waitFor();
  assert.deepEqual(await page.evaluate(() => window.changes), [
    { downlink: false, uplink: false, device_id: null, output_id: "speaker-1", mic_source: "UNPROCESSED" },
  ]);

  await page.evaluate(() => window.testState.devices.push({ id: "mic", name: "Virtual mic" }));
  await text("重新检测").click();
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
  await page.getByText(/本机地址.*192\.168\.1\.2/).waitFor();
  const guidance = text("请在头显端选择这台电脑。");
  const exitReminder = page.getByText(/请先退出 SteamVR/);
  await guidance.waitFor(); // Older cores don't report SteamVR activity.
  await page.evaluate(() => { window.testState.stream.steamvr_running = true; });
  await text("刷新状态").click();
  await exitReminder.waitFor();
  await page.evaluate(() => { window.testState.stream.error = "头显连接失败。"; });
  await text("刷新状态").click();
  await text("头显连接失败。").waitFor();
  assert.equal(await exitReminder.count(), 0);
  await page.evaluate(() => { window.testState.stream.error = null; });
  await text("刷新状态").click();
  await exitReminder.waitFor();
  await page.evaluate(() => { window.testState.stream.steamvr_running = false; });
  await guidance.waitFor({ timeout: 6000 }); // Normal polling clears the warning.
  assert.equal(await exitReminder.count(), 0);
  assert(!(await page.evaluate(() => window.calls.includes("start_stream"))));
  await text("等待连接").waitFor();
  await text("关闭服务").click();
  await text("串流服务已关闭").waitFor();
  await text("开启服务").click();
  await text("等待头显连接").waitFor();
  await text("画面").click();
  await text("5184 × 5184").waitFor();
  await text("2160 × 2160").waitFor();
  await text("参考视场 105°").waitFor();
  assert.equal(await page.getByText(/注视点编码|授权后高清区|双眼投影|OpenXR|AADT/).count(), 0);
  const format = page.getByRole("group", { name: "编码格式" });
  const preset = page.getByRole("group", { name: "编码质量" });
  const avc = format.getByRole("radio", { name: /AVC.*H\.264/ });
  const hevc = format.getByRole("radio", { name: /HEVC.*H\.265/ });
  const p1 = preset.getByRole("radio", { name: /P1.*速度优先/ });
  const p3 = preset.getByRole("radio", { name: /P3.*均衡/ });
  const p5 = preset.getByRole("radio", { name: /P5.*质量优先/ });
  assert.equal(await format.getByRole("radio").count(), 2);
  assert.equal(await preset.getByRole("radio").count(), 3);
  assert(await avc.isChecked());
  assert(await p1.isChecked());
  assert.equal(await page.getByRole("switch").count(), 0);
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
  await text("24.7").waitFor();
  await page.waitForTimeout(230);
  assert.equal(await videoWrites(), beforeDrag);
  await page.mouse.up();
  await page.waitForFunction(() => window.testState.video.render_size === 2592);
  assert.equal(await videoWrites(), beforeDrag + 1);
  assert.equal(await page.evaluate(() => window.testState.video.outer), 60);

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
    scale: 200, foveated: true, quad_views: false, legend_plus: true, outer: 40, inner: 100, codec: "avc", preset: 1, render_size: 5184, mbps: 550,
  });
  await page.evaluate(() => {
    const state = window.testState;
    state.phase = "streaming";
    state.peer = "192.168.1.3";
    Object.assign(state.stream, {
      active_video: structuredClone(state.video), gaze_active: true, hfov_deg: 100, vrs_supported: true,
      hands_enabled: true, hands_active: [true, false],
      dynamic_supported: true, hevc_supported: true, frames: 90, fps: 90, encode_us: 1250,
    });
  });
  await text("刷新状态").click();
  await text("眼动跟随").waitFor();
  await text("51.8").waitFor();
  await text("当前会话 · 传奇+ · 550 Mbps · AVC P1").waitFor();
  await page.getByText(/切换画质档位或编码格式可能短暂黑屏/).waitFor();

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
    ...await page.evaluate(() => window.testState.stream.active_video), render_size: 2208, outer: 60,
  });
  await page.evaluate(() => {
    window.holdVideo = false;
    window.testState.stream.active_video = structuredClone(window.testState.video);
  });
  await text("当前会话 · 高清 · 550 Mbps · HEVC P1").waitFor({ timeout: 1200 });
  await text("2208 × 2208").waitFor();
  await text("1104 × 1104").waitFor();
  await text("22.1").waitFor();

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

  // A legacy headset keeps receiving AVC and accepts live bitrate and preset changes.
  await page.evaluate(() => {
    window.testState.stream.dynamic_supported = false;
    window.testState.stream.hevc_supported = false;
  });
  await text("刷新状态").click();
  await page.getByText(/画质档位与编码格式将在下次新会话生效/).waitFor();
  await hevc.check();
  await p5.check();
  await quality.fill("5");
  await rate.fill("575");
  await text("当前会话 · 高清 · 575 Mbps · AVC P5").waitFor();
  await page.getByText(/当前头显不支持 HEVC，本次使用 AVC/).waitFor();
  assert.equal(await page.getByText(/编码格式将在下次新会话生效/).count(), 0);
  assert.equal(await page.evaluate(() => window.testState.video.codec), "hevc");
  assert(await hevc.isChecked());
  assert.equal(await quality.inputValue(), "5");
  assert.equal(await text("正在应用…").count(), 0);
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await text("刷新状态").click();
  await page.getByText(/头显待机，等待重连/).waitFor();
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.stream.video_error = "调整码率失败";
  });
  await text("刷新状态").click();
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
  await text("刷新状态").click();
  await page.waitForFunction(() => !!window.releasePoll);
  await rate.fill("625");
  await text("当前会话 · 超高清+ · 625 Mbps · HEVC P5").waitFor();
  assert.equal(await page.getByText(/当前头显不支持 HEVC/).count(), 0);
  await page.evaluate(() => { window.pausePoll = false; window.releasePoll(); window.releasePoll = null; });
  assert.equal(await page.getByRole("alert").count(), 0);

  // Peripheral shading is a read-only result of negotiation.
  const beforeVrs = await page.evaluate(() => structuredClone(window.testState));
  const startVrs = await page.evaluate(() => window.calls.length);
  await text("VRS 2 × 2").waitFor();
  assert.equal(await page.getByRole("switch").count(), 0);
  await page.evaluate(() => { window.testState.stream.vrs_supported = false; });
  await text("刷新状态").click();
  await text("逐像素").waitFor();
  assert.equal(await page.getByRole("switch").count(), 0);
  await page.evaluate(() => { window.testState.stream.vrs_supported = true; });
  await text("刷新状态").click();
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
  await text("刷新状态").click();
  await text("音频").click();
  await text("当前使用 Virtual mic · 原始采集").waitFor();
  await text("新设置将在下次连接时使用。").waitFor();
  assert.equal(await source.inputValue(), "VOICE_RECOGNITION");
  await page.evaluate(() => {
    window.testState.active_audio.mic_source = "VOICE_RECOGNITION";
    window.testState.uplink_active = false;
    window.testState.audio_error = "头显未授权录音。";
    window.testState.outputs = [];
  });
  await text("重新检测").click();
  await text("头显未授权录音。").waitFor();
  await text("未传输").waitFor();
  assert(await playback.isDisabled());
  await source.selectOption("MIC");
  assert(await text("保存设置").isEnabled());
  await text("还原").click();
  await page.evaluate(() => {
    window.testState.audio_error = null;
    window.testState.outputs.push({ id: "speaker-1", name: "Speakers" });
  });
  await text("重新检测").click();
  assert.equal(await page.getByRole("alert").count(), 0);

  // Sharing changes apply immediately without modifying audio drafts or video.
  await playback.click();
  assert(await playback.isChecked());
  const before = await page.evaluate(() => structuredClone(window.testState));
  const offset = await page.evaluate(() => window.calls.length);
  await text("设置").click();
  await page.getByText(/Windows 登录会话.*共享内存.*授权.*双手关节与捏合强度/).waitFor();
  assert.equal(await text("手势模块").count(), 0);
  assert.equal(await page.getByText(/注视点编码|双眼投影/).count(), 0);
  assert(!(await sharing.isChecked()));
  await page.setViewportSize({ width: 640, height: 480 });
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert(await sharing.evaluate(button => button.getBoundingClientRect().right <= innerWidth));
  await page.evaluate(() => { window.rejectSharing = true; });
  await sharing.click();
  await text("无法保存共享设置。").waitFor();
  assert(!(await sharing.isChecked()));
  // A slow poll started before saving must not replace the confirmed setting.
  await page.evaluate(() => { window.rejectSharing = false; window.pausePoll = true; });
  await text("刷新状态").click();
  await page.waitForFunction(() => !!window.releasePoll);
  await sharing.click();
  assert(await sharing.isChecked());
  await page.evaluate(() => { window.pausePoll = false; window.releasePoll(); });
  assert(await sharing.isChecked());
  assert.equal(await page.getByRole("alert").count(), 0);
  assert.deepEqual(await page.evaluate(() => window.testState), { ...before, share_inputs: true });
  await page.evaluate(() => { window.testState.sharing_error = "共享内存不可用。"; });
  await text("刷新状态").click();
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
  await checkAlignment(page, text);
  await checkGestures(page, text);
  await checkHeadsetSetup(page, text);
  await text("音频").click();
  assert(await playback.isChecked());
  assert.equal(await output.inputValue(), "speaker-1");
  assert.equal(await source.inputValue(), "VOICE_RECOGNITION");
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await text("还原").click();
  await text("画面").click();
  assert.equal(await rate.inputValue(), "625");
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert(await text("VRS 2 × 2").evaluate(label => label.getBoundingClientRect().right <= innerWidth));
  assert(await rate.evaluate(input => input.getBoundingClientRect().right <= innerWidth));
  assert(await quality.evaluate(input => input.getBoundingClientRect().right <= innerWidth));
  assert(await hevc.isChecked());
  assert(await p5.isChecked());
  assert(await p5.evaluate(input => input.getBoundingClientRect().bottom <= innerHeight));
  assert(await text("VRS 2 × 2").evaluate(label => label.getBoundingClientRect().bottom <= innerHeight));
  assert.equal(await quality.inputValue(), "5");
  assert.equal(await page.evaluate(() => window.testState.video.mbps), 625);
  await page.evaluate(() => { window.testState.stream.gaze_active = false; });
  await text("刷新状态").click();
  await text("暂无眼动数据 · 固定中心").waitFor();
  await page.evaluate(() => {
    window.testState.stream.active_video = structuredClone(window.testState.video);
    window.testState.stream.gaze_active = true;
  });
  await text("刷新状态").click();
  await text("625 Mbps").waitFor();
  await text("眼动跟随").waitFor();
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "start_stream").length), 1);
  assert.equal(await page.evaluate(() => window.calls.filter(c => c === "stop_stream").length), 1);
  await text("概览").click();
  await page.evaluate(() => {
    window.testState.phase = "reconnecting";
    window.testState.stream.error = "与头显的连接已中断。";
    window.rejectStop = true;
  });
  await text("刷新状态").click();
  await text("头显待机").waitFor();
  assert(await page.getByText(/SteamVR 保持运行，等待原头显重连/).isVisible());
  assert(await page.getByText(/停止串流或退出 PSVRP 会关闭/).isVisible());
  assert.equal(await page.getByText(/30 秒|头显驱动已就绪/).count(), 0);
  const stop = text("停止串流");
  assert(await stop.isEnabled());
  assert(await stop.evaluate(button => button.getBoundingClientRect().bottom <= innerHeight));
  await stop.click();
  await text("关闭本次 SteamVR 会话失败。").waitFor();
  assert(await stop.isEnabled());
  await page.evaluate(() => { window.rejectStop = false; });
  await text("停止串流").click();
  await text("串流服务已关闭").waitFor();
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

async function checkSteamVrMode(page, text, toggle, sharing) {
  const start = await page.evaluate(() => window.calls.length);
  const pending = page.getByText(/在概览页停止串流，再开启服务并重新连接头显/);
  assert(!(await toggle.isChecked()));
  assert(await page.getByText(/默认沿用.*SteamVR 设置、输入绑定和其他驱动.*跳过 PICO Connect 驱动.*外部驱动只加载 PSVRP/).isVisible());
  assert(await page.getByText(/下次启动将使用个人环境/).isVisible());
  assert.equal(await page.getByText(/请先退出 SteamVR/).count(), 0);
  assert.equal(await pending.count(), 0);

  await page.evaluate(() => {
    window.testState.stream.private_steamvr = false;
    window.rejectMode = true;
  });
  await text("刷新状态").click();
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
  assert(await page.getByText(/本次使用个人环境.*下次启动 SteamVR 时将切换到私有实例/).isVisible());
  assert.equal(await page.getByRole("alert").count(), 0);
  assert.deepEqual(await page.evaluate(() => window.testState), { ...before, private_steamvr: true });
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert(await toggle.evaluate(b => b.getBoundingClientRect().right <= innerWidth));
  assert(await pending.evaluate(n => n.getBoundingClientRect().bottom <= innerHeight));

  // A short disconnect keeps the current SteamVR session, so the preference
  // must not be treated as active until the core reports that it is.
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await text("刷新状态").click();
  assert(await pending.isVisible());
  await page.evaluate(() => {
    window.testState.phase = "listening";
    window.testState.stream.private_steamvr = null;
    window.testState.stream.steamvr_running = true;
  });
  await text("刷新状态").click();
  await page.getByText(/下次启动将使用私有实例/).waitFor();
  await page.getByText(/请先退出 SteamVR/).waitFor();
  await page.evaluate(() => { window.testState.stream.steamvr_running = null; });
  await text("刷新状态").click();
  await page.getByText(/请先退出 SteamVR/).waitFor({ state: "detached" });
  assert.equal(await pending.count(), 0);
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.stream.private_steamvr = true;
  });
  await text("刷新状态").click();
  await page.getByText(/本次使用私有实例/).waitFor();
  assert.equal(await pending.count(), 0);
  await toggle.click();
  assert(!(await toggle.isChecked()));
  assert(await page.getByText(/本次使用私有实例.*下次启动 SteamVR 时将切换到个人环境/).isVisible());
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
  assert(await text("环境设置").isVisible());
  assert.equal(await text("环境").getAttribute("aria-current"), "page");
  assert(await text("当前核心不支持空间对齐，请更新桌面程序。").isVisible());
  assert.equal(await toggle.count(), 0); // A core without this optional feature.
  const start = await page.evaluate(() => {
    window.beforeAlignment = structuredClone(window.testState);
    Object.assign(window.testState, {
      private_steamvr: true, phase: "listening",
      alignment: {
        enabled: false, catalog_ready: false, cached: false, phase: "disabled", message: "", devices: 0,
        saved: 1, applied: false, can_add: false, can_cancel: false, can_pause: false, can_resume: false,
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
  await text("刷新状态").click();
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
  assert(await page.getByText(/锚点和校准保存在头显上/).isVisible());
  await page.evaluate(() => {
    window.testState.private_steamvr = false;
    window.rejectAlignment = true;
  });
  await text("刷新状态").click();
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
  await text("刷新状态").click();
  assert.equal(await room.count(), 0);
  assert(await page.getByText(/旧版头显客户端请更新后重连/).isVisible());
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { phase: "syncing", catalog_ready: true });
  });
  await text("刷新状态").click();
  assert(await text("正在同步锚点").isVisible());
  assert(await remove.isDisabled());
  assert(await room.getByRole("button", { name: "重命名" }).isDisabled());
  assert(await text("添加锚点").isDisabled());
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { phase: "ready", can_add: false });
  });
  await text("刷新状态").click();
  assert(await toggle.isDisabled());
  assert(await text("添加锚点").isDisabled());
  assert(await page.getByText(/保存锚点需要至少一台基站的有效位姿/).isVisible());
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { can_add: true, valid_stations: 1 });
  });
  await text("刷新状态").click();
  assert(await text("添加锚点").isEnabled());
  assert.equal(await page.getByText(/保存锚点需要至少一台基站/).count(), 0);
  const staticHint = /请确认校准仍适用.*优先读取 Space Calibrator 已保存的静态档案.*无需打开应用.*若档案不匹配.*临时原点.*撤销外部偏移/;
  assert(await page.getByText(staticHint).isVisible());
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
  assert(await remove.isDisabled());
  await page.evaluate(() => { window.testState.alignment.phase = "measuring"; });
  await text("正在读取校准").waitFor({ timeout: 2500 }); // No manual refresh.
  await text("取消操作").click();
  await text("已就绪").waitFor();

  await page.evaluate(() => {
    const state = window.testState.alignment;
    Object.assign(state, {
      phase: "active", can_pause: true, applied: true, can_add: false,
      station_universe: "18446744073709551615", station_status_known: true, online_stations: 1, valid_stations: 0,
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
  await text("刷新状态").click();
  await text("已对齐").waitFor();
  assert(await text("当前使用").isVisible());
  assert(await room.getByText(/当前没有基站上报有效位姿/).isVisible());
  assert(await text("当前基站在线 1 台 · 位姿有效 0 台").isVisible());
  assert(await page.getByText(/驱动暂未提供有效的位置和朝向/).isVisible());
  assert(await text("已保存 3 台基站（保存时驱动位姿有效 2 台）").isVisible());
  assert(await page.getByText(/旧版头显客户端请更新后重连/).isVisible());
  assert.equal(await deleteAnchor.count(), 0);
  assert(await remove.isEnabled());
  assert(await text("添加锚点").isDisabled());
  assert(await page.getByText(/保存锚点需要至少一台基站的有效位姿/).isVisible());
  assert.equal(await text("绑定对齐").count(), 0);
  assert.equal(await page.getByText(staticHint).count(), 0);
  const preview = page.getByRole("button", { name: "在头显中预览" });
  assert.equal(await preview.count(), 0); // Older connected headset.
  await page.evaluate(() => {
    window.testState.alignment.anchors.forEach(a => { a.can_preview = true; });
  });
  await text("刷新状态").click();
  assert.equal(await preview.count(), 2);
  assert(await page.getByText(/预览会暂停串流.*退出预览后会自动恢复串流/).isVisible());
  assert.match(await preview.first().getAttribute("title"), /预览会暂停串流.*退出预览后会自动恢复串流/);
  await row("abcd1234").getByRole("button", { name: "在头显中预览" }).click();
  await text("正在请求预览").waitFor();
  assert(await toggle.isDisabled());
  assert.equal(await preview.count(), 0);
  assert.equal(await page.getByRole("dialog").count(), 0);
  assert(await remove.isDisabled());
  await page.evaluate(() => { window.testState.alignment.phase = "active"; });
  await text("刷新状态").click();
  await checkAnchorComparison(page, room);
  await checkStations(page);
  assert(await text("添加锚点").isEnabled());
  assert(await page.getByText(/新锚点将使用当前对齐/).isVisible());
  assert.equal(await text("更新锚点").count(), 0);
  await text("绑定对齐").click();
  assert(await page.getByRole("dialog").getByText(/将使用当前对齐.*仅保存当前位姿有效的基站.*位置和朝向/).isVisible());
  await text("确认绑定").click();
  await text("共 2 个 · 已绑定 2 · 已定位 2").waitFor();
  await text("暂停对齐").click();
  await text("恢复自动对齐").click();
  await page.evaluate(() => {
    const state = window.testState.alignment;
    Object.assign(state, {
      phase: "active", applied: true, can_add: true, can_pause: true,
      position_error_mm: 63.17, angle_error_deg: 4, message: "已按锚点对齐。", valid_stations: 1,
    });
    state.anchors.forEach(a => { a.can_delete = true; });
    state.stations[0].valid = true;
    Object.assign(state.anchors[0], { selected: true, can_update: false, warning: "此锚点与其他锚点的对齐结果冲突。", station_summary: "" });
  });
  await text("刷新状态").click();
  await text("已对齐").waitFor();
  assert(await text("添加锚点").isEnabled());
  assert(await text("当前使用").isVisible());
  assert(await text("63.2 mm").isVisible());
  assert(await text("4.00°").isVisible());
  assert(await text("此锚点与其他锚点的对齐结果冲突。").isVisible());
  assert(await text("当前基站在线 1 台 · 位姿有效 1 台").isVisible());
  assert.equal(await page.getByText(/驱动暂未提供有效的位置和朝向/).count(), 0);
  assert(await text("已保存 3 台基站（保存时驱动位姿有效 2 台）").isVisible());
  assert.equal(await page.getByText(/旧版头显客户端/).count(), 0);
  await text("概览").click();
  assert(await page.getByRole("alert").filter({ hasText: "对齐仍生效。此锚点与其他锚点的对齐结果冲突。" }).isVisible());
  await text("查看锚点").click();
  assert.equal(await page.evaluate(() => document.activeElement.id), "anchors-title");
  assert(await text("空间锚点").evaluate(el => el.getBoundingClientRect().top < innerHeight));
  await text("暂停对齐").click();
  await page.evaluate(() => {
    Object.assign(window.testState.alignment.anchors[0], { selected: false, can_update: true });
  });
  await text("刷新状态").click();
  for (const width of [1024, 700, 640]) {
    await page.setViewportSize({ width, height: 480 });
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth &&
      [...document.querySelectorAll("main, main li")].every(e => e.scrollWidth <= e.clientWidth + 1)));
  }
  await text("更新锚点").click();
  assert(await page.getByText(/将替换此锚点的对齐和基站记录/).isVisible());
  assert(await page.getByRole("dialog").getByText(staticHint).isVisible());
  await text("确认更新").click();
  await text("此锚点与其他锚点的对齐结果冲突。").waitFor({ state: "detached" });
  const second = row("abcd1234");
  const deleteSecond = second.getByRole("button", { name: "删除锚点" });
  await deleteSecond.click();
  assert(await page.getByText(/永久删除头显中的空间锚点、名称和校准数据.*需要重新校准/).isVisible());
  // The pending destructive action must close on loss of visibility or support.
  await page.evaluate(() => { window.testState.alignment.anchors[1].can_delete = false; });
  await text("确认删除锚点").waitFor({ state: "detached", timeout: 2500 });
  await page.evaluate(() => {
    const state = window.testState.alignment;
    Object.assign(state, { phase: "ready", can_add: true, can_pause: true, message: "" });
    state.anchors[1].can_delete = true;
    state.anchors.push({
      target: "4".repeat(32), anchor: "bef00461", name: "", saved: false, visible: false,
      selected: false, stations: 0, live_stations: 0, can_update: true, can_delete: true, can_preview: true, warning: "",
    });
  });
  await text("刷新状态").click();
  await deleteSecond.click();
  await text("确认删除锚点").click();
  await text("正在删除锚点").waitFor();
  assert(await remove.isDisabled());
  assert(await text("添加锚点").isDisabled());
  assert(await second.isVisible());
  assert.equal(await deleteAnchor.count(), 0);
  await page.evaluate(() => { window.acknowledgeDelete(); });
  await text("刷新状态").click();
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
  await text("刷新状态").click();
  await unbound.getByRole("button", { name: "删除锚点" }).click();
  assert(await page.getByText(/尚未绑定对齐/).isVisible());
  await text("确认删除锚点").click();
  await text("正在删除锚点").waitFor();
  await page.evaluate(() => { window.acknowledgeDelete(); });
  await text("刷新状态").click();
  assert.equal(await unbound.count(), 0);
  await text("共 1 个 · 已绑定 1 · 已定位 1").waitFor();
  await remove.click();
  // A pending confirmation must not transfer to another record with the same short ID.
  await page.evaluate(() => { window.testState.alignment.anchors[0].target = "3".repeat(32); });
  await text("确认解除绑定").waitFor({ state: "detached", timeout: 2500 });
  await page.evaluate(() => { window.testState.alignment.anchors[0].visible = false; });
  await text("刷新状态").click();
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
  await checkCachedAnchors(page, text, room);
  assert.deepEqual(await page.evaluate(() => window.alignmentChanges), [
    { enabled: true }, { enabled: true },
    { action: "rename", target: "1".repeat(32), name: longName },
    { action: "rename", target: "1".repeat(32), name: longName },
    { action: "add" }, { action: "cancel" },
    { action: "preview", target: "2".repeat(32) },
    { action: "update", target: "2".repeat(32) }, { action: "pause" }, { action: "resume" }, { action: "pause" },
    { action: "update", target: "1".repeat(32) }, { action: "delete", target: "2".repeat(32) },
    { action: "rename", target: "4".repeat(32), name: "另一间房" },
    { action: "delete", target: "4".repeat(32) }, { action: "forget", target: "3".repeat(32) },
  ]);
  assert(await page.evaluate(offset => window.calls.slice(offset)
    .every(cmd => ["status", "set_alignment", "alignment_action", "alignment_details"].includes(cmd)), start));
  await checkManualCalibration(page, text);
  await page.evaluate(() => { window.testState = window.beforeAlignment; });
  await text("刷新状态").click();
}

async function checkManualCalibration(page, text) {
  const serial = "LHR-TRACKER";
  const id = 17;
  const target = "a".repeat(32);
  await page.evaluate(({ serial, target }) => {
    window.manualChanges = [];
    window.testState.phase = "streaming";
    Object.assign(window.testState.alignment, {
      enabled: true, catalog_ready: true, cached: false, phase: "ready", can_manual: true,
      message: "", valid_stations: 1, can_add: true, can_cancel: false,
      targets: [
        { serial: "LHR-INDEX", role: "left", tracker: false, valid: false },
        { serial, role: "", tracker: true, valid: true },
      ],
      anchors: [{ target, name: "测试", visible: true, saved: true, anchor: "aa", can_delete: true, can_update: true }],
    });
  }, { serial, target });
  await text("刷新状态").click();
  const reply = state => page.evaluate(s => { window.manualReply = s; }, state);
  const choose = page.getByLabel("Lighthouse 采样设备");
  const origin = page.getByRole("combobox", { name: "起点" });
  const start = text("开始校准");
  const sample = text("采样");
  assert.equal(await origin.inputValue(), "current");
  assert(await page.getByText(/外部粗校可保持生效.*缩放设为 1/).isVisible());
  assert(await start.isDisabled());
  await choose.selectOption("LHR-INDEX");
  assert(await choose.getByText(/左手柄.*LHR-INDEX.*未定位/).count());
  assert(await start.isDisabled());
  await choose.selectOption(serial);
  const manual = { id, serial, offset_mm: [0, 0, 0], ready: true, fitted: false, external: true, points: [], message: "" };
  await reply({ phase: "manual", can_manual: false, can_add: false,
    manual: { ...manual, external: false, measuring: true, ready: false } });
  await start.click();
  assert.equal(await choose.count(), 0);
  assert(await page.getByText(/正在读取粗校偏移/).isVisible());
  assert(await text("结束校准").isEnabled());
  assert(await sample.isDisabled());
  assert(await text("归零").isDisabled());
  assert(await page.getByRole("button", { name: "X 轴加100 毫米" }).isDisabled());
  await page.evaluate(m => { window.testState.alignment.manual = m; }, manual);
  await page.getByText(/起点 · 当前外部粗校.*归零/).waitFor();
  assert(await page.getByText(/保存完整拟合结果后.*撤销外部偏移.*恢复自动对齐/).isVisible());
  assert(await text("添加锚点").isDisabled());
  assert(await text("解除绑定").isDisabled());
  assert.equal(await text("删除锚点").count(), 0);
  assert.equal(await text("更新锚点").count(), 0);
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
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }
  await reply({ manual: { ...manual, fitted: true }, can_add: true });
  await text("应用拟合").click();
  assert.equal(await sample.count(), 0);
  assert(await text("添加锚点").isEnabled());
  await text("更新锚点").click();
  assert(await page.getByRole("dialog").getByText(/将使用手动拟合结果/).isVisible());
  assert(await page.getByRole("dialog").getByText(/保存后请先撤销外部偏移，再恢复自动对齐/).isVisible());
  // Lost tracking must cancel the pending save and prevent new writes.
  await page.evaluate(() => { window.testState.alignment.manual.ready = false; });
  await text("确认更新").waitFor({ state: "detached", timeout: 2500 });
  assert(await text("添加锚点").isDisabled());
  await page.evaluate(() => { window.testState.alignment.manual.ready = true; });
  await text("更新锚点").click();
  await text("确认更新").click();
  await text("添加锚点").click();
  await reply({ manual, can_add: false });
  await text("继续调整").click();
  await page.getByRole("button", { name: "删除采样点 2" }).click();
  await text("结束校准").click();
  assert(await sample.isDisabled());
  await reply({ manual: null, phase: "ready", can_manual: true });
  await text("确认结束").click();
  await choose.waitFor();
  assert.equal(await choose.inputValue(), "");
  await choose.selectOption(serial);
  await origin.selectOption("saved");
  assert(await page.getByText(/从 Space Calibrator 保存的静态档案开始微调/).isVisible());
  await reply({ manual: { ...manual, id: id + 1, external: false, saved: true, points: [], fit: null }, phase: "manual" });
  await start.click();
  assert(await page.getByText(/起点 · Space Calibrator 档案/).isVisible());
  assert.equal(await page.getByText(/请保持外部粗校生效/).count(), 0);
  assert(await text("结束校准").isVisible());
  assert.equal(await text("确认结束").count(), 0);
  assert(await text("采样点 · 0").isVisible());
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await text("刷新状态").click();
  assert.equal(await sample.count(), 0);
  assert.equal(await text("手动多点校准").count(), 0);
  assert.deepEqual(await page.evaluate(() => window.manualChanges), [
    { action: "start", serial }, { action: "offset", id, offset_mm: [100, 0, 0] },
    { action: "offset", id, offset_mm: [105.5, 0, 0] }, { action: "offset", id, offset_mm: [105.5, -10, 0] },
    { action: "offset", id, offset_mm: [105.5, -10, 1] }, { action: "offset", id, offset_mm: [0, 0, 0] }, { action: "center", id },
    ...Array(3).fill({ action: "sample", id }), { action: "apply", id },
    { action: "save", id, target }, { action: "save", id }, { action: "adjust", id },
    { action: "remove", id, index: 1 }, { action: "end", id }, { action: "start", serial, saved: true },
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
    await page.getByText("刷新状态", { exact: true }).click();
    assert(await room.getByText(summary).isVisible());
    assert.equal(await room.locator(".row-warning").count(), count === 2 ? 1 : 0);
    if (count === 2) {
      assert(await page.getByText("已对齐", { exact: true }).isVisible());
      assert(await room.getByText("当前使用").isVisible());
      assert(await page.getByRole("button", { name: "暂停对齐" }).isEnabled());
      const warning = await room.locator(".row-warning").innerText();
      await page.getByText("概览", { exact: true }).click();
      const notice = page.getByRole("alert").filter({ hasText: "对齐仍生效。" + warning.trim() });
      assert(await notice.isVisible());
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
  assert(await check.getByText(/相对其他共同基站的最大位置和角度偏差/).isVisible());
  assert.match(await rows.first().innerText(), /相对位置差.*36\.0 mm.*相对角度差.*0\.60°.*与 LHB-5/s);
  assert.match(await rows.nth(1).innerText(), /与 LHB-3/);
  assert.equal(await check.getByText("未比对").count(), 2);
  assert.match(await rows.last().innerText(), /LHB-019ABE35.*仅当前房间有记录/s);
  assert(!/mm|°/.test(await rows.last().innerText()));
  assert(await check.evaluate(el => el.scrollWidth <= el.clientWidth + 1 &&
    [...el.querySelectorAll("li")].every(row => row.scrollWidth <= row.clientWidth + 1)));
  assert.deepEqual(page.viewportSize(), { width: 640, height: 480 });
  assert.deepEqual(await dialog.locator("h3").allTextContents().then(headings =>
    headings.map(h => h.trim().slice(0, 4))), ["相对变换", "基站比对", "基站位姿"]);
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
  await page.getByText("刷新状态", { exact: true }).click();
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
  assert(await page.getByText(/仅驱动上报的有效位姿参与比对/).isVisible());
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
  assert.equal(await first.getByRole("cell").nth(2).getAttribute("title"), null);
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
  assert(await page.getByText(/历史方差估算，不代表当前精度.*平方米.*尚未确认/).isVisible());
  const estimate = row("LHB-2").getByRole("cell").nth(2);
  assert.equal(await estimate.innerText(), "—");
  assert.equal(await estimate.getAttribute("title"), null);
  assert.equal(await row("LHB-3").getByRole("cell").nth(2).innerText(), "—");
  await page.evaluate(() => { window.testState.alignment.stations[0].database_variance = 0.0000240486934; });
  await first.getByText("约 4.904 mm").waitFor({ timeout: 2500 });
  assert.match(await first.getByRole("cell").nth(2).getAttribute("title"), /历史方差原值.*0\.0000240486934/);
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
  await text("刷新状态").click();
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
  assert.equal(await dialog.getByText("历史数据库", { exact: true }).count(), 2);
  await page.keyboard.press("Escape");
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    // A new connection must not edit cached entries even if other flags allow it.
    Object.assign(window.testState.alignment, { phase: "syncing", catalog_ready: true });
  });
  await text("刷新状态").click();
  assert(await inspect.isEnabled());
  assert(await text("解除绑定").isDisabled());
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { phase: "ready", can_cancel: false, can_add: true });
  });
  await text("刷新状态").click();
  assert(await text("添加锚点").isDisabled());
  assert(await text("解除绑定").isDisabled());
  assert.equal(await text("在头显中预览").count(), 0);
  await page.evaluate(() => {
    Object.assign(window.testState.alignment, { cached: false, saved: 0, anchors: [] });
  });
  await text("刷新状态").click();
  await text("共 0 个 · 已绑定 0 · 已定位 0").waitFor();
  assert.equal(await text("上次同步 · 只读").count(), 0);
  assert.equal(await room.count(), 0);
}

async function checkAnchorDetails(page, room) {
  const dialog = page.getByRole("dialog", { name: "锚点详细信息" });
  const open = room.getByRole("button", { name: "详细信息" });
  await open.click();
  await dialog.getByText("0a36fd28-fcac-4314-a08b-4e65ab76caf0").waitFor();
  assert(await dialog.getByText("calibration_v1").isVisible());
  assert(await dialog.getByText("修订号 17").isVisible());
  assert(await dialog.getByText("18446744073709551615").isVisible());
  assert(await dialog.getByText("未定位 · 已绑定").isVisible());
  assert.equal(await dialog.getByText("LHB-3").count(), 2);
  assert(await dialog.getByText("LHB-5").isVisible());
  assert.equal(await dialog.getByText("历史数据库", { exact: true }).count(), 2);
  assert.equal(await dialog.getByText("保存时驱动", { exact: true }).count(), 2);
  assert(await dialog.getByText(/历史数据库坐标不参与比对/).isVisible());
  const matrix = dialog.locator("details").filter({ hasText: "Lighthouse → 锚点" });
  const coordinates = await matrix.locator("summary").innerText();
  assert.match(coordinates, /-9\.010.*2\.123.*0\.187/s);
  assert.match(coordinates, /偏航\s*90\.00°.*俯仰\s*0\.00°.*滚转\s*0\.00°/s);
  assert(await dialog.getByText(/Y-X-Z 内旋/).isVisible());
  assert(await dialog.getByText(/滚转合并到偏航/).isVisible());
  const previews = dialog.locator("summary");
  assert.equal(await previews.count(), 5);
  assert.equal(await dialog.locator("details[open]").count(), 0);
  assert.match(await previews.last().innerText(), /偏航\s*-180\.00°.*滚转\s*-180\.00°/s);
  assert(!(await previews.nth(1).innerText()).includes("-0.000"));
  assert.deepEqual(page.viewportSize(), { width: 640, height: 480 });
  assert(await previews.evaluateAll(rows => rows.every(row => row.scrollWidth <= row.clientWidth + 1)));
  await matrix.locator("summary").click();
  assert(await matrix.locator("pre").isVisible());
  const driver = dialog.locator("details").filter({ hasText: "驱动" }).first();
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
  assert(await dialog.getByText(/多台匹配时联合计算/).isVisible());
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
  const refresh = () => text("刷新状态").click();
  // A previously disabled user opens the panel before starting SteamVR.
  await page.evaluate(() => {
    window.testState.index_fusion = false;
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
  await page.getByText(/首次打开.*只匹配该型号.*自动识别.*学习未知手柄/).waitFor();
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
  assert.equal(await page.evaluate(() => window.testState.index_fusion), false);
  await page.evaluate(() => { window.testState.private_steamvr = false; });
  await refresh();
}

async function checkHeadsetSetup(page, text) {
  const switchFor = name => page.getByRole("switch", { name, exact: true });
  const passthrough = switchFor("透视");
  const arms = switchFor("手臂透视");
  const overlay = switchFor("不透视 Overlay");
  const projection = switchFor("标定投影");
  const home = switchFor("接管返回主菜单");
  const back = page.getByRole("button", { name: "返回", exact: true });
  const armWarning = page.locator(".arm-alert");
  const mismatch = page.locator("#arms-requirements");
  const jump = text("查看透视设置");
  const configure = page.getByRole("button", { name: "通过 ADB 开启" });
  const addPower = page.getByRole("button", { name: "通过 ADB 加入白名单" });
  const powerNote = page.locator("#dial-setup-note");
  const powerReady = text("「PSVRP 头显输入」已加入电池优化白名单。");
  const refresh = () => text("刷新状态").click();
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
      live: true, extended: true, settings: 0, allow_input: true, accessibility: false,
      service_bound: false, can_open_by_app: true, mask_enabled: null, home: false, passthrough: false,
      arm_supported: true, arm_unavailable: false, arm_active: false,
      focused: true, authorized: false, bound: false, rotating: false, pending: false, failed: false,
      paused: false, navigation: false, intercept: 0, held: 0, events: 0, presses: 0,
    };
  });
  await refresh();
  await passthrough.click();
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
  assert.match(await mismatch.innerText(), /与电脑设置不一致.*ADB.*无法修改/);
  await page.getByText(/断开连接或关闭透视总开关后，自动恢复/).waitFor();
  assert.equal(await page.getByText(/debug\.pxr\.seg\.mask/).count(), 0);
  assert.equal(await page.getByRole("button", { name: /立即应用|前往头显配置/ }).count(), 0);
  await text("概览").click();
  assert.match(await armWarning.innerText(), /与电脑设置不一致.*ADB.*无法修改/);
  await jump.click();
  await mismatch.waitFor();
  assert.equal(await page.evaluate(() => document.activeElement.id), "passthrough-title");
  await back.click();
  assert.equal(await text("概览").getAttribute("aria-current"), "page");
  await back.click();
  await page.evaluate(() => Object.assign(window.testState.headset_setup, {
    can_configure: false, arm_sync_needs_adb: false,
  }));
  await refresh();
  assert.match(await mismatch.innerText(), /无法匹配头显.*重新连接串流/);
  await text("输入").click();
  await page.getByText(/无法匹配头显.*重新连接串流后再通过 ADB 开启无障碍服务/).waitFor();
  assert.equal(await configure.count(), 0);
  await page.evaluate(() => { window.testState.headset_setup.can_configure = true; });
  await refresh();
  await configure.waitFor();
  assert.match(await powerNote.innerText(), /安装「PSVRP 头显输入」.*无障碍服务.*开启时仅将输入组件加入电池优化白名单.*待机耗电/s);
  assert.equal(await addPower.count(), 0);
  await report({ power_allowlisted: true });
  await powerReady.waitFor();
  assert(await configure.isEnabled());
  assert.doesNotMatch(await powerNote.innerText(), /加入电池优化白名单/);
  await report({ power_allowlisted: false });
  assert.equal(await powerReady.count(), 0);
  assert(await home.isEnabled());
  assert.deepEqual(await changes(), [
    ["set_passthrough", { enabled: true, arms: false, protect_overlay: false, projection_correction: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: false, projection_correction: false }],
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
  // An older APK may confirm the grant without reporting its power setting.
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
  await powerReady.waitFor();
  assert.equal(await addPower.count(), 0);
  assert.equal(await text("头显已确认配置。").count(), 0);
  assert(await text("无障碍服务已授权，正在等待服务绑定。").isVisible());
  await page.evaluate(() => { window.testState.headset_setup.message = null; });
  await text("环境").click();
  await page.getByText(/前 5%.*10%.*手臂/).waitFor();
  await page.getByText(/SteamVR 单独合成的浮窗和菜单.*游戏画面/).waitFor();
  await passthrough.click();
  await overlay.click();
  assert(await arms.isChecked());
  assert(await overlay.isChecked());
  assert(!(await passthrough.isChecked()));
  await report({ mask_enabled: false });
  assert.equal(await mismatch.count(), 0);
  await text("概览").click();
  assert.equal(await armWarning.count(), 0);
  await back.click();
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
  await text("头显当前显示全虚拟画面。").waitFor();
  await text("输入").click();
  assert.equal(await text("前往「环境 → 透视」").count(), 0);
  await text("环境").click();
  await report({ passthrough: true, arm_active: true });
  await text("手臂透视已生效。").waitFor();
  await report({ arm_active: false, arm_unavailable: true });
  await page.getByText(/无法使用手臂透视，仍可使用全景透视/).waitFor();
  await text("概览").click();
  assert.match(await armWarning.innerText(), /无法使用手臂透视/);
  await back.click();
  assert.equal(await page.getByText(/不支持浮窗保护/).count(), 0);
  await report({ arm_supported: false, mask_enabled: false });
  await page.getByText(/不支持浮窗保护/).waitFor();
  await report({ extended: false });
  await text("当前头显应用不回报画面状态。").waitFor();
  await page.getByText(/不支持浮窗保护/).waitFor();
  await page.evaluate(() => {
    window.savedInput = window.testState.stream.headset_input;
    delete window.testState.stream.headset_input;
    window.testState.stream.passthrough_supported = false;
  });
  await refresh();
  await page.getByText(/当前头显应用不支持透视/).waitFor();
  assert.equal(await text("等待头显回报画面状态。").count(), 0);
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
  assert.equal(await page.getByText(/请先连接头显|不支持浮窗保护|无法使用手臂透视/).count(), 0);
  await text("概览").click();
  assert.equal(await armWarning.count(), 0);
  assert.deepEqual((await changes()).slice(4), [
    ["set_passthrough", { enabled: false, arms: true, protect_overlay: false, projection_correction: false }],
    ["set_passthrough", { enabled: false, arms: true, protect_overlay: true, projection_correction: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: true, projection_correction: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: true, projection_correction: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: false, projection_correction: false }],
    ["set_passthrough", { enabled: true, arms: false, protect_overlay: false, projection_correction: false }],
    ["set_passthrough", { enabled: false, arms: false, protect_overlay: false, projection_correction: false }],
    ["set_passthrough", { enabled: false, arms: false, protect_overlay: true, projection_correction: false }],
    ["set_passthrough", { enabled: true, arms: false, protect_overlay: true, projection_correction: false }],
    ["set_passthrough", { enabled: true, arms: true, protect_overlay: true, projection_correction: false }],
  ]);
  await page.evaluate(() => { window.testState.phase = "streaming"; });
  await page.evaluate(() => { window.testState.headset_setup.arm_sync_needs_adb = true; });
  await report({ extended: true, arm_supported: true, arm_unavailable: false, mask_enabled: false });
  await armWarning.waitFor();
  await report({ extended: true, mask_enabled: true, allow_input: true, accessibility: true, authorized: true,
    service_bound: true, bound: true, passthrough: false });
  await armWarning.waitFor({ state: "detached" });
  // Turning arms off while headset mask_enabled=true prompts disable, hides while syncing, and clears once confirmed.
  await text("环境").click();
  await arms.click();
  assert(!(await arms.isChecked()));
  assert.match(await mismatch.innerText(), /ADB.*无法修改/);
  await text("概览").click();
  assert.match(await armWarning.innerText(), /ADB.*无法修改/);
  await page.evaluate(() => Object.assign(window.testState.headset_setup, {
    arm_sync_busy: true, arm_sync_error: null, arm_sync_needs_adb: false,
  }));
  await refresh();
  await armWarning.waitFor({ state: "detached" });
  await text("环境").click();
  await text("正在通过 ADB 应用手臂透视设置…").waitFor();
  await page.evaluate(() => Object.assign(window.testState.headset_setup, { arm_sync_busy: false, arm_sync_pending: true }));
  await refresh();
  await text("手臂透视设置已发送，等待头显确认…").waitFor();
  await page.evaluate(() => Object.assign(window.testState.headset_setup, { arm_sync_error: "请在头显中允许 USB 调试。" }));
  await refresh();
  await text("请在头显中允许 USB 调试。").waitFor();
  assert.equal(await text("手臂透视设置已发送，等待头显确认…").count(), 0);
  await page.evaluate(() => Object.assign(window.testState.headset_setup, { arm_sync_pending: false, arm_sync_error: null }));
  await report({ mask_enabled: false });
  assert.equal(await mismatch.count(), 0);
  // Projection is manual even with passthrough off and an old or absent headset.
  const driver = async mode => {
    await page.evaluate(value => { window.testState.stream.projection_mode = value; }, mode);
    await refresh();
  };
  assert(!(await projection.isChecked()));
  await page.getByText(/仅适用于 B3110.*SteamVR 默认空间.*进入游戏前选好/).waitFor();
  await passthrough.click();
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await driver(null);
  await projection.click();
  assert(await projection.isChecked());
  assert.deepEqual((await changes()).at(-1), ["set_passthrough", {
    enabled: false, arms: false, protect_overlay: true, projection_correction: true,
  }]);
  await text("已选标定投影，等待驱动回报。").waitFor();
  await page.evaluate(() => { window.testState.phase = "streaming"; });
  await report({ live: false, extended: false });
  await driver("native");
  await text("已选标定投影，驱动正在使用头显原始投影。").waitFor();
  await driver("unavailable");
  await text("标定投影不可用，驱动正在使用头显原始投影。").waitFor();
  assert(await projection.isChecked());
  await driver("calibrated");
  await text("驱动正在使用标定投影。").waitFor();
  await passthrough.click();
  await report({ live: true, extended: true, passthrough: true });
  assert(await projection.isChecked());
  await report({ passthrough: false });
  await text("驱动正在使用标定投影。").waitFor();
  await projection.click();
  await text("已选头显原始投影，驱动正在使用标定投影。").waitFor();
  await driver("native");
  await text("驱动正在使用头显原始投影。").waitFor();
  assert(await overlay.isChecked());
  assert(!(await arms.isChecked()));
  await text("输入").click();
  await page.getByText(/返回主菜单弹窗.*主菜单图标.*长按旋钮 3 秒/).waitFor();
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
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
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
  const refresh = () => text("刷新状态").click();

  assert.equal(await dial.count(), 0); // Older core.
  await page.evaluate(() => {
    window.savedStream = window.testState.stream;
    Object.assign(window.testState, {
      phase: "idle", stream: null, dial: { enabled: true, rotation: "passthrough", press: "off" },
      capture: { settings: 0, home: false },
      passthrough: { enabled: false, arms: false, protect_overlay: false, projection_correction: false },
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
  await rotation.selectOption("brightness");
  await dial.getByText(/顺时针调高串流亮度/).waitFor();
  assert.equal(await next.count(), 0);
  await rotation.selectOption("volume");
  await tap.click();
  assert(await press.isEnabled());
  assert.equal(await press.inputValue(), "off");
  await press.selectOption("passthrough_toggle");
  await tap.click();
  assert(await press.isDisabled());
  assert.equal(await next.count(), 0);
  await tap.click();
  assert.equal(await press.inputValue(), "passthrough_toggle");
  await next.click(); // A short press alone also needs the feature enabled.
  assert.equal(await page.evaluate(() => document.activeElement.id), "passthrough-title");
  assert.equal(await text("环境").getAttribute("aria-current"), "page");
  await back.click();
  assert.equal(await text("输入").getAttribute("aria-current"), "page");
  assert.equal(await page.evaluate(() => document.activeElement.id), "dial-environment-link");
  assert.deepEqual(await page.evaluate(() => window.dialChanges.filter(c => typeof c !== "number")), [
    { enabled: true, rotation: "brightness", press: "off" },
    { enabled: true, rotation: "volume", press: "off" },
    { enabled: true, rotation: "volume", press: "passthrough_toggle" },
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
      live: true, extended: true, allow_input: true, settings: 0, home: false, focused: true, authorized: false, bound: false,
      rotating: false, pending: false, failed: false, paused: false, navigation: false,
      intercept: 0, held: 0, events: 0, presses: 0,
    };
  });
  await refresh();
  await text("等待无障碍授权").waitFor();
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
  await dial.getByText(/正在接管旋转控制.*旋转 8 次/).waitFor();
  await ai.click();
  await pause.click();
  await update({ pending: false, failed: true });
  await dial.getByText(/头显尚未确认接管操作/).waitFor();
  assert.equal(await dial.getByText(/设置已保存，头显尚未确认/).count(), 0);
  await pause.click();
  await update({ pending: false, paused: true, rotating: false, intercept: 0, navigation: false });
  await text("本次接管已暂停").waitFor();
  await rotate.click();
  assert(!(await rotate.isChecked()));
  await update({ pending: false, settings: 14 });
  await dial.getByText("正在同步到头显…", { exact: true }).first().waitFor({ state: "detached" });
  await resume.click();
  assert(await resume.isDisabled());
  assert.deepEqual(await page.evaluate(idx => window.dialChanges.slice(idx), before), [30, 31, 30, 32, 32, 14, 33]);
  await update({ pending: false, paused: false, focused: false });
  await text("等待串流回到前台").waitFor();
  await update({ focused: true, intercept: 14, navigation: true, presses: 2 });
  await text("已拦截系统菜单").waitFor();
  await dial.getByText(/旋钮按下 2 次/).waitFor();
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
  await text("当前核心不支持手势模块，请更新桌面程序。").waitFor();
  const fusion = page.getByRole("switch", { name: "手柄自动融合" });
  assert.equal(await fusion.count(), 0); // Older core
  await page.evaluate(() => {
    window.testState.index_fusion = false;
    window.testState.private_steamvr = true;
    window.testState.stream.index_fusion = ["off", "off"];
  });
  await text("刷新状态").click();
  await page.getByText(/请先在「设置」关闭私有/).waitFor();
  await page.getByText(/个人环境.*手追.*Lighthouse.*只支持一种手柄型号/).waitFor();
  await page.getByText(/Index 1.0 优先使用内置配置.*首次正常注册.*学习.*下次启动 SteamVR.*部分型号不兼容/).waitFor();
  assert(await fusion.isDisabled());
  await page.evaluate(() => {
    window.testState.private_steamvr = false;
    window.rejectFusion = true;
  });
  await text("刷新状态").click();
  await fusion.click();
  await text("无法保存融合设置。").waitFor();
  assert(!(await fusion.isChecked()));
  const before = await page.evaluate(() => {
    window.rejectFusion = false;
    return structuredClone(window.testState);
  });
  await fusion.click();
  await page.getByText(/下次启动将开启融合/).waitFor();
  assert(await fusion.isChecked());
  assert.deepEqual(await page.evaluate(() => window.testState), { ...before, index_fusion: true });
  await page.evaluate(() => {
    window.testState.stream.index_fusion = ["matched", "ambiguous"];
    window.testState.stream.fusion_sources = [1, 2];
  });
  await text("刷新状态").click();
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
  await text("刷新状态").click();
  await page.getByText(/左手正在学习手柄输入.*右手学习配置与本机资源不兼容，保留普通输入/).waitFor();
  await live.waitFor({ state: "detached" });
  await page.evaluate(() => {
    window.testState.stream.index_fusion = ["learned", "learned"];
    window.testState.stream.fusion_sources = [2, 1];
  });
  await text("刷新状态").click();
  await page.getByText(/本次启动 · 已启用学习配置/).waitFor();
  await live.getByText("左手 · 实体手柄").waitFor();
  await live.getByText("右手 · PICO 手追").waitFor();
  await fusion.click();
  await page.getByText(/下次启动将关闭融合/).waitFor();
  assert(await live.isVisible());
  await page.evaluate(() => { window.testState.phase = "reconnecting"; });
  await text("刷新状态").click();
  await live.waitFor({ state: "detached" });
  await page.evaluate(() => {
    window.testState.phase = "streaming";
    window.testState.stream.fusion_sources = [5, 3];
  });
  await text("刷新状态").click();
  await live.getByText("左手 · 注册失败，已回退普通手追").waitFor();
  await live.getByText("右手 · 暂无有效追踪").waitFor();
  assert(await fusion.evaluate(button => button.getBoundingClientRect().right <= innerWidth));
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
        { id: "psvrp.brightness", name: "PSVRP · 串流亮度", kinds: ["trigger"] },
        { id: "psvrp.mic_mute", name: "PSVRP · 切换麦克风静音", kinds: ["button"] },
      ],
    };
  });
  await text("导入模块").waitFor({ timeout: 1500 });
  assert(await text("左手已追踪").isVisible());
  assert(await text("右手未追踪").isVisible());
  assert(await text("眼动已就绪").isVisible());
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
  assert(await page.getByText(/Dashboard 看向目标，左右手.*点击.*拖动/).isVisible());
  assert(await page.getByText(/左右手各有一个虚拟摇杆.*Dashboard.*锁定光标.*连续滚动/).isVisible());
  assert(await page.getByText(/VRChat.*左手移动（Move）.*右手转向（Turn，动作名 Rotate）.*实体手柄/).isVisible());
  assert(await page.getByText(/下移或前伸为前推，上移或后收为后拉，左右同向，松手回中/).isVisible());
  assert.equal(await page.getByRole("button", { name: /移除/ }).count(), 0);
  await page.evaluate(() => {
    window.testState.stream.hands_active = [false, true];
    window.testState.gestures.modules[1].outputs[0].active = true;
  });
  await text("左手未追踪").waitFor({ timeout: 1500 });
  assert(await text("右手已追踪").isVisible());
  assert(await text("已触发").isVisible());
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
  const scrollHint = dialog.locator("#scroll-hint");
  assert.equal(await scrollHint.count(), 0);
  await route("中指捏合 · 右手中指捏合").click();
  assert(await scrollHint.isVisible());
  assert.match(await scrollHint.innerText(), /右手中指捏合.*右手掌摇杆.*SteamVR 右手.*自然方向连续滚动.*VRChat.*转向.*Rotate.*SteamVR Input/);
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
  assert.match(await scrollHint.innerText(), /左手中指捏合.*左手掌摇杆.*SteamVR 左手.*连续滚动.*VRChat.*移动（Move）/);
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
  await target("PSVRP · 串流亮度").check();
  await apply.click();
  assert.deepEqual(await page.evaluate(() => window.gestureChanges.at(-1)), {
    command: "bind_gesture", args: { id: "psvrp.index", output: "left_strength",
      targets: ["steamvr.left", "psvrp.brightness"] },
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
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "input width " + width);
    assert(await page.locator(".connection").evaluate(el =>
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
