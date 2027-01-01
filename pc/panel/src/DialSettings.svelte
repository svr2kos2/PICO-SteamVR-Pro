<script lang="ts">
  import { CircleAlert, CircleGauge, Square, SquareCheck } from "@lucide/svelte";
  import Help from "./Help.svelte";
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

  const active = $derived(streaming && input?.live && input.authorized && input.bound && input.focused &&
    !input.paused && (input.rotating || !!input.intercept || input.navigation));
  const rotationEnabled = $derived(!!(capture.settings & 16));
  const rotationHelp = $derived(dial.rotation === "passthrough" ? "逆时针增大透视强度。" :
    dial.rotation === "volume" ? "顺时针调高串流音量。" : "顺时针调高串流亮度。");
  const pressEnabled = $derived(!!(capture.settings & 2));
  const usesPassthrough = $derived((rotationEnabled && dial.rotation === "passthrough") ||
    (pressEnabled && dial.press === "passthrough_toggle"));
  const report = $derived(streaming && input?.live && input.extended ? input : null);
  const needsGrant = $derived(report && !(report.accessibility ?? report.authorized));
  const rebinding = $derived(setup?.rebind && setup.busy);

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
  <div class="card-title">
    <span class="tile"><CircleGauge size={18}/></span>
    <h2 id="dial-label">头显按键</h2>
    <Help label="头显按键" text={"在「头显接管」中勾选旋转控制或拦截旋钮按下，可分别设置旋转和短按。设置保存在电脑，连接后自动同步。" +
      (rotationEnabled ? "正对旋钮，" + rotationHelp : "")}/>
  </div>
  <div>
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
    {#if usesPassthrough && passthrough && !passthrough.enabled}
      <p class="warning">透视已关闭
        <button id="dial-environment-link" class="link" onclick={() => showSection("passthrough")}>前往「环境 → 透视」</button>
      </p>
    {/if}

    <div class="capture">
      <div class="row">
        <div class="title-line">
          <strong>头显接管</strong>
          <Help label="头显接管" text="前台串流时，概览显示四个头显按键的按下状态。未勾选拦截的按键仍由系统处理。已接管的 AI 键、音量键和旋钮可供 SteamVR 应用绑定。暂停后停止监听，恢复时沿用已保存的设置。"/>
        </div>
        <span class={["badge", { online: active }]} role="status">
          <i class="dot"></i>{captureStatus(input, streaming)}
        </span>
        {#if input?.live && input.paused}
          <button class="link" disabled={busy || input.pending || !input.authorized}
            onclick={() => control(33)}>恢复接管</button>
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
      {#if input?.live}
        {#if input.pending}
          <p role="status">正在同步到头显…</p>
        {:else if input.failed}
          <p role="alert">头显尚未确认接管操作，请检查无障碍服务</p>
        {/if}
      {/if}
      {#if (pressEnabled || capture.home) && !input?.paused}<p>长按旋钮 3 秒可暂停接管</p>{/if}

      {#if streaming && input?.live}
        {#if !input.extended}
          <p class="warning" role="status">请更新头显应用并重新连接。</p>
        {:else}
          {#if input.accessibility === true && input.service_bound === false}
            <p role="status">无障碍服务已授权，正在等待服务绑定。</p>
            {#if input.allow_input && input.authorized && !input.bound && !rebinding}
              <div class="adb-bar">
                <p id="dial-rebind-note">请让串流回到前台或从头显重新连接。若仍未绑定，可连接同一台头显的 ADB，短暂关闭再开启已停止的「PSVRP 头显输入」。</p>
                {#if setup?.rebind !== undefined && !missingSession(setup)}
                  <button class="secondary" aria-describedby="dial-rebind-note" disabled={busy || setup.busy || !setup.can_configure}
                    onclick={() => void edit({ command: "rebind_headset" })}>通过 ADB 重新绑定</button>
                {/if}
              </div>
            {/if}
          {/if}
          {#if !rebinding && (needsGrant || input.power_allowlisted === false)}
            {#if !setup || missingSession(setup)}
              <p class="warning" role="status">无法匹配头显，重新连接串流后再通过 ADB {needsGrant ? "开启无障碍服务" : "加入电池优化白名单"}。</p>
            {:else}
              <div class="adb-bar">
                <p class="warning" id="dial-setup-note">
                  {#if needsGrant}需安装「PSVRP 头显输入」并开启无障碍服务。{/if}
                  {#if input.power_allowlisted !== true}
                    {needsGrant ? "开启时仅将输入组件" : "将「PSVRP 头显输入」"}加入电池优化白名单，可能增加待机耗电。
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
          {#if setup?.message && (setup.rebind || needsGrant || input.power_allowlisted !== true)}
            <p role="status">{setup.message}</p>
          {/if}
          {#if setup?.error}<div class="notice" role="alert"><CircleAlert size={17}/>{setup.error}</div>{/if}
        {/if}
      {/if}
    </div>

    <div class="option home-setting">
      <div>
        <div class="title-line">
          <h3 id="home-capture">接管返回主菜单</h3>
          <Help label="接管返回主菜单" text="独立于旋钮和按键映射。开启后屏蔽按下旋钮时的返回主菜单弹窗和掌心主菜单图标。长按旋钮 3 秒可暂停本次接管。"/>
        </div>
        <p id="home-note" role="status">
          {#if !report}连接后自动同步
          {:else if report.paused}已交还系统
          {:else if report.navigation}正在屏蔽返回主菜单。
          {:else if capture.home && !report.authorized}等待无障碍服务
          {:else if capture.home}等待头显接管
          {:else}由系统控制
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
  .dial { padding-block: 15px }
  h2 { font-size: 16px }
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
  .home-setting h3 { font-size: 14px }
  .home-setting > div { display: flex; align-items: center; flex-wrap: wrap; gap: 5px 16px }
  .home-setting #home-note { margin: 0 }
  .notice { margin: 12px 0 0 }
  p[role=alert] { color: #ae3e29 }
  @media (max-height: 700px) { .dial { padding-block: 12px } }
</style>
