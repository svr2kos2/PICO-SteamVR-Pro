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
          window.testState.stream = { address: "192.168.1.2", error: null, active_video: null };
        } else if (command === "stop_stream") {
          window.testState.phase = "idle";
          window.testState.stream = null;
          window.testState.peer = null;
        } else if (command === "set_video") {
          window.testState.video = args.settings;
        } else if (command === "set_input_sharing") {
          window.shared.push(args);
          if (window.rejectSharing) throw "无法保存共享设置。";
          window.testState.share_inputs = args.enabled;
          window.testState.sharing_error = null;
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
  await text("音频").click();
  assert(await playback.isDisabled());
  assert(await failure.isVisible());
  await page.evaluate(() => {
    window.restartResult = {
      phase: "listening", peer: null,
      share_inputs: false, sharing_error: null,
      video: { scale: 100, foveated: false, quad_views: false, outer: 33, inner: 100, preset: 1, mbps: 100 },
      stream: { address: "192.168.1.2", error: null, active_video: null, gaze_active: false, hfov_deg: null },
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
  await text("3840 × 1776").waitFor();
  await text("参考视场 105°").waitFor();
  const scale = page.getByRole("slider", { name: "渲染比例" });
  const inner = page.getByRole("slider", { name: "中心采样" });
  const outer = page.getByRole("slider", { name: "外围采样" });
  assert.equal(await page.getByRole("switch").count(), 2);
  await page.getByText(/眼动追踪和 OpenVR 眼动输出常开.*授权/).waitFor();
  const encoding = page.getByRole("switch", { name: "注视点编码" });
  const quad = page.getByRole("switch", { name: "OpenXR 四视图" });
  assert(await quad.isDisabled() && !(await quad.isChecked()));
  await page.getByText(/请先开启注视点编码/).waitFor();
  assert(!(await encoding.isChecked()) && await inner.isDisabled());
  await encoding.click();
  assert(await inner.isEnabled());
  assert(await quad.isEnabled() && !(await quad.isChecked()));
  await quad.click();
  assert(await quad.isChecked());
  await page.getByText(/当前用户临时注册 64 位 OpenXR 隐式层/).waitFor();
  await text("1920 × 888").waitFor();
  await page.getByText(/有眼动数据时跟随视线/).waitFor();
  await encoding.click();
  assert(await quad.isDisabled() && !(await quad.isChecked()));
  assert.equal(await scale.inputValue(), "50");
  await text("50%").waitFor();
  await text("100% = 3840 × 3552 / 眼").waitFor();
  assert(await inner.isDisabled() && await outer.isDisabled());
  await scale.fill("100");
  await text("3840 × 3552").waitFor();
  await scale.press("ArrowRight");
  await text("102.5%").waitFor();
  await text("已达编码上限").waitFor();
  await text("7680 × 3552").waitFor();
  await scale.fill("200");
  await text("7680 × 7104").waitFor();
  await text("7680 × 3552").waitFor();
  await scale.fill("62.5");
  await encoding.click();
  assert(!(await quad.isChecked()));
  await inner.fill("90");
  await inner.press("ArrowRight");
  await outer.fill("43");
  await outer.press("ArrowLeft");
  await text("2608 × 1208").waitFor();
  await text("均衡").click();
  await page.locator("#rate").fill("501");
  assert(await text("保存设置").isDisabled());
  await page.locator("#rate").fill("155");
  await text("刷新状态").click();
  await text("音频").click();
  await text("画面").click();
  await text("保存设置").click();
  await text("画面设置已保存").waitFor();
  assert.deepEqual(await page.evaluate(() => window.testState.video), {
    scale: 125, foveated: true, quad_views: false, outer: 42, inner: 91, preset: 3, mbps: 155,
  });
  await page.evaluate(() => {
    const state = window.testState;
    state.phase = "streaming";
    state.peer = "192.168.1.3";
    Object.assign(state.stream, {
      active_video: structuredClone(state.video), gaze_active: true, hfov_deg: 100,
      frames: 90, fps: 90, encode_us: 1250,
    });
  });
  await text("刷新状态").click();
  await text("眼动跟随").waitFor();
  await text("24.0").waitFor();
  await quad.click();
  await text("刷新状态").click();
  assert(await quad.isChecked());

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

  // Sharing changes apply immediately while streaming and leave both drafts alone.
  await playback.click();
  assert(await playback.isChecked());
  const before = await page.evaluate(() => structuredClone(window.testState));
  const offset = await page.evaluate(() => window.calls.length);
  await text("设置").click();
  await page.getByText(/Windows 登录会话.*共享内存.*授权/).waitFor();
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
  await text("音频").click();
  assert(await playback.isChecked());
  assert.equal(await output.inputValue(), "speaker-1");
  assert.equal(await source.inputValue(), "VOICE_RECOGNITION");
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await text("还原").click();
  await text("画面").click();
  assert(await quad.isChecked());
  await text("保存设置").click();
  await text("下次新会话生效").waitFor();
  await text("OpenXR 四视图开启").waitFor();
  assert(await page.evaluate(() => window.testState.video.quad_views && !window.testState.stream.active_video.quad_views));
  await encoding.click();
  assert(!(await quad.isChecked()));
  await text("还原").click();
  assert(await quad.isChecked() && await encoding.isChecked());
  await page.setViewportSize({ width: 640, height: 480 });
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert.equal(await page.getByRole("switch").count(), 2);
  await scale.fill("150");
  await text("还原").click();
  assert.equal(await scale.inputValue(), "62.5");
  await scale.fill("200");
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await text("保存设置").scrollIntoViewIfNeeded();
  assert(await text("保存设置").evaluate(button => button.getBoundingClientRect().bottom <= innerHeight));
  await text("保存设置").click();
  await text("下次新会话生效").waitFor();
  await page.getByText(/停止串流并重新连接，SteamVR 将自动重启/).waitFor();
  assert.equal(await page.evaluate(() => window.testState.video.scale), 400);
  await text("2400 × 2224").waitFor();
  await page.evaluate(() => { window.testState.stream.gaze_active = false; });
  await text("刷新状态").click();
  await text("暂无眼动数据 · 固定中心").waitFor();
  await page.evaluate(() => {
    const stream = window.testState.stream;
    stream.active_video.quad_views = true;
    stream.gaze_active = true;
  });
  await text("刷新状态").click();
  await text("双眼 · 眼动跟随").waitFor();
  for (const [mode, label] of [["fixed", "四视图 · 固定中心"], ["gaze", "四视图 · 眼动跟随"], ["stereo", "双眼 · 眼动跟随"]]) {
    await page.evaluate(value => { window.testState.stream.quad_mode = value; }, mode);
    await text("刷新状态").click();
    await text(label).waitFor();
  }
  await page.evaluate(() => {
    window.testState.stream.active_video.quad_views = false;
    window.testState.stream.active_video.foveated = false;
    window.testState.stream.gaze_active = true;
  });
  await text("刷新状态").click();
  await text("眼动有效").waitFor();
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
