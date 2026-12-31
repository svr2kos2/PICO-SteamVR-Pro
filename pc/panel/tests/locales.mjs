// Exercise the production entry point with the same command boundary as ui.mjs.
import assert from "node:assert/strict";
import { chromium } from "playwright-core";
import { preview } from "vite";
import { languages, translate } from "../src/i18n.ts";

const server = await preview({ preview: { host: "127.0.0.1", port: 4188 } });
const browser = await chromium.launch(process.env.CHROMIUM
  ? { executablePath: process.env.CHROMIUM } : { channel: "msedge" });
try {
  const page = await browser.newPage({ locale: "ja-JP" });
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  page.setDefaultTimeout(5000);
  await page.addInitScript(() => {
    window.isTauri = true;
    window.__TAURI_INTERNALS__ = { invoke: async command => {
      if (command === "tray_language") return;
      if (["restart_core", "start_stream", "stop_stream"].includes(command)) {
        sessionStorage.unexpected = command;
        throw Error(command);
      }
      if (command === "bind_gesture") throw "目标已被其他模块占用。";
      if (command === "core_independent") return false;
      if (command !== "status") throw Error(command);
      const phase = sessionStorage.phase || "listening";
      if (phase === "offline") throw Error();
      const video = { scale: 200, foveated: true, quad_views: false, legend_plus: true, outer: 40,
        inner: 100, codec: "avc", preset: 1, render_size: 5184, mbps: 600 };
      return {
        phase, video, peer: phase === "streaming" ? "192.168.1.3" : null,
        share_inputs: false, sharing_error: null, index_fusion: false, private_steamvr: false,
        face: {
          settings: { enabled: false, output: "vrchat", direct_gaze: true, gain_x: 100, gain_up: 100, gain_down: 100,
            pitch_offset: 0, yaw_offset: 0, jaw_gain: 100, smile_gain: 100, wink_latch: true, smoothing_ms: 0 },
          state: "off", route: "none", upper: false, lower: false, gaze: false, face_active: null, eye_active: null,
        },
        dial: { enabled: true, rotation: "passthrough", press: "off" },
        capture: { settings: 0, home: false },
        passthrough: { enabled: true, arms: false, protect_overlay: false, projection_correction: false },
        alignment: {
          enabled: false, catalog_ready: false, cached: false, phase: "disabled", message: "", devices: 0,
          saved: 0, applied: false, can_add: false, can_cancel: false, current: null,
          station_universe: null, station_status_known: false, online_stations: 0, valid_stations: 0,
          stations: [], anchors: [],
        },
        gestures: {
          modules: [{ id: "psvrp.index", name: "Index", builtin: true, enabled: true, inputs: [],
            outputs: [{ id: "pinch", name: "Pinch", kind: "button", targets: ["steamvr.right"], active: false, value: 0 }] }],
          destinations: [{ id: "steamvr.right", name: "Right", kinds: ["button"] }],
        },
        stream: { address: sessionStorage.address || "192.168.1.2",
          error: phase === "error" ? sessionStorage.failure : null,
          passthrough_supported: true,
          headset_input: { live: true, extended: true, passthrough: false, arm_active: false, arm_supported: true,
            authorized: true, bound: true, focused: true, power_allowlisted: true, mask_enabled: false }, telemetry: phase === "streaming" ? { samples: 90, actual_mbps: 552 } : null, active_video: phase === "streaming" ? video : null,
          gaze_active: true, hands_enabled: true, hands_active: [true, false],
          fps: 90, encode_us: 1250, dynamic_supported: true, hevc_supported: true },
        downlink: true, uplink: false, downlink_active: phase === "streaming", uplink_active: false,
        device_id: null, devices: [], mic_source: "UNPROCESSED", output_id: null,
        outputs: [{ id: "speaker-1", name: "Speakers" }], audio_error: null, active_audio: null,
      };
    }};
  });
  await page.goto(server.resolvedUrls.local[0]);
  const failure = "与头显的连接已中断。\n" + "WSAETIMEDOUT (10060) 192.168.1.3:9944\n".repeat(18) + "x".repeat(256);
  await page.evaluate(value => sessionStorage.failure = value, failure);
  const select = page.locator(".language");
  const check = async (language, state, width) => {
    await page.evaluate(() => document.fonts.ready);
    const over = await page.evaluate(() => [...document.querySelectorAll("button, dt, dd, h1, h2, strong, select, body")]
      .filter(el => el.scrollWidth > el.clientWidth + 2 && el.clientWidth)
      .map(el => [el.tagName, el.textContent.slice(0, 40), el.scrollWidth - el.clientWidth]));
    if (over.length) errors.push([language, state, width, over]);
    if (process.env.SCREENSHOTS) await page.screenshot({
      path: process.env.SCREENSHOTS + "/" + [language, state, width].join("-") + ".png", fullPage: state !== "edit",
    });
  };
  for (const language of languages) {
    await Promise.all([page.waitForEvent("load"), select.selectOption(language)]);
    for (const [phase, key] of Object.entries({ listening: "waiting_for_headset", streaming: "streaming",
      reconnecting: "headset_on_standby", error: "stream_ended", offline: "core_disconnected" })) {
      await page.evaluate(value => sessionStorage.phase = value, phase);
      await page.reload();
      await page.locator("#session-title").filter({ hasText: translate(language, key) }).waitFor();
      assert.equal(await select.inputValue(), language);
      for (const [width, height] of [[1024, 700], [640, 480]]) {
        await page.setViewportSize({ width, height });
        await check(language, phase, width);
      }
      if (phase === "error") {
        assert(!(await page.locator("main").innerText()).includes("WSAETIMEDOUT"));
        const summary = page.locator(".session summary");
        await summary.focus();
        await page.keyboard.press("Enter");
        assert.equal(await page.locator(".session pre").innerText(), failure);
        await page.keyboard.press("Tab");
        assert(await page.locator(".session details button").evaluate(el => el === document.activeElement));
        await page.keyboard.press("Enter");
        await page.waitForFunction(async value => await navigator.clipboard.readText() === value, failure);
        assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      }
      if (phase === "streaming") {
        for (const tab of ["video", "audio", "input", "environment", "settings"]) {
          await page.locator("nav").getByText(translate(language, tab), { exact: true }).click();
          await check(language, tab, 640);
          if (tab === "input") {
            const edit = page.locator("button.targets").first();
            await edit.press("Enter");
            const dialog = page.getByRole("dialog");
            const option = dialog.getByRole("checkbox").first();
            assert(await option.evaluate(el => el === document.activeElement));
            await page.keyboard.press("Space");
            assert.equal(await option.isChecked(), false);
            await dialog.locator(".primary").press("Enter");
            const alert = dialog.getByRole("alert");
            await alert.waitFor();
            if (language !== "zh") {
              assert(!(await alert.innerText()).includes("目标已被"));
              assert((await alert.innerText()).includes(translate(language, "gestures_unchanged_refresh")));
              await alert.getByRole("button").press("Enter");
            }
            assert((await alert.innerText()).includes("目标已被其他模块占用。"));
            if (language !== "zh") await alert.getByRole("button").press("Enter");
            await check(language, "edit", 640);
            await page.keyboard.press("Escape");
            await dialog.waitFor({ state: "hidden" });
            assert(await edit.evaluate(el => el === document.activeElement));
          }
          if (tab === "input" || tab === "environment") {
            const target = tab === "input" ? "gestures-label" : "anchors-title";
            await page.locator(".jump").selectOption(target);
            assert.equal(await page.evaluate(() => document.activeElement.id), target);
          }
        }
      }
    }
  }
  await page.evaluate(() => sessionStorage.phase = "streaming");
  await page.reload();
  await page.locator("#open-audio").press("Enter");
  const sound = page.locator('button[aria-labelledby="sound-label"]');
  await sound.press("Space");
  assert(await select.isDisabled());
  await sound.press("Space");
  await Promise.all([page.waitForEvent("load"), select.selectOption("")]);
  await page.locator("#audio-title").waitFor();
  assert(await select.evaluate(el => el === document.activeElement));
  await page.locator(".bar button").first().click();
  await page.locator("#session-title").waitFor();
  assert(await page.locator("#open-audio").evaluate(el => el === document.activeElement));
  await page.locator('html[lang="ja"]').waitFor();
  assert.equal(await select.inputValue(), "");
  await page.evaluate(() => {
    sessionStorage.address = "127.0.0.1";
    sessionStorage.phase = "listening";
  });
  await page.reload();
  await page.getByText(translate("ja", "check_lan")).waitFor();
  assert.equal(await page.locator(".session .address").count(), 0);
  // The core wraps the platform socket error (pc/core/src/stream.rs).
  const socketError = "无法监听 TCP 9944，请检查端口占用。Only one usage of each socket address (protocol/network address/port) is normally permitted. (os error 10048)";
  await page.evaluate(value => {
    sessionStorage.phase = "error";
    sessionStorage.failure = value;
  }, socketError);
  await page.reload();
  await page.locator(".session summary").press("Enter");
  assert.equal(await page.locator(".session pre").innerText(), socketError);
  assert.equal(await page.evaluate(() => sessionStorage.unexpected), undefined);
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
  server.httpServer.close();
}
