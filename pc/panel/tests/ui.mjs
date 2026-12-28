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
    window.videoChanges = [];
    window.gestureChanges = [];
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
  await page.getByText(/正在等待头显重新连接/).waitFor();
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
  await checkGestures(page, text);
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
  await text("停止串流").click();
  await text("串流服务已关闭").waitFor();
  await page.evaluate(() => { window.testState = null; });
  await text("刷新状态").click();
  await text("尚未连接核心").waitFor();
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
  });
  await text("刷新状态").click();
  await page.getByText(/下次启动将使用私有实例/).waitFor();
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

async function checkGestures(page, text) {
  await text("输入").click();
  await text("当前核心不支持手势模块，请更新桌面程序。").waitFor();
  await page.evaluate(() => {
    const output = (id, name, kind, device) => ({ id, name, kind, targets: ["steamvr." + device], active: false, value: 0 });
    const builtin = (id, name, outputs) => ({ id, name, outputs, inputs: [], builtin: true, enabled: true, error: null });
    window.defaults = [
      builtin("psvrp.swipes", "双指滑动", [
        output("down", "左手双指下滑", "button", "left"), output("up", "左手双指上滑", "button", "left"),
      ]),
      builtin("psvrp.middle", "中指捏合", [
        output("pinch", "右手中指捏合", "button", "right"), output("movement", "右手掌摇杆", "joystick", "right"),
      ]),
      builtin("psvrp.index", "食指捏合", [
        output("pinch", "右手食指捏合", "button", "right"), output("strength", "右手食指力度", "trigger", "right"),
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
  const rightHandDefaults = ["食指捏合 · 右手食指捏合", "食指捏合 · 右手食指力度",
    "中指捏合 · 右手中指捏合", "中指捏合 · 右手掌摇杆"];
  for (const name of rightHandDefaults) assert.equal(await route(name).innerText(), "SteamVR · 右手");
  assert(await page.getByText(/默认由虚拟右手控制光标/).isVisible());
  assert(await page.getByText(/Dashboard 锁定光标并连续滚动，在 VRChat 控制移动（Move）/).isVisible());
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
  const scrollHint = page.getByText(/中指捏合和右手掌摇杆都发往右手/);
  assert.equal(await scrollHint.count(), 0);
  await route("中指捏合 · 右手中指捏合").click();
  assert(await scrollHint.isVisible());
  assert.match(await scrollHint.innerText(), /自然方向连续滚动.*默认绑定 VRChat 的 Move.*SteamVR Input/);
  await text("取消").click();
  await route("中指捏合 · 右手掌摇杆").click();
  assert(await text("中指捏合 · 右手掌摇杆 · 摇杆").isVisible());
  assert(await target("手掌滚动 · 摇杆输入").isEnabled());
  assert.equal(await target("手掌滚动 · 触控输入").count(), 0);
  // The right hand owns the gaze cursor, but routing to the HMD is still allowed.
  await target("SteamVR · 右手").uncheck();
  await target("SteamVR · 头显").check();
  assert(await scrollHint.isVisible());
  await apply.click();
  assert.deepEqual(await page.evaluate(() => window.gestureChanges.at(-1)),
    { command: "bind_gesture", args: { id: "psvrp.middle", output: "movement", targets: ["steamvr.hmd"] } });
  assert.equal(await route("中指捏合 · 右手掌摇杆").innerText(), "SteamVR · 头显");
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
  for (const width of [640, 685, 686, 805, 806, 850, 851, 950, 951, 1024]) {
    await page.setViewportSize({ width, height: 480 });
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "input width " + width);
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
  for (const name of rightHandDefaults) assert.equal(await route(name).innerText(), "SteamVR · 右手");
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
    // Six built-in destinations plus 30 outputs on all three SteamVR devices.
    for (let i = 0; i < 3; i++) {
      g.modules.push({
        id: "demo." + i, name: "演示 " + i, inputs: i === 0 ? inputs : [],
        enabled: true, builtin: false, error: null,
        outputs: Array.from({ length: 10 }, (_, j) => ({
          id: "o" + j, name: "按键 " + j, kind: "button", active: false, value: 0,
          targets: ["steamvr.left", "steamvr.right", "steamvr.hmd"],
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
