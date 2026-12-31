// Exercise the production entry point with the same command boundary as ui.mjs.
import assert from "node:assert/strict";
import { chromium } from "playwright-core";
import { preview } from "vite";
import { languages, translate } from "../src/i18n.ts";

const server = await preview({ preview: { host: "127.0.0.1", port: 4187 } });
const browser = await chromium.launch(process.env.CHROMIUM
  ? { executablePath: process.env.CHROMIUM } : { channel: "msedge" });
try {
  const page = await browser.newPage({ locale: "ja-JP" });
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  page.setDefaultTimeout(5000);
  await page.addInitScript(() => {
    window.isTauri = true;
    window.__TAURI_INTERNALS__ = { invoke: async command => {
      if (command === "tray_language") return;
      if (command === "core_independent") return false;
      if (command !== "status") throw Error(command);
      const phase = sessionStorage.phase || "listening";
      if (phase === "offline") throw Error();
      const video = { scale: 200, foveated: true, quad_views: false, legend_plus: true, outer: 40,
        inner: 100, codec: "avc", preset: 1, render_size: 5184, mbps: 600 };
      return {
        phase, video, peer: phase === "streaming" ? "192.168.1.3" : null,
        share_inputs: false, sharing_error: null,
        stream: { address: "192.168.1.2", telemetry: phase === "streaming" ? { samples: 90, actual_mbps: 552 } : null, active_video: phase === "streaming" ? video : null,
          gaze_active: true, hands_enabled: true, hands_active: [true, false],
          fps: 90, encode_us: 1250, dynamic_supported: true, hevc_supported: true },
        downlink: true, uplink: false, downlink_active: phase === "streaming", uplink_active: false,
        device_id: null, devices: [], mic_source: "UNPROCESSED", output_id: null,
        outputs: [{ id: "speaker-1", name: "Speakers" }], audio_error: null, active_audio: null,
      };
    }};
  });
  await page.goto(server.resolvedUrls.local[0]);
  const select = page.locator(".language");
  const check = async (language, state, width) => {
    await page.evaluate(() => document.fonts.ready);
    const over = await page.evaluate(() => [...document.querySelectorAll("button, dt, dd, h1, h2, strong, select, body")]
      .filter(el => el.scrollWidth > el.clientWidth + 2 && el.clientWidth)
      .map(el => [el.tagName, el.textContent.slice(0, 40), el.scrollWidth - el.clientWidth]));
    if (over.length) errors.push([language, state, width, over]);
    if (process.env.SCREENSHOTS) await page.screenshot({
      path: process.env.SCREENSHOTS + "/" + [language, state, width].join("-") + ".png", fullPage: true,
    });
  };
  for (const language of languages) {
    await Promise.all([page.waitForEvent("load"), select.selectOption(language)]);
    for (const [phase, key] of Object.entries({ listening: "waiting_for_headset", streaming: "streaming",
      reconnecting: "headset_on_standby", offline: "core_disconnected" })) {
      await page.evaluate(value => sessionStorage.phase = value, phase);
      await page.reload();
      await page.locator("#session-title").getByText(translate(language, key), { exact: true }).or(
        page.locator("#session-title").filter({ hasText: translate(language, key) })).first().waitFor();
      assert.equal(await select.inputValue(), language);
      for (const [width, height] of [[1024, 700], [640, 480]]) {
        await page.setViewportSize({ width, height });
        await check(language, phase, width);
      }
      if (phase === "streaming") {
        for (const tab of ["video", "audio", "input", "environment", "settings"]) {
          await page.locator("nav").getByText(translate(language, tab), { exact: true }).click();
          await check(language, tab, 640);
        }
      }
    }
  }
  await Promise.all([page.waitForEvent("load"), select.selectOption("")]);
  await page.locator('html[lang="ja"]').waitFor();
  assert.equal(await select.inputValue(), "");
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
  server.httpServer.close();
}
