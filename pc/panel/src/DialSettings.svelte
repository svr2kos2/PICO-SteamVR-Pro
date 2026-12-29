<script lang="ts">
  import { CircleAlert, CircleGauge, Square, SquareCheck } from "@lucide/svelte";
  import {
    captureOptions, captureStatus, missingSession, type Capture, type Dial, type DialChange, type HeadsetInput, type HeadsetSetup, type Passthrough,
  } from "./model";

  let { dial, capture, passthrough, setup, input, streaming, busy, edit, error, showSection }: {
    dial: Dial;
    capture: Capture;
    passthrough: Passthrough | undefined;
    setup: HeadsetSetup | undefined;
    input: HeadsetInput | null | undefined;
    streaming: boolean;
    busy: boolean;
    edit: (change: DialChange) => Promise<boolean>;
    error: string;
    showSection: (section: "passthrough") => void;
  } = $props();

  const authorized = $derived(streaming && input?.live && input.authorized);
  const active = $derived(authorized && input?.bound && input.focused && !input.paused);
  const rotationEnabled = $derived(!!(capture.settings & 16));
  const pressEnabled = $derived(!!(capture.settings & 2));
  const usesPassthrough = $derived((rotationEnabled && dial.rotation === "passthrough") ||
    (pressEnabled && dial.press === "passthrough_toggle"));
  const controls = $derived(active && input ? captureOptions
    .filter(({ bit }) => bit === 16 ? input.rotating : input.intercept & bit)
    .map(({ name }) => name.replace("拦截", "")) : []);
  const report = $derived(streaming && input?.live && input.extended ? input : null);
  const needsGrant = $derived(report && !(report.accessibility ?? report.authorized));

  function select(field: "rotation" | "press", element: HTMLSelectElement) {
    const value = element.value;
    element.value = dial[field];
    if (value !== dial[field]) {
      void edit({ command: "set_dial", args: { settings: { ...dial, enabled: true, [field]: value } } });
    }
  }

  function control(action: number) {
    void edit({ command: "headset_control", args: { action } });
  }
</script>

<section class="settings-card dial" aria-labelledby="dial-label">
  <span class="tile"><CircleGauge size={23}/></span>
  <div>
    <h3 id="dial-label">头显按键</h3>
    <div class="mapping">
      <label>旋转
        <select value={rotationEnabled ? dial.rotation : ""} disabled={busy || !rotationEnabled}
          aria-describedby={rotationEnabled ? undefined : "dial-control-16"}
          onchange={e => select("rotation", e.currentTarget)}>
          {#if !rotationEnabled}<option value="">开启下方旋钮控制</option>{/if}
          <option value="passthrough">透视强度</option>
          <option value="volume">串流音量</option>
          <option value="brightness">串流亮度</option>
        </select>
      </label>
      <label>短按
        <select value={pressEnabled ? dial.press : ""} disabled={busy || !pressEnabled}
          aria-describedby={pressEnabled ? undefined : "dial-control-2"}
          onchange={e => select("press", e.currentTarget)}>
          {#if !pressEnabled}<option value="">开启下方旋钮控制</option>{/if}
          <option value="off">不分配</option>
          <option value="passthrough_toggle">切换透视</option>
        </select>
      </label>
    </div>
    {#if rotationEnabled}
      <p>正对旋钮，{dial.rotation === "passthrough" ? "逆时针增大透视强度。" :
        dial.rotation === "volume" ? "顺时针调高串流音量。" : "顺时针调高串流亮度。"}</p>
    {/if}
    {#if usesPassthrough && passthrough && !passthrough.enabled}
      <p class="warning">透视功能已关闭。
        <button id="dial-environment-link" class="link" onclick={() => showSection("passthrough")}>前往「环境 → 透视」</button>
      </p>
    {/if}

    <div class="capture">
      <div class="row">
        <strong>头显接管</strong>
        <span class={["badge", { online: controls.length > 0 || (active && input?.navigation) }]} role="status">
          <i class="dot"></i>{captureStatus(input, streaming)}
        </span>
        {#if input?.live}
          <button class="link" disabled={busy || (input.paused && (input.pending || !input.authorized))}
            onclick={() => control(input?.paused ? 33 : 32)}>
            {input.paused ? "恢复接管" : "暂停本次接管"}
          </button>
        {/if}
      </div>
      <div class="options" role="group" aria-label="保存在电脑的接管设置">
        {#each captureOptions as option (option.bit)}
          {const checked = $derived(!!(capture.settings & option.bit))}
          <button id={"dial-control-" + option.bit} role="checkbox" aria-checked={checked} disabled={busy}
            onclick={() => control(capture.settings ^ option.bit)}>
            {#if checked}<SquareCheck size={16}/>{:else}<Square size={16}/>{/if}
            {option.name}
          </button>
        {/each}
      </div>
      <p>接管设置保存在电脑，连接后自动同步。AI 键和音量键仅拦截，不触发电脑操作。</p>
      {#if input?.live}
        {#if input.pending}
          <p role="status">正在同步到头显…</p>
        {:else if input.failed}
          <p role="alert">头显尚未确认接管操作，请检查连接和无障碍服务后重试。</p>
        {/if}
        {#if input.paused}
          <p>旋钮和按键暂由系统控制。点「恢复接管」后使用已保存的设置。</p>
        {:else if controls.length}
          <p class="counts">正在接管{controls.join("、")}。已收到旋转 {input.events} 次、旋钮按下 {input.presses} 次。</p>
        {/if}
      {/if}
      {#if pressEnabled || capture.home}<p>长按旋钮 3 秒可暂停本次接管。</p>{/if}

      {#if streaming && input?.live}
        {#if !input.extended}
          <p class="warning" role="status">请更新头显应用并重新连接。</p>
        {:else}
          {#if input.accessibility === true && input.service_bound === false}
            <p role="status">无障碍服务已授权，正在等待服务绑定。</p>
          {/if}
          {#if needsGrant || input.power_allowlisted === false}
            {#if !setup || missingSession(setup)}
              <p class="warning" role="status">本次连接无法匹配头显，请重新连接串流后再通过 ADB {needsGrant ? "开启无障碍服务" : "加入电池优化白名单"}。</p>
            {:else}
              <div class="adb-bar">
                <p class="warning" id="dial-setup-note">
                  {#if needsGrant}接管按键和主菜单需在头显安装「PSVRP 头显输入」并开启无障碍服务。{/if}
                  {#if input.power_allowlisted !== true}
                    {needsGrant ? "开启时仅将输入组件" : "将「PSVRP 头显输入」"}加入电池优化白名单，可减少休眠后接管失效的情况，但可能增加待机耗电。
                  {/if}
                </p>
                <button id="dial-enable-accessibility" class="primary" aria-describedby="dial-setup-note"
                  disabled={busy || setup.busy || !setup.can_configure}
                  onclick={() => void edit({ command: "configure_headset" })}>
                  {#if needsGrant}{setup.busy ? "正在开启…" : "通过 ADB 开启"}
                  {:else}{setup.busy ? "正在加入…" : "通过 ADB 加入白名单"}{/if}
                </button>
              </div>
            {/if}
          {/if}
          {#if input.power_allowlisted === true}
            <p role="status">「PSVRP 头显输入」已加入电池优化白名单。</p>
          {/if}
          {#if setup?.message && (needsGrant || input.power_allowlisted !== true)}
            <p role="status">{setup.message}</p>
          {/if}
          {#if setup?.error}<div class="notice" role="alert"><CircleAlert size={17}/>{setup.error}</div>{/if}
        {/if}
      {/if}
    </div>

    <div class="option home-setting">
      <div>
        <h4 id="home-capture">接管返回主菜单</h4>
        <p id="home-note">屏蔽按下旋钮时的返回主菜单弹窗，以及看向手掌时出现的主菜单图标。长按旋钮 3 秒可暂停本次接管。</p>
        <p role="status">
          {#if !report}设置保存在电脑，连接后自动同步到头显。
          {:else if report.paused}本次接管已暂停。点击上方「恢复接管」可恢复。
          {:else if report.navigation}正在屏蔽返回主菜单。
          {:else if capture.home && !report.authorized}设置已保存，等待开启无障碍服务。
          {:else if capture.home}设置已保存，等待头显接管。
          {:else}设置保存在电脑，与旋钮和按键映射独立。
          {/if}
        </p>
      </div>
      <button class="switch" role="switch" aria-labelledby="home-capture" aria-describedby="home-note"
        aria-checked={capture.home} disabled={busy}
        onclick={() => void edit({ command: "set_home_capture", args: { enabled: !capture.home } })}></button>
    </div>

    {#if error}<div class="notice" role="alert"><CircleAlert size={17}/>{error}</div>{/if}
  </div>
</section>

<style>
  .dial { display: flex; gap: 16px; padding: 16px clamp(18px, 2.6vw, 30px) }
  .dial > div { flex: 1; min-width: 0 }
  p.warning { color: #965208 }
  .mapping { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(205px, 100%), 1fr)); gap: 10px 20px; margin-top: 12px }
  label { display: flex; align-items: center; gap: 12px }
  select { flex: 1; min-width: 0; padding: 7px 9px; border: 1px solid #c9d2e2; border-radius: 9px; background: white }
  .capture { margin-top: 13px; padding-top: 12px; border-top: 1px solid var(--border) }
  .row { flex-wrap: wrap; row-gap: 6px }
  .link { margin-left: auto; padding: 2px 0; font-size: 13px }
  .options { display: flex; align-items: center; flex-wrap: wrap; gap: 6px 18px; margin: 9px 0 }
  .options button { font-size: 13px; font-weight: 500; gap: 6px; padding: 4px 0 }
  .options button[aria-checked=true] { color: var(--blue) }
  .options button:disabled, .link:disabled, select:disabled, .primary:disabled { opacity: .58 }
  .adb-bar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; margin-top: 10px; padding: 10px 14px; border-radius: 9px; background: #fff7e5 }
  .adb-bar p { margin: 0; flex: 1; min-width: 180px }
  .adb-bar .primary { flex-shrink: 0; padding: 7px 13px; border-radius: 9px }
  .home-setting { margin-top: 13px; padding: 12px 0 0; border-top: 1px solid var(--border) }
  .home-setting h4 { margin: 0; font-size: 14px }
  .counts { font-variant-numeric: tabular-nums }
  .notice { margin: 12px 0 0 }
  p[role=alert] { color: #ae3e29 }
  @media (max-width: 720px) { .tile { display: none } }
  @media (max-height: 700px) { .dial { padding-block: 12px } }
</style>
