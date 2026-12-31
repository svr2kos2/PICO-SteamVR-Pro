<script lang="ts">
  import { FlaskConical, RotateCcw } from "@lucide/svelte";
  import type { Lab, Snapshot } from "./model";

  let { core, settings, experiment, busy }: {
    core: Snapshot; settings: Lab; busy: boolean;
    experiment: (command: string, args: Record<string, unknown>) => Promise<void>;
  } = $props();
  const baseline: Lab = { flags: 0, gaze_steps: 0, phase_target_us: 0, abr: 0 };
  const features = [
    [1, "常量辅助图", "跳过全不透明蒙版的复制"],
    [2, "事件唤醒", "编码完成后立即通知核心"],
    [4, "刷新相位同步", "用双眼到达时机微调 PC 节奏"],
    [8, "Vulkan 快速合成", "减少不透明画面的合成开销"],
  ] as const;
  const udpNames: Record<string, string> = { off:"关闭", unsupported:"版本不支持", probing:"探测中", active:"已启用", fallback:"已回退 TCP" };
  const bench = $derived(core.benchmark);
  const stream = $derived(core.stream);
  const t = $derived(stream?.telemetry);
  const total = $derived(features.filter(([bit]) => settings.flags & bit).length + Number(!!settings.gaze_steps)
    + Number(!!settings.abr) + Number(!!(settings.flags & 48)));
  let error = $state("");
  let expanded = $state(false);
  async function run(command: string, args: Record<string, unknown>) {
    error = "";
    try { await experiment(command, args); }
    catch (e) { error = typeof e === "string" ? e : "操作失败，请检查实验版核心。"; }
  }
  function update(change: Partial<Lab>) {
    void run("set_lab", { settings: { ...settings, ...change } });
  }
</script>

<details class="settings-card lab" bind:open={expanded}>
  <summary>
    <FlaskConical size={17}/> 串流实验室
    <small>{bench?.running ? bench.stage : total ? total + " 项实验" : "基线"}</small>
    {#if t}<span>{t.fresh_fps.toFixed(1)} 新帧/秒 · 复用 {t.reuse_pct.toFixed(1)}%</span>{/if}
    <b aria-hidden="true">{expanded ? "−" : "+"}</b>
  </summary>
  {#if expanded}
    {#if t}
      <dl>
        {#each [
          ["视频载荷", t.actual_mbps.toFixed(1) + " Mbps"],
          ["提交 / 新帧", t.xr_fps.toFixed(1) + " / " + t.fresh_fps.toFixed(1)],
          ["复用 / 姿态异常", t.reuse_pct.toFixed(1) + "% / " + t.pose_jitter_pct.toFixed(1) + "%"],
          ["解码积压 P95", t.backlog.toFixed(0) + " 对"],
          ["合成编码 P95", t.encode_p95_ms.toFixed(2) + " ms"],
          ["发送耗时 P95", t.send_p95_ms.toFixed(2) + " ms"],
          ["收齐间隔 P95", t.received_gap_p95_ms.toFixed(2) + " ms"],
          ["首眼入队至左右出队", t.decode_left_ms.toFixed(1) + " / " + t.decode_right_ms.toFixed(1) + " ms"],
          ["双眼出队差 P95", t.pair_gap_p95_ms.toFixed(2) + " ms"],
          ["双眼解码 P95", t.decode_p95_ms.toFixed(2) + " ms"],
          ["收齐至预计显示", t.receive_to_pred_ms.toFixed(1) + " ms"],
          ["取图至预计显示", t.pick_to_pred_ms.toFixed(1) + " ms"],
          ["源姿态至预计显示", t.pose_to_pred_ms.toFixed(1) + " ms"],
          ["到帧相位", t.phase_samples ? (t.phase_us / 1000).toFixed(2) + " ms" : "—"],
          ["相位偏差 P90", t.phase_samples ? (t.phase_spread_us / 1000).toFixed(2) + " ms" : "—"],
          ["Vulkan 快速合成", t.opaque_pct == null ? "—" : t.opaque_pct.toFixed(1) + "%"],
          ["请求偏移", ((stream?.phase_shift_us ?? 0) / 1000).toFixed(2) + " ms"],
        ] as item}
          <div><dt>{item[0]}</dt><dd>{item[1]}</dd></div>
        {/each}
      </dl>
      <p>最近 {t.samples} 次提交 · 有效相位 {t.phase_samples} 次。正相位表示双眼在唤醒后到达。预计显示时间由 OpenXR 提供。</p>
    {:else}
      <p>等待实验版头显回传统计。旧客户端仅使用兼容路径，无法测试新传输和头显功能。</p>
    {/if}
    {#if bench}
      <div class="test">
        <div>
          <strong>{bench.running ? bench.stage + " · " + bench.remaining_s + " 秒 · " + bench.samples + " 个样本" : "自动对照 · A B B A"}</strong>
          <p>预热 15 秒，基线和当前方案各测两段，每段 30 秒。结束后恢复当前方案。</p>
          {#if bench.report}<p class="path">报告 · {bench.report}</p>{/if}
          {#if bench.error}<p role="alert">{bench.error}</p>{/if}
        </div>
        <button type="button" disabled={busy || (!bench.running && (!total || !t || core.phase !== "streaming"))}
          onclick={() => run("benchmark", { start: !bench.running })}>{bench.running ? "停止对照" : "开始对照"}</button>
      </div>
    {/if}
    <fieldset disabled={busy || bench?.running}>
      <div class="options">
        {#each features as [bit, name, info]}
          <label class="toggle">
            <input type="checkbox" checked={!!(settings.flags & bit)}
              onchange={() => update({flags: settings.flags ^ bit})}/>
            <span>{name}<em>{info}</em></span>
          </label>
        {/each}
      </div>
      <div class="options">
        <label>眼动中心滞回
          <select value={settings.gaze_steps} onchange={e => update({gaze_steps: +e.currentTarget.value})}>
            <option value={0}>关闭</option><option value={1}>0.25 格</option><option value={2}>0.5 格</option>
          </select>
        </label>
        <label>目标相位
          <select value={settings.phase_target_us} disabled={!(settings.flags & 4)}
            onchange={e => update({phase_target_us: +e.currentTarget.value})}>
            {#each [-2000,-1500,-1000,-500,0,500,1000,1500,2000] as value}
              <option {value}>{value / 1000} ms</option>
            {/each}
          </select>
        </label>
        <label>码率控制
          <select value={settings.abr} onchange={e => update({abr: +e.currentTarget.value})}>
            <option value={0}>固定</option><option value={1}>自适应</option><option value={2}>低延迟优先</option>
          </select>
        </label>
        <label>视频传输
          <select value={settings.flags & 48} onchange={e => update({flags: (settings.flags & ~48) | +e.currentTarget.value})}>
            <option value={0}>TCP 整帧</option><option value={16}>TCP 双眼流水线</option><option value={32}>UDP 实验</option>
          </select>
        </label>
      </div>
      {#if settings.flags & 32}<p>UDP 状态 · {udpNames[stream?.udp_state ?? "off"] ?? "未知"}</p>{/if}
      <div class="bottom">
        <p>仅本次核心进程有效。自适应模式以画面设置中的码率为上限。</p>
        <button type="button" onclick={() => update(baseline)}><RotateCcw size={14}/>恢复基线</button>
      </div>
    </fieldset>
    {#if error}<p role="alert">{error}</p>{/if}
  {/if}
</details>

<style>
  .lab {margin-bottom: var(--card-gap)}
  summary {display:flex; align-items:center; gap:10px; min-height:48px; cursor:pointer; font-weight:600}
  .test {display:flex; align-items:center; justify-content:space-between; gap:14px; margin-top:14px}
  .test button:enabled {background:var(--blue); color:white}
  .test button:disabled {opacity:.6}
  .path {overflow-wrap:anywhere; user-select:text}
  b, button {color:var(--blue)}
  summary span, em, dt {font-size:12px; font-style:normal; color:var(--secondary); font-weight:400}
  small {background:#eaf1ff; color:#2154bf; padding:3px 9px; border-radius:9px}
  b {margin-left:auto; font-size:18px}
  dl, .options {display:grid; grid-template-columns: repeat(auto-fit,minmax(168px,1fr)); gap:14px}
  dl {padding:16px; margin:0; background:#f4f7fd; border-radius:10px}
  dd {font-variant-numeric:tabular-nums; font-size:16px; font-weight:600; margin:4px 0 0}
  fieldset {border:none; padding:0; min-width:0; margin:0}
  .options {border-top:1px solid var(--border); padding-top:16px; margin:16px 0}
  .toggle, .bottom {display:flex; gap:9px; align-items:center}
  .toggle {cursor:pointer}
  .toggle input {width:17px; height:17px; accent-color:var(--blue); margin:0; flex-shrink:0}
  em {display:block; margin-top:3px}
  select {display:block; width:100%; margin-top:6px; background:white; border:1px solid #ced6e5; border-radius:7px; padding:7px}
  .bottom {justify-content:space-between; padding-bottom:16px}
  button {white-space:nowrap; padding:7px 10px; background:#edf3ff; border-radius:8px}
  .lab p[role=alert] {color:#b12630; margin-bottom:12px}
</style>
