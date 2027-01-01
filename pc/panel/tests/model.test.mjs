import test from "node:test";
import assert from "node:assert/strict";
import {
  alignmentPhase, overviewAlignment, applyingVideo, armFlagRequirements, audioSummary, canApply, captureOptions, captureStatus, currentFusionSources, direction, faceStatus, fusionNote, fusionOptions, gazeStatus, micSources, pendingAudio, picture, posePreview, preferences,
  headsetReport, labDefaults, projectionStatus, qualityLevels, stationSource, stationUncertainty, steamVrExitReminder, steamVrMode, validVideo, videoChanged,
} from "../src/model.ts";

test("restoring stream defaults enables the five supported optimizations", () => {
  assert.deepEqual(labDefaults, { flags: 27, gaze_steps: 1 });
});

test("face capture, output and avatar support are independent", () => {
  const report = { state: "tracking", route: "native", settings: { output: "vrchat" } };
  for (const [state, expected] of [
    ["off", /已关闭面部采集和输出/], ["disconnected", /等待头显连接.*系统提示授权/],
    ["not_negotiated", /更新电脑和头显应用.*从头显连接页重新连接/],
    ["permission", /面部追踪和录音权限/], ["unsupported", /不支持/],
    ["unfocused", /失焦/], ["lost", /中断/], ["waiting", /确认/],
  ]) {
    assert.match(faceStatus({ ...report, state }), expected);
  }
  assert.match(faceStatus(report), /发送原生面捕/);
  assert.match(faceStatus({ ...report, settings: { output: "paused" } }), /暂停输出.*仍在采集/);
  assert.match(faceStatus({ ...report, route: "parameters" }), /发送 avatar v2 参数/);
  assert.match(faceStatus({ ...report, route: "eyes" }), /未启用完整面捕.*未发现兼容的 v2 参数.*仅发送原生眼动/);
  assert.match(faceStatus({ ...report, route: "waiting" }), /开启 OSC/);
  assert.match(faceStatus({ ...report, route: "error" }), /发送失败/);
});

test("session alignment and anchor synchronization report independent states", () => {
  const state = { enabled: true, applied: true, catalog_ready: false, phase: "error" };
  for (const phase of ["syncing", "waiting", "error"]) {
    const applied = { ...state, phase, current: { source: "manual" } };
    assert.equal(alignmentPhase(applied), "active");
    assert.equal(alignmentPhase({ ...applied, applied: false }), phase);
    assert.equal(alignmentPhase({ ...applied, manual: { fitted: true } }), "manual");
    assert.equal(alignmentPhase({ ...applied, enabled: false }), "disabled");
  }
  assert.equal(alignmentPhase({ ...state, phase: "external", applied: false, current: { source: "external" } }), "external");
  assert.equal(alignmentPhase({ ...state, current: null }), "error");
  assert.equal(alignmentPhase({ ...state, current: { source: "identity" } }), "error");
  assert.equal(alignmentPhase({ ...state, phase: "blocked", current: { source: "manual" } }), "blocked");
});

test("overview distinguishes waiting, local, external and failed alignment", () => {
  const on = { enabled: true, devices: 0, phase: "waiting", message: "" };
  assert.equal(overviewAlignment({ ...on, enabled: false }), null);
  assert.equal(overviewAlignment(on).label, "等待设备");
  assert.equal(overviewAlignment({ ...on, devices: 1, phase: "ready" }).label, "待校准");
  assert.equal(overviewAlignment({ ...on, phase: "active", applied: true }).tone, "online");
  assert.equal(overviewAlignment({ ...on, external_active: true }).label, "外部校准生效");
  assert.equal(overviewAlignment({ ...on, phase: "manual" }).label, "手动校准中");
  assert.equal(overviewAlignment(on, true).tone, "warning");
  for (const phase of ["blocked", "error", "conflict"]) {
    const problem = { ...on, phase, message: "检查驱动" };
    assert.equal(overviewAlignment(problem).tone, "warning");
    assert.match(overviewAlignment(problem).detail, /检查驱动/);
    assert.match(overviewAlignment({ ...problem, applied: true }).detail, /仍然生效/);
  }
});

const base = {
  phase: "idle",
  peer: null,
  downlink: true,
  uplink: false,
  downlink_active: false,
  uplink_active: false,
  device_id: null,
  devices: [],
  outputs: [{ id: "out", name: "Speakers" }],
  output_id: null,
  mic_source: "UNPROCESSED",
  audio_error: null,
  active_audio: null,
};

test("an unavailable core cannot receive settings", () => {
  assert.equal(direction(null, "uplink"), "状态未知");
  assert.equal(canApply(null, preferences(base)), false);
});

test("overview follows each active audio route independently from the saved settings", () => {
  const s = {
    ...base, uplink: true, device_id: "next", devices: [{ id: "mic", name: "Virtual Mic" }, { id: "next", name: "Cable" }],
    active_audio: { ...preferences(base), uplink: true, output_id: "out", device_id: "mic", mic_source: "VOICE_COMMUNICATION" },
  };
  assert.deepEqual(audioSummary({ ...s, downlink_active: true }),
    { output: "Speakers", input: "Cable", mode: "原始采集" });
  assert.deepEqual(audioSummary({ ...s, uplink_active: true }),
    { output: "系统默认播放设备", input: "Virtual Mic", mode: "语音通话" });
  assert.equal(audioSummary(base).input, "未检测到虚拟麦克风");
  assert.equal(audioSummary({ ...s, device_id: null }).input, "未选择");
  assert.equal(audioSummary({ ...s, devices: [] }).input, "设备不可用");
  assert.equal(audioSummary({ ...s, output_id: "missing" }).output, "设备不可用");
});

test("controller fusion reports launch results separately from the saved preference", () => {
  const note = (enabled, left, right = left) => fusionNote({
    index_fusion: enabled, phase: "reconnecting", stream: { index_fusion: [left, right] },
  });
  assert.equal(fusionNote(base), "");
  assert.equal(note(false, "off"), "");
  assert.match(note(true, "off"), /未开启.*下次启动将开启/);
  assert.match(note(false, "matched"), /已启用 Index 1.0 内置配置.*下次启动将关闭/);
  assert.match(note(true, "matched", "missing"), /左手已启用 Index 1.0 内置配置.*右手未找到/);
  assert.match(note(true, "ambiguous", "stock_profile"), /配置冲突.*手柄原版配置/);
  assert.match(note(true, "learning", "incompatible"), /左手正在学习手柄输入，保留普通输入.*右手学习配置与本机资源不兼容，保留普通输入/);
  assert.match(note(false, "learned"), /已启用学习配置.*下次启动将关闭/);
  assert.match(note(true, "private"), /私有实例/);
  assert.match(note(true, "no_hands"), /手追不可用/);
  assert.match(note(true, "proxy_unavailable"), /代理缺失/);
});

test("fusion sources follow the active driver and clear during standby", () => {
  const read = (sources, sides = ["matched", "stock_profile"], phase = "streaming") =>
    currentFusionSources({ phase, index_fusion: false,
      stream: { index_fusion: sides, fusion_sources: sources, hands_active: [false, true] } });
  assert.deepEqual(read([1, 2]), [
    { hand: "左手", source: "PICO 手追", tracked: true },
    { hand: "右手", source: "实体手柄", tracked: true },
  ]);
  assert.deepEqual(read([0, 3]), [
    { hand: "左手", source: "融合未激活", tracked: false },
    { hand: "右手", source: "暂无有效追踪", tracked: false },
  ]);
  assert.deepEqual(read([4, 5]), [
    { hand: "左手", source: "实体手柄已接管输入，位姿无效", tracked: false },
    { hand: "右手", source: "注册失败，已回退普通手追", tracked: false },
  ]);
  assert.deepEqual(read([1, 2], ["missing", "off"]), []);
  assert.deepEqual(read([1, 2], ["learning", "incompatible"]), []);
  assert.deepEqual(read([1, 2], ["unavailable", "preset"]), [
    { hand: "右手", source: "实体手柄", tracked: true },
  ]);
  assert.deepEqual(read([2, 1], ["learned", "learning"]), [
    { hand: "左手", source: "实体手柄", tracked: true },
  ]);
  assert.deepEqual(read([2, 1], ["learned", "learned"]), read([2, 1]));
  assert.deepEqual(read([null, 7]), [{ hand: "右手", source: "未知来源", tracked: false }]);
  assert.deepEqual(read(undefined), []);
  for (const phase of ["idle", "connected", "reconnecting", "stopping"]) {
    assert.deepEqual(read([2, 1], undefined, phase), []);
  }
});

test("fusion presets reflect only the local catalog and never replace a saved selection", () => {
  const snapshot = { index_fusion: false, fusion_preset: "off", fusion_presets: [] };
  assert.deepEqual([...fusionOptions(snapshot).names.values()], ["关闭", "自动识别"]);
  snapshot.fusion_presets.push({ id: "fixture", name: "本机手柄" });
  assert.deepEqual([...fusionOptions(snapshot).names.values()], ["关闭", "自动识别", "本机手柄"]);
  assert.equal(snapshot.fusion_preset, "off");
  snapshot.fusion_preset = "removed";
  const options = fusionOptions(snapshot);
  assert(options.unavailable);
  assert.equal(options.names.get("removed"), "不可用（removed）");
  assert.equal(snapshot.fusion_preset, "removed");
  snapshot.fusion_presets.push({ id: "removed", name: "重新安装的手柄" });
  assert(!fusionOptions(snapshot).unavailable);
});

test("preset changes compare the saved id to the actual SteamVR launch id", () => {
  const note = (saved, active, state = "preset") => fusionNote({
    index_fusion: saved !== "off", fusion_preset: saved,
    fusion_presets: [{ id: "demo", name: "演示手柄" }],
    stream: { fusion_preset: active, index_fusion: [state, state] },
  });
  assert.equal(note("demo", null), "");
  assert.equal(note("off", "off", "off"), "");
  assert.match(note("auto", "off", "off"), /本次启动 · 关闭.*下次启动将使用「自动识别」/);
  assert.match(note("demo", "auto"), /自动识别.*下次启动将使用「演示手柄」/);
  assert.match(note("auto", "demo"), /演示手柄.*下次启动将使用「自动识别」/);
  assert.match(note("off", "demo"), /演示手柄.*下次启动将关闭融合/);
  assert.equal(note("demo", "demo"), "本次启动 · 演示手柄 · 已启用手柄预设。");
  assert.match(note("missing", "missing", "unavailable"), /预设已不可用，保留普通输入/);
});

test("one uncertainty source per room, including old cores and genuine zeros", () => {
  const driver = { connected: true, valid: true, reported: [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0] };
  const known = { ...driver, openhouse_uncertainty_mm: 0, database_variance: 0.0000240486934 };
  const missing = { ...driver, openhouse_uncertainty_mm: null, database_variance: 0 };
  const stations = [missing, known];
  assert.equal(stationSource({ stations }), "openhouse");
  assert.equal(stationSource({ station_source: "database", stations }), "database");
  assert.equal(stationSource({ station_source: "openhouse", stations: [missing] }), "openhouse");
  assert.equal(stationSource({ stations: [missing] }), "database");
  assert.equal(stationUncertainty(missing, "openhouse").text, "未提供");
  assert.equal(stationUncertainty(known, "openhouse").text, "0 mm");
  assert.equal(stationUncertainty(missing, "database").text, "约 0 mm");
  assert.deepEqual(stationUncertainty(known, "database"), {
    text: "约 4.904 mm", title: "数据库历史方差原值（variance） 0.0000240486934，仅供参考",
  });
  assert.equal(stationUncertainty({ ...driver, database_variance: 1e-22 }, "database").text, "< 0.001 mm");
  for (const state of [{ connected: false }, { connected: null }, { valid: false }, { valid: null }, { reported: null }]) {
    for (const source of ["openhouse", "database"]) {
      const station = { ...known, ...state, database: driver.reported };
      assert.deepEqual(stationUncertainty(station, source), { text: "—", title: undefined });
    }
  }
  for (const value of [null, undefined, NaN, Infinity, -1]) {
    const invalid = { ...driver, database_variance: value, openhouse_uncertainty_mm: value };
    assert.equal(stationSource({ stations: [invalid] }), "database");
    for (const source of ["openhouse", "database"]) {
      assert.deepEqual(stationUncertainty(invalid, source), { text: "未提供", title: undefined });
    }
  }
});

test("Lighthouse pose previews use metres and intrinsic Y-X-Z degrees", () => {
  // Ry(90°) Rx(30°) Rz(-90°), plus translation.
  const c = Math.sqrt(3) / 2;
  const m = [-0.5, 0, c, 0.12345, -c, 0, -0.5, -2.6, 0, -1, 0, 1];
  assert.deepEqual(posePreview(m), {
    position: ["0.123", "-2.600", "1.000"], angles: ["90.00", "30.00", "-90.00"], singular: false,
  });
});

test("Euler previews preserve the combined turn at both pitch poles despite rounding noise", () => {
  const s = Math.SQRT1_2;
  for (const sign of [1, -1]) {
    // Ry(0°) Rx(±90°) Rz(45°) leaves yaw ∓45° when roll is fixed at 0°.
    const m = [s, -s, 1e-9, 0, -1e-10, 1e-10, -sign * 1.00000001, 0, sign * s, sign * s, 0, 0];
    const preview = posePreview(m);
    assert(preview.singular);
    assert.deepEqual(preview.angles, sign > 0 ? ["-45.00", "90.00", "0.00"] : ["45.00", "-90.00", "0.00"]);
  }
});

test("tiny negative values never display a negative zero or change the raw pose", () => {
  const m = [1, 1e-9, -1e-9, -0.00004, -1e-9, 1, 1e-9, -0, 1e-9, -1e-9, 1, 0];
  assert.deepEqual(posePreview(Object.freeze(m)), {
    position: ["0.000", "0.000", "0.000"], angles: ["0.00", "0.00", "0.00"], singular: false,
  });
});

test("no offline arm warnings or old reports when a headset disconnects", () => {
  for (const phase of ["idle", "listening", "connected", "reconnecting", "error"]) {
    const saved = { enabled: true, arms: true, protect_overlay: true };
    const headset_input = { live: true, extended: true, arm_supported: true, passthrough: true };
    const result = headsetReport({ ...base, phase, passthrough: saved, stream: { headset_input } });
    assert.equal(result.report, null);
    assert.equal(result.flagsReady, false);
    assert.equal(result.armIssue, null);
    assert.equal(result.active, null);
  }
});

test("only two current APK flags gate arms, independently of accessibility and room passthrough", () => {
  const input = { live: true, extended: true, allow_input: false, authorized: false, bound: false,
    accessibility: false, service_bound: false, arm_supported: true, can_open_by_app: false, mask_enabled: true, passthrough: true };
  const read = (extra, arms = true, setup = {}, enabled = true) => headsetReport({
    ...base, phase: "streaming", passthrough: { enabled, arms, protect_overlay: false },
    stream: { headset_input: { ...input, ...extra } },
    headset_setup: { can_configure: true, busy: false, ...setup },
  });
  assert.deepEqual(read({}).flags, armFlagRequirements(true));
  assert.equal(read({}).flagsReady, true);
  assert.equal(read({}).armIssue, null);
  assert.equal(read({ accessibility: null }).armIssue, null);
  const needsAdb = { arm_sync_needs_adb: true };
  assert.equal(read({}, true, needsAdb).armAlert, null);
  for (const [key, required] of [["can_open_by_app", false], ["mask_enabled", true]]) {
    for (const value of [!required, null, undefined]) {
      const current = read({ [key]: value });
      assert.equal(current.flagsReady, false);
      assert.equal(current.armAlert, null);
      assert.match(current.armStatus, value == null ? /尚未确认/ : /正在同步/);
      assert.equal(current.active, true);
    }
    assert.equal(read({ [key]: !required }, true, needsAdb).armIssue, "adb");
    // Empty values share null with unreadable fields in the display model,
    // but the core can detect an explicit empty value from the APK status code.
    assert.equal(read({ [key]: null }, true, needsAdb).armIssue, "adb");
  }
  for (const can_open_by_app of [true, false, null]) {
    assert.equal(read({ can_open_by_app, mask_enabled: false }, false).flagsReady, true);
    assert.equal(read({ can_open_by_app, mask_enabled: false }, false, needsAdb).armIssue, null);
    assert.equal(read({ can_open_by_app, mask_enabled: true }, false).armIssue, null);
    assert.equal(read({ can_open_by_app, mask_enabled: true }, false, needsAdb).armIssue, "adb");
  }
  const unknown = read({ can_open_by_app: null, mask_enabled: null }, false);
  assert(!unknown.flagsReady && !unknown.armAlert);
  assert.match(unknown.armStatus, /尚未确认/);
  assert.equal(read({ passthrough: null }).active, null);
  assert.equal(read({ live: false }, true, needsAdb).armAlert, null);
  assert.equal(read({ extended: false }).armIssue, "unsupported");
  assert.equal(read({ arm_supported: false }).armIssue, "unsupported");
  assert.equal(read({ arm_unavailable: true }).armIssue, "runtime");
  const mismatch = { mask_enabled: false };
  assert.equal(read(mismatch, true, { can_configure: false }).armIssue, "unmatched");
  assert.equal(read(mismatch, true, { can_configure: false, busy: true }).armIssue, null);
  assert.equal(read({}, true, { can_configure: false }).armIssue, null);
  const pending = { arm_sync_pending: true };
  assert.match(read(mismatch, true, pending).armStatus, /等待头显确认/);
  assert.match(read({ live: false }, true, pending).armStatus, /等待头显确认/);
  assert.equal(read(mismatch, true, pending).armAlert, null);
  const busy = { arm_sync_busy: true };
  assert.match(read(mismatch, true, busy).armStatus, /正在通过 ADB/);
  const failure = { arm_sync_error: "手臂设置未确认" };
  assert.equal(read(mismatch, true, { ...failure, ...busy, ...pending }).armAlert, failure.arm_sync_error);
  for (const setup of [{}, pending, busy, failure, needsAdb]) {
    const off = read(mismatch, true, setup, false);
    assert(!off.armIssue && !off.armStatus && !off.armAlert);
    assert.equal(off.armError, setup.arm_sync_error ?? null);
  }
});

test("PC projection selection and driver acknowledgment are independent of headset and passthrough", () => {
  const read = (selected, mode, extra = {}) => projectionStatus({
    ...base, passthrough: { enabled: false, projection_correction: selected },
    stream: { projection_mode: mode, ...extra },
  });
  assert.match(projectionStatus(base).text, /已选头显原始投影.*等待驱动回报/);
  assert.match(read(true, null).text, /已选透视投影.*等待驱动回报/);
  assert.match(read(false, "calibrated").text, /已选头显原始投影.*驱动正在使用透视投影/);
  assert.match(read(true, "native").text, /已选透视投影.*驱动正在使用头显原始投影/);
  assert.equal(read(false, "native").text, "驱动正在使用头显原始投影。");
  const legacy = { passthrough_supported: false, headset_input: { live: false, extended: false } };
  assert.deepEqual(read(true, "calibrated", legacy), { warning: false, text: "驱动正在使用透视投影。" });
  assert(read(true, "unavailable").warning);
  assert.match(read(true, "unavailable").text, /透视投影不可用.*头显原始投影/);
});

test("known legacy clients, no heartbeat, and missing status are distinct", () => {
  const read = stream => headsetReport({ ...base, phase: "streaming", passthrough: { enabled: true, arms: true }, stream });
  assert.match(read({}).armStatus, /等待头显回报/);
  for (const supported of [false, true]) {
    const client = read({ passthrough_supported: supported });
    assert.equal(client.supported, supported);
    assert(client.legacy && client.extensionUnsupported);
  }
  assert(read({ headset_input: { live: true, extended: false } }).extensionUnsupported);
  const interrupted = read({ passthrough_supported: true, headset_input: { live: false, extended: true } });
  assert.equal(interrupted.armAlert, null);
  assert.match(interrupted.armStatus, /等待头显回报/);
  assert(!interrupted.legacy && !interrupted.extensionUnsupported);
});

test("headset capture distinguishes confirmed preferences from active subscriptions", () => {
  const input = { live: true, focused: true, authorized: true, bound: true, paused: false, settings: 19,
    rotating: true, intercept: 3, navigation: true };
  assert.deepEqual(captureOptions.map(o => o.bit), [16, 1, 2, 4, 8]);
  assert.equal(captureStatus(input, false), "等待头显连接");
  assert.equal(captureStatus(null, true), "未连接头显输入");
  for (const [changes, label] of [
    [{ live: false }, "头显输入已中断"],
    [{ paused: true, focused: false }, "本次接管已暂停"],
    [{ extended: true, allow_input: false, authorized: false }, "等待无障碍授权"],
    [{ rotating: false, intercept: 0, home: true, settings: 0 }, "已拦截系统菜单"],
    [{ authorized: false, bound: false }, "等待无障碍授权"],
    [{ bound: false }, "等待输入服务"],
    [{ focused: false }, "等待串流回到前台"],
    [{ rotating: false, intercept: 0, navigation: false }, "等待接管"],
    [{ settings: 0, rotating: false, intercept: 0, navigation: false }, "由系统控制"],
    [{ navigation: false }, "系统菜单可用"],
    [{ pending: true }, "已拦截系统菜单"],
  ]) assert.equal(captureStatus({ ...input, ...changes }, true), label);
});

test("only confirmed SteamVR activity while listening prompts the user to exit", () => {
  const status = { ...base, phase: "listening", stream: {} };
  assert.equal(steamVrExitReminder(null), "");
  assert.equal(steamVrExitReminder(status), "");
  for (const running of [true, false, true, null, undefined]) {
    status.stream.steamvr_running = running;
    assert.equal(steamVrExitReminder(status), running ? "请先退出 SteamVR" : "");
  }
  status.stream.steamvr_running = true;
  for (const phase of ["idle", "connected", "streaming", "reconnecting", "stopping", "error"]) {
    assert.equal(steamVrExitReminder({ ...status, phase }), "");
  }
});

test("SteamVR defaults to the user's environment without guessing the running mode", () => {
  for (const status of [null, base, { ...base, stream: {} }]) {
    assert.deepEqual(steamVrMode(status), { saved: false, active: null, pending: false });
  }
  for (const saved of [true, false]) {
    for (const [active, pending] of [[null, false], [saved, false], [!saved, true]]) {
      const status = { ...base, private_steamvr: saved, stream: { private_steamvr: active } };
      assert.deepEqual(steamVrMode(status), { saved, active, pending });
    }
  }
});

test("changing playback does not require a microphone", () => {
  assert.equal(canApply(base, preferences(base)), false);
  assert.equal(canApply(base, { ...preferences(base), downlink: false }), true);
  const missing = { ...base, uplink: true, device_id: "old" };
  assert.equal(direction(missing, "uplink"), "设备不可用");
  assert.equal(canApply(missing, { ...preferences(missing), downlink: false }), true);
  assert.equal(canApply(missing, { ...preferences(missing), uplink: false }), true);
});

test("microphone activation requires an explicit available device", () => {
  const status = { ...base, devices: [{ id: "mic", name: "Virtual microphone" }] };
  const draft = { ...preferences(base), uplink: true };
  assert.equal(canApply(status, draft), false);
  assert.equal(canApply(status, { ...draft, device_id: "old" }), false);
  assert.equal(canApply(status, { ...draft, device_id: "mic" }), true);
});

test("configured audio is distinct from negotiated audio", () => {
  assert.equal(direction(base, "downlink"), "等待连接");
  assert.equal(direction(base, "uplink"), "已关闭");
  assert.equal(direction({ ...base, downlink_active: true }, "downlink"), "传输中");
});

test("the system default is explicit and a missing saved output never silently falls back", () => {
  const s = { ...base, output_id: "unplugged" };
  assert.equal(preferences(s).output_id, "unplugged");
  assert.equal(direction(s, "downlink"), "设备不可用");
  assert(canApply(s, { ...s, mic_source: "MIC" }));
  assert(canApply(s, { ...s, downlink: false }));
  assert(canApply(s, { ...s, output_id: null }));
  assert(canApply(s, { ...s, output_id: "out" }));
  assert(!canApply({ ...s, downlink: false }, s));
  assert(!canApply(base, s));
});

test("mic processing is saved independently of permissions and the live device", () => {
  for (const source of Object.keys(micSources)) {
    const s = { ...base, mic_source: source };
    assert.equal(preferences(s).mic_source, source);
    assert.equal(canApply(base, s), source !== "UNPROCESSED");
    assert.equal(direction(s, "uplink"), "已关闭");
  }
  assert(!canApply(base, { ...base, mic_source: "UNKNOWN" }));
});

test("live transfer, missing permissions and pending device changes are independent", () => {
  const s = {
    ...base, active_audio: preferences(base), output_id: "out", uplink: true,
    device_id: "mic", devices: [{ id: "mic", name: "Virtual microphone" }], downlink_active: true,
  };
  assert.equal(direction(s, "downlink"), "传输中");
  assert(pendingAudio(s, "downlink"));
  assert.equal(direction(s, "uplink"), "下次连接生效");
  s.active_audio = preferences(s);
  assert(!pendingAudio(s, "uplink"));
  assert.equal(direction(s, "uplink"), "未传输");
  assert(pendingAudio({ ...s, mic_source: "VOICE_COMMUNICATION" }, "uplink"));
  assert(!pendingAudio({ ...s, uplink: false }, "uplink"));
});

test("cannot retain a new device that disappeared while editing", () => {
  assert.equal(canApply(base, { ...preferences(base), device_id: "lost" }), false);
});

const video = {
  scale: 200, foveated: true, quad_views: false, legend_plus: true,
  outer: 40, inner: 100, codec: "avc", preset: 1, render_size: 5184, mbps: 600,
};

test("SteamVR resolution sync defaults on without making an encoder change", () => {
  const off = { ...video, sync_steamvr_resolution: false };
  assert(validVideo(off));
  assert(!validVideo({ ...video, sync_steamvr_resolution: "false" }));
  assert(!videoChanged(video, { ...video, sync_steamvr_resolution: true }));
  assert(videoChanged(video, off));
  assert(!applyingVideo({ phase: "streaming", video: off, stream: { active_video: video } }));
});

test("AADT reports reference and visible dimensions per eye", () => {
  const legendPlus = qualityLevels.at(-1);
  assert.deepEqual(picture(legendPlus, null), {
    render: "5184 × 5184", color: "2160 × 2160", ppd: "54.6", source: "参考视场", degrees: 95,
  });
  assert.deepEqual(picture(legendPlus, 100), {
    render: "5184 × 5184", color: "2160 × 2160", ppd: "51.8", source: "水平视场", degrees: 100,
  });
  assert.equal(picture(legendPlus, 100, 94).degrees, 100);
  for (const fov of [null, NaN, 0, -1, 180, Infinity]) {
    assert.equal(picture(legendPlus, fov, fov).degrees, 95);
    const cached = picture(legendPlus, fov, 97.25);
    assert.equal(cached.source, "上次视场");
    assert.equal(cached.degrees, 97.25);
    assert.equal(cached.ppd, (5184 / 97.25).toFixed(1));
  }
});

test("quality steps pair each render target with its AADT colour area and outer density", () => {
  const sizes = [1728, 1920, 2208, 2592, 3120, 3480, 4320, 5184];
  const colors = [864, 960, 1104, 1296, 1300, 1450, 1800, 2160];
  assert.deepEqual(qualityLevels.map(q => q.size), sizes);
  for (const [i, q] of qualityLevels.entries()) {
    const draft = { ...video, render_size: sizes[i], outer: i < 4 ? 60 : 40 };
    assert(validVideo(draft));
    assert(!validVideo({ ...draft, outer: i < 4 ? 40 : 60 }));
    assert.equal(videoChanged(video, draft), i !== 7);
    const preview = picture(q, 100);
    assert.equal(preview.render, `${sizes[i]} × ${sizes[i]}`);
    assert.equal(preview.color, `${colors[i]} × ${colors[i]}`);
    assert.equal(preview.ppd, (sizes[i] / 100).toFixed(1));
  }
});

test("AADT accepts AVC, HEVC and AV1 at P1, P3 or P5", () => {
  for (const codec of ["avc", "hevc", "av1", "hevc10", "av1_10"]) {
    for (const preset of [1, 3, 5]) {
      const draft = { ...video, codec, preset };
      assert(validVideo(draft));
      assert.equal(videoChanged(video, draft), codec !== "avc" || preset !== 1);
    }
  }
  for (const changes of [
    { scale: 100 }, { outer: 41 }, { inner: 99 }, { quad_views: "true" }, { quad_views: undefined },
    { codec: undefined }, { codec: "HEVC" }, { codec: "vp9" },
    { encoder: "unknown" }, { encoder: null },
    { preset: 2 }, { preset: 4 }, { preset: 7 }, { preset: "1" },
    { foveated: false }, { legend_plus: false }, { legend_plus: undefined },
    { render_size: 5000 }, { render_size: 5184.1 }, { render_size: undefined },
  ]) assert(!validVideo({ ...video, ...changes }));
});

test("only pending live changes request fast status updates", () => {
  const stream = { active_video: video, dynamic_supported: true, hevc_supported: true };
  const pending = (changes, capabilities = {}) => applyingVideo({
    phase: "streaming", video: { ...video, ...changes }, stream: { ...stream, ...capabilities },
  });
  assert(!pending({}));
  assert(validVideo({ ...video, encoder: "amf" }));
  assert(!pending({ encoder: "amf" }));
  assert(videoChanged({ ...video, encoder: "amf" }, video));
  assert(!videoChanged({ ...video, encoder: "auto" }, video));
  const quad = { ...video, quad_views: true };
  assert(validVideo(quad));
  assert(videoChanged(quad, video));
  assert(!pending({ quad_views: true }));
  assert(!pending({}, { active_video: quad }));
  assert(pending({ quad_views: true, mbps: 400 }));
  for (const codec of ["hevc444", "hevc444_8", "av1_444_8", "av1_444_10"]) {
    assert(validVideo({ ...video, codec, render_size: 2592, outer: 60 }));
    assert(!validVideo({ ...video, codec }));
  }
  assert(!pending({ codec: "hevc10" }, { active_video: { ...video, codec: "hevc" } }));
  assert(pending({ codec: "hevc10" }, { active_video: { ...video, codec: "hevc" }, ten_bit_supported: true }));
  assert(pending({ codec: "av1" }, { av1_supported: true }));
  assert(!pending({ codec: "av1" }, { hevc_supported: false }));
  assert(!pending({ codec: "av1" }, { active_video: { ...video, codec: "hevc" } }));
  assert(!pending({ codec: "av1" }, { av1_supported: true, active_video: { ...video, encoder: "amf", codec: "hevc" } }));
  assert(pending({ codec: "hevc" }));
  assert(!pending({ codec: "hevc" }, { hevc_supported: false }));
  assert(pending({ codec: "hevc", preset: 3 }, { hevc_supported: false }));
  assert(pending({ render_size: 4320 }));
  assert(!pending({ render_size: 4320, codec: "hevc" }, { dynamic_supported: false }));
  assert(pending({ preset: 5 }, { dynamic_supported: false }));
  assert(pending({ mbps: 400 }, { dynamic_supported: false }));
  assert(!pending({ preset: 5 }, { video_error: "切换失败" }));
  assert(!pending({ preset: 5 }, { active_video: null }));
});

test("only a total integer bitrate in range can be saved", () => {
  for (const mbps of [20, 21, 500, 501, 599, 600, 999, 1000]) assert(validVideo({ ...video, mbps }));
  for (const mbps of [19, 1001, NaN, 600.5, Infinity]) assert(!validVideo({ ...video, mbps }));
  assert(!videoChanged(video, { ...video }));
  assert(videoChanged(video, { ...video, mbps: 599 }));
});

test("gaze tracking and centre fallback reflect the live session", () => {
  assert.equal(gazeStatus(null), "未连接头显");
  assert.equal(gazeStatus({ active_video: null, gaze_active: true }), "未连接头显");
  assert.equal(gazeStatus({ active_video: video, gaze_active: true }), "眼动跟随");
  assert.equal(gazeStatus({ active_video: video, gaze_active: false }), "暂无眼动数据 · 固定中心");
  const quad = { ...video, quad_views: true };
  assert.equal(gazeStatus({ active_video: quad, quad_mode: "fixed", gaze_active: true }), "眼动正在捕获");
  assert.equal(gazeStatus({ active_video: quad, quad_mode: "fixed", gaze_active: false }), "眼动无数据");
});
