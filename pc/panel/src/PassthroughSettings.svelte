<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { msg } from "./i18n.ts";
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

  const mode = $derived(headset.report && headset.supported !== false &&
    (settings.enabled || headset.active || headset.report.arm_active)
    ? headset.report.arm_active ? 1 : headset.active ? 2 : 0 : null);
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
        <h2 id="passthrough-title" tabindex="-1">{msg("passthrough")}</h2>
        <Help label={msg("passthrough")} text={msg("use_dial_or_gestures_to_raise_passthrough")}/>
      </div>
      {#if mode !== null}
        <div id="passthrough-note" role="status" class="modes">
          {#each [msg("vr_only"), msg("arms_only"), msg("panorama")] as label, i}
            {const unavailable = $derived(i === 1 && mode !== 1 && (!headset.report?.arm_supported || headset.report.arm_unavailable || !settings.arms))}
            <span class={{ unavailable, current: i === mode }} aria-current={i === mode ? "true" : undefined}>
              {i === mode ? [msg("currently_vr_only"), msg("arm_passthrough_active"), msg("showing_surroundings")][i] : label}
              {#if unavailable} · {settings.arms ? msg("unavailable") : msg("off")}{/if}
            </span>
          {/each}
        </div>
      {:else}
      <p id="passthrough-note" role="status" class={{ warning: settings.enabled && headset.supported === false }}>
        {#if settings.enabled && headset.supported === false}{msg("headset_app_lacks_passthrough")}
        {:else if streaming && (settings.enabled || headset.active || headset.report?.arm_active)}
          {#if headset.report?.arm_active}{msg("arm_passthrough_active")}
          {:else if headset.active === true}{msg("showing_surroundings")}
          {:else if headset.active === false}{msg("currently_vr_only")}
          {:else if headset.legacy}{msg("display_status_unsupported")}
          {:else}{msg("waiting_for_display_status")}{/if}
        {:else}{msg("adjust_with_dial_or_gestures")}{/if}
      </p>
      {/if}
    </div>
    <button class="switch" role="switch" aria-labelledby="passthrough-title" aria-describedby="passthrough-note"
      aria-checked={settings.enabled} disabled={busy} onclick={() => toggle("enabled")}></button>
  </div>
  <div class="option sub">
    <div>
      <div class="title-line">
        <h3 id="arms-title">{msg("arm_passthrough")}</h3>
        <Help label={msg("arm_passthrough")} text={msg("sets_two_flags_via_adb_as_needed") +
          "debug.pxr.seg.mask.canopenbyapp=0\n" +
          "debug.pxr.seg.mask.enable=1\n" +
          msg("turning_this_off_sets_enable_to_0") +
          (headset.armAlert ? "\n" + (headset.armError ? msg("arm_passthrough_sync_failed") : headset.armAlert) : "")}/>
      </div>
      {#if headset.armError}
        <p class="warning" role="alert" id="arms-requirements"><Diagnostic raw={headset.armError} action={msg("arm_passthrough_sync_failed")}/></p>
      {:else if armNote}
        <p class={{ warning: !!headset.armAlert }} role="status" id="arms-requirements" title={headset.armAlert ?? undefined}>{armNote}</p>
      {/if}
    </div>
    <button class="switch" role="switch" aria-labelledby="arms-title"
      aria-describedby={armNote ? "arms-requirements" : undefined}
      aria-checked={settings.arms} disabled={busy} onclick={() => toggle("arms")}></button>
  </div>
  <div class="option sub">
    <div>
      <div class="title-line">
        <h3 id="overlay-title">{msg("opaque_overlays")}</h3>
        <Help label={msg("overlay_protection")} text={msg("keep_steamvr_overlays_and_menus_visible_in")}/>
      </div>
      {#if settings.enabled && settings.protect_overlay && headset.extensionUnsupported && headset.supported !== false}
        <p class="warning" role="status">{msg("overlay_protection_unsupported")}</p>
      {/if}
    </div>
    <button class="switch" role="switch" aria-labelledby="overlay-title"
      aria-checked={settings.protect_overlay} disabled={busy} onclick={() => toggle("protect_overlay")}></button>
  </div>
  <div class="option">
    <span class="tile"><ScanLine size={18}/></span>
    <div>
      <div class="title-line">
        <h2 id="projection-title">{msg("calibrated_projection")}</h2>
        <Help label={msg("calibrated_projection")} text={msg("align_virtual_imagery_with_passthrough")}/>
      </div>
      <p id="projection-status" role="status" class={{ warning: projection.warning }}>{projection.text}</p>
    </div>
    <button class="switch" role="switch" aria-labelledby="projection-title" aria-describedby="projection-status"
      aria-checked={settings.projection_correction} disabled={busy} onclick={() => toggle("projection_correction")}></button>
  </div>
  {#if error}<div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={error} action={msg("headset_settings_unconfirmed_refresh")}/></div>{/if}
</section>

<style>
  section { scroll-margin-top: 16px }
  .option + .option { border-top: 1px solid #e8ecf4 }
  .sub { margin-left: 44px; padding-block: 12px }
  .sub h3 { font-size: 14px }
  p.warning { color: #965208; overflow-wrap: anywhere }
  .modes { display: flex; flex-wrap: wrap; margin-top: 8px; gap: 3px; font-size: 13px }
  .modes span { padding: 5px 9px; border-radius: 6px; background: #edf3f5; color: #455864 }
  .modes .current { background: #07675f; color: white; font-weight: 600 }
  .modes .unavailable { background: transparent; color: #925114 }
</style>
