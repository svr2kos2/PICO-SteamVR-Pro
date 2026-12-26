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
    window.changes = [];
    window.__TAURI_INTERNALS__ = {
      invoke: async (command, args) => {
        if (!window.testState) throw "核心离线";
        if (command === "set_audio") {
          window.changes.push(args.settings);
          window.testState = { ...window.testState, ...args.settings };
        } else if (command !== "status") {
          throw "未预期的命令";
        }
        return structuredClone(window.testState);
      },
    };
  });

  const text = (label) => page.getByText(label, { exact: true });
  const playback = page.getByRole("switch", { name: "声音下行" });
  const mic = page.getByRole("switch", { name: "麦克风上行" });
  await page.goto(server.resolvedUrls.local[0]);
  await text("尚未连接核心").waitFor();
  for (const [width, height] of [[640, 480], [1024, 680]]) {
    await page.setViewportSize({ width, height });
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  }
  await text("音频设置").click();
  assert(await playback.isDisabled());
  await page.evaluate(() => {
    window.testState = {
      phase: "idle", peer: null,
      downlink: true, uplink: false,
      downlink_active: false, uplink_active: false,
      device_id: null, devices: [],
    };
  });
  await text("重新连接").click();
  await text("重新检测").waitFor();
  assert(await playback.isChecked());
  assert(await mic.isDisabled());

  // Refreshes must preserve unapplied edits. No input is needed for playback.
  await playback.click();
  await text("重新检测").click();
  assert(!(await playback.isChecked()));
  await text("应用设置").click();
  await text("已应用音频设置").waitFor();
  assert.deepEqual(await page.evaluate(() => window.changes), [
    { downlink: false, uplink: false, device_id: null },
  ]);

  await page.evaluate(() => window.testState.devices.push({ id: "mic", name: "Virtual mic" }));
  await text("重新检测").click();
  assert(await mic.isDisabled());
  await page.getByLabel("Windows 录音设备").selectOption("mic");
  await mic.click();
  assert(await mic.isChecked());
  await text("应用设置").click();
  await text("已应用音频设置").waitFor();
  assert.deepEqual(await page.evaluate(() => window.changes[1]), {
    downlink: false, uplink: true, device_id: "mic",
  });
  await text("概览").click();
  await text("核心已就绪").waitFor();
  await text("已开启 · 未传输").waitFor();
  await page.evaluate(() => { window.testState = null; });
  await text("刷新状态").click();
  await text("尚未连接核心").waitFor();
  assert.deepEqual(errors, []);
  console.log("Panel UI smoke test passed");
} finally {
  await browser?.close();
  server.httpServer.close();
}
