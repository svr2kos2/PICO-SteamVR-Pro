// Exercise the production entry point with the same command boundary as ui.mjs.
import assert from "node:assert/strict";
import { chromium } from "playwright-core";
import { preview } from "vite";
import { languages, translate } from "../src/i18n.ts";

const server = await preview({ preview: { host: "127.0.0.1", port: 4188 } });
const browser = await chromium.launch(process.env.CHROMIUM
  ? { executablePath: process.env.CHROMIUM } : { channel: "msedge" });
try {
  const context = await browser.newContext({ locale: "ja-JP" });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  page.setDefaultTimeout(5000);
  await context.addInitScript(() => {
    window.isTauri = true;
    window.__TAURI_INTERNALS__ = { transformCallback: () => 1, unregisterCallback() {},
      invoke: async (command, args) => {
      if (command === "first_notice") return false;
      if (command === "check_update") return null;
      if (command === "watch_stream" || command === "unwatch_stream") {
        window.watching = command === "watch_stream";
        return;
      }
      if (["watch_inputs", "unwatch_inputs"].includes(command)) return;
      if (command === "dashboard_keyboard") { window.keyboard = args.value; return; }
      if (command === "set_video") {
        window.savedVideo = args.settings;
        command = "status";
      }
      if (command === "tray_language") { window.tray = args.language; return; }
      if (["restart_core", "start_stream", "stop_stream"].includes(command)) {
        sessionStorage.unexpected = command;
        throw Error(command);
      }
      if (command === "bind_gesture") throw "目标已被其他模块占用。";
      if (command === "core_independent") return false;
      if (command === "alignment_details") return { alignment: { details: {
        target: "studio", anchor: "a1", format: null, revision: 1, stations: [],
        station_check: { summary: "两台基站的相对位置偏差已超限。", rows: [
          ...["A", "B"].map(serial => ({ serial, note: "位置偏差超限。", position_mm: 41.01, angle_deg: 0.61, exceeded: true })),
          { serial: "C", note: "当前未收到有效驱动位姿。", position_mm: null, angle_deg: null, exceeded: false },
        ] },
      } } };
      if (command !== "status") throw Error(command);
      const phase = sessionStorage.phase || "listening";
      if (phase === "offline") throw Error();
      const video = window.savedVideo ?? { quad_views: false,
        codec: "av1_444_10", preset: 1, render_size: 3120, mbps: 600 };
      return {
        phase, video, peer: phase === "streaming" ? "192.168.1.3" : null,
        share_inputs: false, sharing_error: null, fusion_preset: "off", fusion_presets: [], private_steamvr: false,
        face: {
          settings: { enabled: false, output: "vrchat", direct_gaze: true, gain_x: 100, gain_up: 100, gain_down: 100,
            pitch_offset: 0, yaw_offset: 0, jaw_gain: 100, smile_gain: 100, wink_latch: true, smoothing_ms: 0 },
          state: "off", route: "none", upper: false, lower: false, gaze: false, face_active: null, eye_active: null,
        },
        dial: { rotation: "passthrough", press: "off" },
        capture: { settings: 0, home: false },
        passthrough: { enabled: true, arms: false, protect_overlay: false, projection_correction: false, vrchat_osc: false },
        alignment: {
          enabled: false, catalog_ready: false, cached: false, phase: "disabled", message: "", devices: 0,
          saved: 0, applied: false, can_add: false, can_cancel: false, current: null,
          station_universe: null, station_status_known: false, online_stations: 0, valid_stations: 0,
          stations: [], anchors: [],
          ...JSON.parse(sessionStorage.alignment || "{}"),
        },
        gestures: {
          modules: [{ id: "psvrp.index", name: "Index", builtin: true, enabled: true, inputs: [],
            outputs: [{ id: "pinch", name: "Pinch", kind: "button", targets: ["steamvr.right"], active: false, value: 0 }] }],
          destinations: [{ id: "steamvr.right", name: "Right", kinds: ["button"] }],
        },
        stream: { address: sessionStorage.address || "192.168.1.2",
          error: phase === "error" ? sessionStorage.failure : null,
          passthrough_supported: true,
          headset_input: { live: true, passthrough: false, arm_active: false, arm_supported: true,
            brightness: { percent: 51, adb_connected: true, failed: false },
            authorized: true, bound: true, focused: true, power_allowlisted: true, mask_enabled: false }, telemetry: phase === "streaming" ? { samples: 90, actual_mbps: 552, fresh_fps: 90, decode_p95_ms: 8, reuse_pct: 0 } : null, active_video: phase === "streaming" ? video : null,
          gaze_active: true, hands_enabled: true, hands_active: [true, false],
          fps: 90, encode_us: 1250, dynamic_supported: true, hevc_supported: true, av1_supported: true },
        downlink: true, uplink: false, downlink_active: phase === "streaming", uplink_active: false,
        device_id: null, devices: [], mic_source: "UNPROCESSED", output_id: null,
        outputs: [{ id: "speaker-1", name: "Speakers" }], audio_error: null, active_audio: null,
      };
    }};
  });
  await page.goto(server.resolvedUrls.local[0]);
  const failure = "与头显的连接已中断。\n" + "WSAETIMEDOUT (10060) 192.168.1.3:9944\n".repeat(18) + "x".repeat(256);
  await page.evaluate(value => sessionStorage.failure = value, failure);
  const select = page.locator("#language");
  const check = async (language, state, width) => {
    await page.evaluate(() => document.fonts.ready);
    const over = await page.evaluate(() => [...document.querySelectorAll("button, dt, dd, h1, h2, strong, select, main, nav, body")]
      .filter(el => el.scrollWidth > el.clientWidth + 2 && el.clientWidth)
      .map(el => [el.tagName, el.textContent.slice(0, 40), el.scrollWidth - el.clientWidth]));
    if (over.length) errors.push([language, state, width, over]);
    if (process.env.SCREENSHOTS) await page.screenshot({
      animations: "disabled",
      path: process.env.SCREENSHOTS + "/" + [language, state, width].join("-") + ".png", fullPage: !["edit", "comparison"].includes(state),
    });
  };
  const nav = page.locator("nav button");
  const pages = ["overview", "video", "audio", "input", "environment", "settings"];
  const open = key => nav.nth(pages.indexOf(key)).click();
  assert.equal(await page.locator("html").getAttribute("lang"), "ja");
  const theme = page.locator("#theme");
  const palette = () => page.evaluate(() => ["html", "main", ".appearance", "#theme"].map(selector => {
    const style = getComputedStyle(document.querySelector(selector));
    return [style.backgroundColor, style.color, style.borderTopColor];
  }));
  await open("settings");
  assert.equal(await page.locator(".settings-card:has(#language):has(#theme)").count(), 0);
  assert.equal(await theme.inputValue(), "");
  await page.emulateMedia({ colorScheme: "light" });
  const light = await palette();
  await page.emulateMedia({ colorScheme: "dark" });
  const dark = await palette();
  const neutral = /^rgb\((\d+), \1, \1\)$/;
  for (const [i, [bg, fg, border]] of dark.entries()) {
    assert.notEqual(bg, light[i][0]);
    assert.notEqual(fg, light[i][1]);
    assert.match(bg, neutral);
    if (i > 0) assert.match(border, neutral);
  }
  const pageGray = Number(dark[1][0].match(neutral)[1]);
  const cardGray = Number(dark[2][0].match(neutral)[1]);
  assert(cardGray > pageGray && cardGray - pageGray <= 8);
  const accent = await page.locator("nav button[aria-current]").evaluate(el => getComputedStyle(el).color);
  assert.doesNotMatch(accent, neutral);
  await theme.selectOption("light");
  assert.deepEqual(await palette(), light);
  await page.emulateMedia({ colorScheme: "light" });
  await theme.selectOption("dark");
  assert.deepEqual(await palette(), dark);
  await page.reload();
  await open("settings");
  assert.equal(await theme.inputValue(), "dark");
  assert.deepEqual(await palette(), dark);
  await open("audio");
  await page.locator("#output").selectOption("speaker-1");
  await open("settings");
  await page.evaluate(() => window.sameDocument = true);
  for (const language of languages) {
    await select.selectOption(language);
    assert.equal(await page.evaluate(() => window.sameDocument), true);
    assert.equal(await select.inputValue(), language);
    assert.equal(await theme.locator("option:checked").innerText(), translate(language, "theme_dark"));
    assert.equal(await page.evaluate(() => window.tray), language);
    for (const [i,key] of pages.entries()) {
      assert.equal((await nav.nth(i).textContent()).trim(), translate(language, key));
    }
    await open("video");
    const tiers = ["smooth", "standard", "high", "ultra", "ultra_hd", "ultra_hd_alt", "legend", "legend_alt"]
      .map(key => translate(language, key));
    assert.deepEqual(await page.locator("#levels option").allTextContents(), tiers);
    assert.equal(await page.locator("#quality").getAttribute("aria-valuetext"),
      translate(language, "0_1_per_eye", tiers[4], "3120 × 3120"));
    assert(await page.locator("#levels").evaluate(el => el.scrollWidth <= el.clientWidth), language);
    await open("audio");
    assert.equal(await page.locator("#output").inputValue(), "speaker-1");
    assert.equal(await page.locator("#mic-source option:checked").innerText(), translate(language, "raw"));
    await open("settings");
  }
  await select.selectOption("");
  await theme.selectOption("");
  assert.equal(await page.evaluate(() => localStorage.getItem("psvrp.theme")), null);
  assert.deepEqual(await palette(), light);
  assert.equal(await page.evaluate(() => localStorage.getItem("psvrp.language")), null);
  assert.equal(await page.locator("html").getAttribute("lang"), "ja");
  for (const language of languages) {
    await page.emulateMedia({ colorScheme: language === "zh" || language === "ko" ? "dark" : "light" });
    await open("settings");
    await select.selectOption(language);
    for (const [phase, key] of Object.entries({ listening: "waiting_for_headset", streaming: "streaming",
      reconnecting: "headset_on_standby", error: "stream_ended", offline: "core_disconnected" })) {
      await page.evaluate(value => sessionStorage.phase = value, phase);
      await page.reload();
      await page.locator("#session-title").filter({ hasText: translate(language, key) }).waitFor();
      if (phase === "error") {
        assert(!(await page.locator("main").innerText()).includes("WSAETIMEDOUT"));
        await page.locator(".session .diagnostic button").click();
        assert.equal(await page.locator(".session .raw").textContent(), failure);
        await page.locator(".session .diagnostic button").click();
      }
      for (const width of [1024, 640]) {
        await page.setViewportSize({ width, height: width === 640 ? 480 : 700 });
        for (const section of phase === "streaming" ? pages : ["overview"]) {
          await open(section);
          if (section === "input") {
            const bindings = await page.getByRole("button", { name: translate(language, "steamvr_bindings"), exact: true }).boundingBox();
            const add = await page.getByRole("button", { name: translate(language, "import_module"), exact: true }).boundingBox();
            assert(bindings && add && bindings.x < add.x && bindings.y === add.y, language);
          }
          if (language === "en" || language === "ko") {
            assert.doesNotMatch((await page.locator("main").innerText()).replace("简体中文", "").replace("日本語", ""), /[\u4e00-\u9fff]/);
          }
          await check(language, phase + "-" + section, width);
        }
      }
    }
  }
  // Both panels share preferences. Closing the SteamVR tab suspends only
  // its own feeds and preserves the last page and any pending edits.
  await open("settings");
  await select.selectOption("zh");
  const vr = await context.newPage();
  vr.setDefaultTimeout(5000);
  vr.on("pageerror", e => errors.push(e.message));
  await vr.addInitScript(() => { window.__PSVRP_DASHBOARD__ = true; });
  await vr.goto(server.resolvedUrls.local[0]);
  await vr.locator("nav button").last().click();
  assert.equal(await vr.locator(".window-controls").count(), 0);
  await vr.locator("#theme").click();
  await vr.locator(".dashboard-options button").nth(2).click();
  await page.waitForFunction(() => document.querySelector("#theme").value === "dark");
  await select.selectOption("en");
  await vr.waitForFunction(() => document.documentElement.lang === "en");
  await vr.waitForFunction(() => window.watching);
  const show = shown => vr.evaluate(detail => window.dispatchEvent(new CustomEvent("dashboard-visible", { detail })), shown);
  await show(false);
  await vr.waitForFunction(() => !window.watching);
  await show(true);
  await vr.waitForFunction(() => window.watching);
  assert.equal(await vr.locator("#theme").inputValue(), "dark");
  await vr.locator("nav button").nth(1).click();
  await select.selectOption("zh");
  await vr.waitForFunction(() => document.querySelector("#levels option.current")?.textContent === "超高清");
  await select.selectOption("en");
  await vr.waitForFunction(() => document.querySelector("#levels option.current")?.textContent === "Ultra HD");
  const selected = await vr.locator(".choices input:checked + span").first().evaluate(el => {
    const style = getComputedStyle(el);
    return [style.backgroundColor, style.borderTopColor];
  });
  assert.doesNotMatch(selected[0], neutral);
  assert.equal(selected[1], "rgba(0, 0, 0, 0)");
  const slider = await vr.locator("#rate").boundingBox();
  const previous = await vr.locator("#rate").inputValue();
  await vr.mouse.move(slider.x + slider.width * .6, slider.y + slider.height / 2);
  await vr.mouse.down();
  await vr.mouse.move(slider.x + slider.width * .35, slider.y + slider.height / 2, { steps: 6 });
  await vr.mouse.up();
  assert.notEqual(await vr.locator("#rate").inputValue(), previous);
  await vr.waitForFunction(() => window.savedVideo?.mbps === document.querySelector("#rate").valueAsNumber);
  await vr.setViewportSize({ width: 640, height: 480 });
  await vr.locator("nav button").nth(3).click();
  await vr.mouse.move(510, 310);
  await vr.mouse.wheel(0, 320);
  await vr.waitForFunction(() => document.querySelector("main").scrollTop > 0);
  await vr.close();
  await theme.selectOption("");
  for (const language of languages) {
    const t = (key, ...args) => translate(language, key, ...args);
    const showAlignment = async alignment => {
      await page.evaluate(({ language, alignment }) => {
        localStorage.setItem("psvrp.language", language);
        sessionStorage.phase = "streaming";
        sessionStorage.alignment = JSON.stringify({ enabled: true, catalog_ready: true, ...alignment });
      }, { language, alignment });
      await page.reload();
      await open("environment");
      await page.locator("#alignment-label").waitFor();
    };
    const checkContext = async () => {
      const empty = await page.locator(".diagnostic").evaluateAll(nodes =>
        nodes.filter(el => ![...el.childNodes].some(n => n.nodeType === 3 && n.textContent.trim())).length);
      assert.equal(empty, 0, language);
      if (language !== "zh") assert.doesNotMatch(await page.locator("body").innerText(), /偏差超限|未收到有效|核对校准|采样点不足|请等待确认/);
    };
    await showAlignment({ phase: "conflict", applied: true, message: "请核对校准。",
      saved: 1, valid_stations: 2, anchors: [{ target: "studio", anchor: "a1", name: "Studio",
        saved: true, visible: true, selected: true, stations: 2, live_stations: 2,
        warning: "请核对校准。" + failure, station_summary: "两台基站的相对位置偏差已超限。" }] });
    const warning = page.locator(".row-warning");
    assert((await warning.innerText()).includes(t("review_anchor")));
    assert(!(await warning.innerText()).includes("WSAETIMEDOUT"));
    if (language !== "zh") assert((await page.locator("#alignment-note").innerText()).includes(t("anchor_conflict_check_room_and_station_positions")));
    await checkContext();
    await warning.locator("button").press("Enter");
    assert((await warning.innerText()).includes("WSAETIMEDOUT"));
    assert(await warning.locator(".raw").evaluate(el => el.scrollHeight > el.clientHeight));
    await warning.locator("button").press("Enter");
    await page.locator(".entry .tools .link").first().press("Enter");
    await page.locator("#station-check-title").waitFor();
    const report = await page.locator("dialog").innerText();
    assert(report.includes(t("layout_over")));
    if (language !== "zh") assert(report.includes(t("layout_max", 2, "41.0", "0.61")));
    await checkContext();
    await check(language, "comparison", 640);
    await page.keyboard.press("Escape");
    await showAlignment({ phase: "manual", targets: [{ serial: "T1", tracker: true, valid: true }],
      manual: { serial: "T1", id: 5, offset_mm: [0,0,0], ready: true, message: "采样点不足，请等待确认。",
        points: [{ source_m: [1,0,0], target_m: [0,0,1] }] } });
    if (language !== "zh") assert((await page.locator(".manual").innerText()).includes(t("align_to_the_object_sample_at_least")));
    await checkContext();
    await check(language, "manual", 640);
  }
  assert.equal(await page.evaluate(() => sessionStorage.unexpected), undefined);
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
  server.httpServer.close();
}
