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
          (headset.armAlert ? "\n" + headset.armAlert : "")}/>
      </div>
      {#if headset.armError}
        <p class="warning" role="alert" id="arms-requirements"><Diagnostic raw={headset.armError} action={msg("arm_passthrough_sync_failed")}/></p>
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
        <h3 id="overlay-title">{msg("exclude_overlay")}</h3>
        <Help label={msg("exclude_overlay")} text={msg("keep_steamvr_overlays_and_menus_visible_in")}/>
      </div>
      {#if settings.enabled && settings.protect_overlay && headset.extensionUnsupported && headset.supported !== false}
        <p class="warning" role="status">{msg("overlay_unsupported")}</p>
      {/if}
    </div>
    <button class="switch" role="switch" aria-labelledby="overlay-title"
      aria-checked={settings.protect_overlay} disabled={busy} onclick={() => toggle("protect_overlay")}></button>
  </div>
  <div class="option sub">
    <div class="title-line">
      <h3 id="vrchat-osc-title">{msg("passthrough_vrchat")}</h3>
      <Help label={msg("passthrough_vrchat")} text={msg("passthrough_vrchat_help")}/>
    </div>
    <button class="switch" role="switch" aria-labelledby="vrchat-osc-title"
      aria-checked={settings.vrchat_osc} disabled={busy} onclick={() => toggle("vrchat_osc")}></button>
  </div>
  <div class="option">
    <span class="tile"><ScanLine size={18}/></span>
    <div>
      <div class="title-line">
        <h2 id="projection-title">{msg("pass_projection")}</h2>
        <Help label={msg("pass_projection")} text={msg("align_virtual_imagery_with_passthrough")}/>
      </div>
      <p id="projection-status" role="status" class={{ warning: projection.warning }}>{projection.text}</p>
    </div>
    <button class="switch" role="switch" aria-labelledby="projection-title" aria-describedby="projection-status"
      aria-checked={settings.projection_correction} disabled={busy} onclick={() => toggle("projection_correction")}></button>
  </div>
  {#if error}<div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={error} action={msg("retry_headset")}/></div>{/if}
</section>

<style>
  section { scroll-margin-top: 16px }
  .option + .option { border-top: 1px solid var(--divider) }
  .sub { margin-left: 44px; padding-block: 12px }
  .sub h3 { font-size: 14px }
  p.warning { color: var(--warning); overflow-wrap: anywhere }
</style>
