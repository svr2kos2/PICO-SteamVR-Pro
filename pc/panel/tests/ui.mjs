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
    window.vrsChanges = [];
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
          window.testState.stream = { address: "192.168.1.2", error: null, active_video: null, vrs_supported: false };
        } else if (command === "stop_stream") {
          window.testState.phase = "idle";
          window.testState.stream = null;
          window.testState.peer = null;
        } else if (command === "set_video") {
          window.testState.video = args.settings;
        } else if (command === "set_peripheral_vrs") {
          window.vrsChanges.push(args);
          if (window.rejectVrs) throw "无法保存外围 VRS 设置。";
          window.testState.peripheral_vrs = args.enabled;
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
  const vrs = page.getByRole("switch", { name: "外围 VRS" });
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
      share_inputs: false, sharing_error: null, peripheral_vrs: false,
      video: { scale: 200, foveated: true, quad_views: false, legend_plus: true, outer: 40, inner: 100, preset: 1, mbps: 600 },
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
  await text("5184 × 5184").waitFor();
  await text("2160 × 2160").waitFor();
  await text("参考视场 105°").waitFor();
  await text("AADT").waitFor();
  await text("OpenXR 单层").waitFor();
  await text("双路 AVC · P1").waitFor();
  assert.equal(await page.getByRole("switch").count(), 1);
  assert(!(await vrs.isChecked()));
  const fallback = page.getByText(/当前头显不支持外围 VRS/);
  assert.equal(await fallback.count(), 0);
  assert.equal(await page.getByRole("slider").count(), 1);
  assert(await text("保存设置").evaluate(button => button.getBoundingClientRect().bottom <= innerHeight));
  const slider = page.getByRole("slider", { name: "码率滑块" });
  const rate = page.getByRole("spinbutton", { name: "目标码率" });
  assert.equal(await rate.inputValue(), "600");
  assert.equal(await slider.inputValue(), "600");
  for (const invalid of ["19", "1001", "600.5", ""]) {
    await rate.fill(invalid);
    assert(await text("保存设置").isDisabled());
    await text("请输入 20 至 1000 之间的整数。").waitFor();
  }
  await text("还原").click();
  assert.equal(await rate.inputValue(), "600");
  await slider.fill("20");
  assert.equal(await rate.inputValue(), "20");
  assert(await text("保存设置").isEnabled());
  await slider.fill("1000");
  assert.equal(await rate.inputValue(), "1000");
  await slider.press("ArrowLeft");
  await page.getByText(/每眼目标 499.5 Mbps/).waitFor();
  await rate.fill("550");
  assert.equal(await slider.inputValue(), "550");
  await text("刷新状态").click();
  await text("音频").click();
  await text("画面").click();
  await text("保存设置").click();
  await text("画面设置已保存").waitFor();
  assert.deepEqual(await page.evaluate(() => window.testState.video), {
    scale: 200, foveated: true, quad_views: false, legend_plus: true, outer: 40, inner: 100, preset: 1, mbps: 550,
  });
  await page.evaluate(() => {
    const state = window.testState;
    state.phase = "streaming";
    state.peer = "192.168.1.3";
    Object.assign(state.stream, {
      active_video: structuredClone(state.video), gaze_active: true, hfov_deg: 100, vrs_supported: true,
      frames: 90, fps: 90, encode_us: 1250,
    });
  });
  await text("刷新状态").click();
  await text("眼动跟随").waitFor();
  await text("51.8").waitFor();
  await text("550 Mbps").waitFor();
  await rate.fill("625");
  await text("刷新状态").click();
  await text("更改预览 · 625 Mbps").waitFor();
  await text("550 Mbps").waitFor();
  assert.equal(await rate.inputValue(), "625");

  // This switch is live, even with an uncommitted bitrate draft.
  const beforeVrs = await page.evaluate(() => structuredClone(window.testState));
  const startVrs = await page.evaluate(() => window.calls.length);
  await page.evaluate(() => { window.rejectVrs = true; });
  await vrs.click();
  await text("无法保存外围 VRS 设置。").waitFor();
  assert(!(await vrs.isChecked()));
  await page.evaluate(() => { window.rejectVrs = false; });
  await vrs.click();
  assert(await vrs.isChecked());
  assert.equal(await page.getByRole("alert").count(), 0);
  assert.equal(await fallback.count(), 0);
  assert.deepEqual(await page.evaluate(() => window.testState), { ...beforeVrs, peripheral_vrs: true });
  await page.evaluate(() => { window.testState.stream.vrs_supported = false; });
  await text("刷新状态").click();
  await fallback.waitFor();
  assert(await vrs.isChecked());
  await vrs.click();
  assert(!(await vrs.isChecked()));
  await page.evaluate(() => { window.testState.stream.vrs_supported = true; });
  await text("刷新状态").click();
  await fallback.waitFor({ state: "hidden" });
  assert.deepEqual(await page.evaluate(() => window.vrsChanges), [
    { enabled: true }, { enabled: true }, { enabled: false },
  ]);
  assert(await page.evaluate(start => window.calls.slice(start)
    .every(command => command === "status" || command === "set_peripheral_vrs"), startVrs));
  assert.deepEqual(await page.evaluate(() => window.testState), beforeVrs);
  assert.equal(await rate.inputValue(), "625");
  await text("更改预览 · 625 Mbps").waitFor();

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
  assert.equal(await rate.inputValue(), "625");
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert(await vrs.evaluate(button => button.getBoundingClientRect().right <= innerWidth));
  assert(await rate.evaluate(input => input.getBoundingClientRect().right <= innerWidth));
  await text("保存设置").scrollIntoViewIfNeeded();
  assert(await text("保存设置").evaluate(button => button.getBoundingClientRect().bottom <= innerHeight));
  await text("保存设置").click();
  await text("下次新会话生效 · 625 Mbps").waitFor();
  await page.getByText(/停止串流并重新连接，SteamVR 将自动重启/).waitFor();
  await text("550 Mbps").waitFor();
  assert.equal(await page.evaluate(() => window.testState.video.mbps), 625);
  await rate.fill("750");
  await text("还原").click();
  assert.equal(await rate.inputValue(), "625");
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
  assert.equal(await page.getByText(/下次新会话生效/).count(), 0);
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
