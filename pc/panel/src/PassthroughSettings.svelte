<script lang="ts">
  import { CircleAlert, Eye } from "@lucide/svelte";
  import type { HeadsetChange, Passthrough, headsetReport } from "./model";

  let { settings, headset, streaming, busy, error, edit }: {
    settings: Passthrough;
    headset: ReturnType<typeof headsetReport>;
    streaming: boolean;
    busy: boolean;
    error: string;
    edit: (change: HeadsetChange) => Promise<void>;
  } = $props();

  const armNote = $derived(headset.armError || headset.armAlert || headset.armStatus);

  function toggle(key: keyof Passthrough) {
    void edit({ command: "set_passthrough", args: { ...settings, [key]: !settings[key] } });
  }
</script>

<section class="settings-card" id="passthrough-settings" aria-labelledby="passthrough-title">
  <div class="option">
    <span class="tile"><Eye size={23}/></span>
    <div>
      <h3 id="passthrough-title" tabindex="-1">透视</h3>
      <p id="passthrough-note">开启后可用旋钮或手势调节透视。打开此开关不会立即显示实景。</p>
      {#if settings.enabled && headset.supported === false}
        <p class="warning" role="status">当前头显应用不支持透视，请更新后重新连接。</p>
      {:else if streaming && (settings.enabled || headset.active || headset.report?.arm_active)}
        <p role="status">
          {#if headset.report?.arm_active}手臂透视已生效。
          {:else if headset.active === true}头显正在显示实景。
          {:else if headset.active === false}头显当前显示全虚拟画面。
          {:else if headset.legacy}当前头显应用不回报画面状态。
          {:else}等待头显回报画面状态。{/if}
        </p>
      {/if}
    </div>
    <button class="switch" role="switch" aria-labelledby="passthrough-title" aria-describedby="passthrough-note"
      aria-checked={settings.enabled} disabled={busy} onclick={() => toggle("enabled")}></button>
  </div>
  <div class="option sub">
    <div>
      <h3 id="arms-title">手臂透视</h3>
      <p id="arms-note">从关闭位置逆时针旋转，前 5% 保持全虚拟画面，接下来 10% 只显示真实手臂，继续旋转会保留手臂并逐渐显示周围实景。断开连接或关闭透视总开关后，自动恢复头显的临时设置。</p>
      {#if headset.armError}
        <div class="notice" role="alert" id="arms-requirements"><CircleAlert size={17}/>{headset.armError}</div>
      {:else if armNote}
        <p class={{ warning: !!headset.armAlert }} role="status" id="arms-requirements">{armNote}</p>
      {/if}
    </div>
    <button class="switch" role="switch" aria-labelledby="arms-title"
      aria-describedby={armNote ? "arms-note arms-requirements" : "arms-note"}
      aria-checked={settings.arms} disabled={busy} onclick={() => toggle("arms")}></button>
  </div>
  <div class="option sub">
    <div>
      <h3 id="overlay-title">不透视 Overlay</h3>
      <p id="overlay-note">全景透视时，SteamVR 单独合成的浮窗和菜单保持原有可见度。游戏画面内的界面仍会随背景淡出。</p>
      {#if settings.enabled && settings.protect_overlay && headset.extensionUnsupported && headset.supported !== false}
        <p class="warning" role="status">当前头显应用不支持浮窗保护，请更新后重新连接。</p>
      {/if}
    </div>
    <button class="switch" role="switch" aria-labelledby="overlay-title" aria-describedby="overlay-note"
      aria-checked={settings.protect_overlay} disabled={busy} onclick={() => toggle("protect_overlay")}></button>
  </div>
  {#if error}<div class="notice" role="alert"><CircleAlert size={17}/>{error}</div>{/if}
</section>

<style>
  section { scroll-margin-top: 16px }
  .option { padding: 17px 0 }
  .sub { margin-left: 62px; border-top: 1px solid var(--border) }
  .sub h3 { font-size: 14px }
  p.warning { color: #965208 }
  @media (max-width: 720px) {
    .tile { display: none }
    .sub { margin-left: 0 }
  }
</style>
