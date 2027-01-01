<script lang="ts">
  import Help from "./Help.svelte";
  import { CircleAlert, Eye, ScanLine } from "@lucide/svelte";
  import type { HeadsetChange, Passthrough, headsetReport, projectionStatus } from "./model";

  let { settings, headset, projection, streaming, busy, error, edit }: {
    settings: Passthrough;
    headset: ReturnType<typeof headsetReport>;
    projection: ReturnType<typeof projectionStatus>;
    streaming: boolean;
    busy: boolean;
    error: string;
    edit: (change: HeadsetChange) => Promise<void>;
  } = $props();

  const armNote = $derived(headset.armError || headset.armHint || headset.armStatus);

  function toggle(key: keyof Passthrough) {
    void edit({ command: "set_passthrough", args: { ...settings, [key]: !settings[key] } });
  }
</script>

<section class="settings-card" id="passthrough-settings" aria-labelledby="passthrough-title">
  <div class="option">
    <span class="tile"><Eye size={18}/></span>
    <div>
      <div class="title-line">
        <h2 id="passthrough-title" tabindex="-1">透视</h2>
        <Help label="透视" text="开启后可用旋钮或手势调节透视强度。打开开关不会立即显示实景。"/>
      </div>
      <p id="passthrough-note" role="status" class={{ warning: settings.enabled && headset.supported === false }}>
        {#if settings.enabled && headset.supported === false}当前头显应用不支持透视
        {:else if streaming && (settings.enabled || headset.active || headset.report?.arm_active)}
          {#if headset.report?.arm_active}手臂透视已生效
          {:else if headset.active === true}正在显示实景
          {:else if headset.active === false}当前为全虚拟画面
          {:else if headset.legacy}头显应用不回报画面状态
          {:else}等待头显回报画面状态{/if}
        {:else}用旋钮或手势调节强度{/if}
      </p>
    </div>
    <button class="switch" role="switch" aria-labelledby="passthrough-title" aria-describedby="passthrough-note"
      aria-checked={settings.enabled} disabled={busy} onclick={() => toggle("enabled")}></button>
  </div>
  <div class="option sub">
    <div>
      <div class="title-line">
        <h3 id="arms-title">手臂透视</h3>
        <Help label="手臂透视" text={"开启时通过 ADB 按需设置两个头显标志\n" +
          "debug.pxr.seg.mask.canopenbyapp=0\n" +
          "debug.pxr.seg.mask.enable=1\n" +
          "单独关闭时只将 enable 设为 0。关闭透视总开关或结束串流后恢复原值。" +
          (headset.armAlert ? "\n" + headset.armAlert : "")}/>
      </div>
      {#if headset.armError}
        <p class="warning" role="alert" id="arms-requirements">{headset.armError}</p>
      {:else if armNote}
        <p class={{ warning: !!headset.armAlert }} role="status" id="arms-requirements" data-tooltip={headset.armAlert ?? undefined}>{armNote}</p>
      {/if}
    </div>
    <button class="switch" role="switch" aria-labelledby="arms-title"
      aria-describedby={armNote ? "arms-requirements" : undefined}
      aria-checked={settings.arms} disabled={busy} onclick={() => toggle("arms")}></button>
  </div>
  <div class="option sub">
    <div>
      <div class="title-line">
        <h3 id="overlay-title">不透视 Overlay</h3>
        <Help label="浮窗保护" text="全景透视时，SteamVR 单独合成的浮窗和菜单保持原有可见度。游戏画面内的界面仍会随背景淡出。"/>
      </div>
      {#if settings.enabled && settings.protect_overlay && headset.extensionUnsupported && headset.supported !== false}
        <p class="warning" role="status">当前头显应用不支持浮窗保护</p>
      {/if}
    </div>
    <button class="switch" role="switch" aria-labelledby="overlay-title"
      aria-checked={settings.protect_overlay} disabled={busy} onclick={() => toggle("protect_overlay")}></button>
  </div>
  <div class="option">
    <span class="tile"><ScanLine size={18}/></span>
    <div>
      <div class="title-line">
        <h2 id="projection-title">标定投影</h2>
        <Help label="标定投影" text="开启后，虚拟画面将与透视画面对齐。"/>
      </div>
      <p id="projection-status" role="status" class={{ warning: projection.warning }}>{projection.text}</p>
    </div>
    <button class="switch" role="switch" aria-labelledby="projection-title" aria-describedby="projection-status"
      aria-checked={settings.projection_correction} disabled={busy} onclick={() => toggle("projection_correction")}></button>
  </div>
  {#if error}<div class="notice" role="alert"><CircleAlert size={17}/>{error}</div>{/if}
</section>

<style>
  section { scroll-margin-top: 16px }
  .option + .option { border-top: 1px solid #e8ecf4 }
  .sub { margin-left: 44px; padding-block: 12px }
  .sub h3 { font-size: 14px }
  p.warning { color: #965208; overflow-wrap: anywhere }
</style>
