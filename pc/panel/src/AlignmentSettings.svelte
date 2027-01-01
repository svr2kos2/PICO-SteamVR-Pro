<script lang="ts">
  import Diagnostic from "./Diagnostic.svelte";
  import { locale, msg } from "./i18n.ts";
  import { Axis3d, CircleAlert, LoaderCircle, LocateFixed, MapPin, MapPinCheck, Pencil, Plus, Trash2, View } from "@lucide/svelte";
  import { alignmentPhase, alignmentPhases, transformSources, type Alignment, type AlignmentChange, type AnchorDetails, type SpatialAnchor } from "./model";
  import AnchorDialog from "./AnchorDialog.svelte";
  import AnchorDetailsDialog from "./AnchorDetailsDialog.svelte";
  import Help from "./Help.svelte";
  import ManualCalibration from "./ManualCalibration.svelte";
  import PoseRow from "./PoseRow.svelte";
  import StationTable from "./StationTable.svelte";

  let { alignment, session, steamVrRunning, privateMode, busy, error, edit, readDetails }: {
    alignment: Alignment;
    session: string;
    steamVrRunning: boolean;
    privateMode: boolean;
    busy: boolean;
    error: string;
    edit: (change: AlignmentChange) => Promise<boolean>;
    readDetails: (target: string) => Promise<AnchorDetails>;
  } = $props();

  const live = $derived(session === "streaming" && alignment.enabled && !privateMode);
  const syncing = $derived(alignment.phase === "syncing");
  const cached = $derived(alignment.cached);
  const ready = $derived(live && alignment.catalog_ready && !cached);
  const anchors = $derived(cached || ready || (live && syncing) ? alignment.anchors : []);
  const working = $derived(syncing || alignment.can_cancel || ["creating", "applying", "deleting", "previewing"].includes(alignment.phase));
  const phase = $derived(alignmentPhase(alignment));
  const current = $derived(alignment.current);
  const catalogNote = $derived(phase === "active" && !alignment.catalog_ready &&
    alignment.phase !== phase && alignment.phase !== "conflict" ? alignment.message : "");
  const guidance = $derived.by(() => {
    if (!alignment.enabled) return msg("alignment_off_note");
    if (alignment.phase === "conflict") return msg("anchor_conflict_check_room_and_station_positions");
    if (alignment.phase === "blocked" || alignment.phase === "error") return msg("review_alignment");
    if (alignment.phase === "waiting") return alignment.station_status_known && !alignment.valid_stations
      ? msg("turn_on_a_controller_or_tracker_in") : msg("checking_room_and_transform");
    if (alignment.phase === "active" && (alignment.position_error_mm != null || alignment.angle_error_deg != null))
      return msg("check_anchors_and_stations");
    return alignmentPhases[alignment.phase] ?? msg("unknown");
  });
  const external = $derived(alignment.external_active || current?.external);
  const warning = $derived(external || ["blocked", "error", "conflict"].includes(alignment.phase));
  const visible = $derived(anchors.filter(a => a.visible).length);
  const manageable = $derived(ready && !working);
  const manual = $derived(alignment.manual);
  // Initial anchor sync can be waiting for consent. Allow switching off,
  // and let the core reject a concurrent write if one is actually pending.
  const locked = $derived(live && (!!manual || (working && !syncing)));
  const canEditAnchors = $derived(manageable && !manual);
  const canAdd = $derived(canEditAnchors && alignment.can_add);
  const canUpdate = (a: SpatialAnchor) => canEditAnchors && a.visible && a.can_update;
  const canDelete = (a: SpatialAnchor) => canEditAnchors && a.visible && a.can_delete;
  const canPreview = (a: SpatialAnchor) => canEditAnchors && a.visible && a.can_preview;
  const previewNote = $derived(msg("steamvr_stays_open_leave_preview_on_the"));
  const noHeadsetDelete = $derived(canEditAnchors && visible > 0 && !anchors.some(canDelete));
  const activeAnchor = $derived(!cached && current?.source === "anchor" ? anchors.find(a => a.selected) : undefined);
  const anchorGuide = $derived.by(() => {
    const storage = msg("adding_linking_or_updating_saves_the_transform");
    if (cached) return { text: "", help: msg("last_sync_on_this_pc_connect_and") };
    if (!live) return { text: alignment.enabled && !privateMode ? msg("syncs_on_connection") : msg("enable_spatial_alignment_first"), help: storage };
    if (!ready) return { text: catalogNote || (syncing ? "" : msg("waiting_for_anchor_sync")), help: msg("update_the_headset_app_and_reconnect") };
    if (manual) return { text: msg("save_when_finished"), help: storage };
    if (manageable && !canAdd && !alignment.valid_stations) {
      return { text: msg("a_valid_station_pose_is_required"), help: msg("turn_on_a_controller_or_tracker_in") };
    }
    if (!canAdd && !anchors.some(canUpdate)) return { text: !working && !anchors.length ? msg("no_anchors_on_headset") : "", help: storage };
    return { text: msg("use_current_transform"), help: storage };
  });

  let details = $state.raw<{ target: string; request: Promise<AnchorDetails>; compare: boolean } | null>(null);
  const inspected = $derived(anchors.find(a => a.target === details?.target));
  const canCompare = (a: SpatialAnchor) => ready && a.saved && a.visible;
  $effect(() => {
    if (!details) return;
    if (!inspected) details = null;
    // Once disconnected or unlocated, do not revive an old comparison on reconnect.
    else if (details.compare && !canCompare(inspected)) details = { ...details, compare: false };
  });

  let dialog = $state<{
    action: "rename" | "forget" | "update" | "delete";
    anchor: SpatialAnchor;
    source?: NonNullable<Alignment["current"]>["source"];
    activeTarget?: string;
  } | null>(null);

  // Keep a draft over status polls. Never transfer a pending change to another
  // anchor with the same short name, or overwrite a record that has changed.
  $effect(() => {
    if (!dialog) return;
    const { action, anchor } = dialog;
    const item = anchors.find(a => a.target === anchor.target);
    if (!canEditAnchors || !item || item.name !== anchor.name || item.saved !== anchor.saved ||
        (action === "delete" && !canDelete(item)) ||
        (action === "update" && (!canUpdate(item) || dialog.source !== current?.source ||
          dialog.activeTarget !== activeAnchor?.target))) dialog = null;
  });
</script>

<section class="settings-card alignment" aria-labelledby="alignment-label">
  <div class="option">
    <span class="tile"><LocateFixed size={18}/></span>
    <div>
      <div class="title-line">
        <h2 id="alignment-label">{msg("spatial_alignment")}</h2>
        <Help label={msg("spatial_alignment")} text={msg("multi_point_calibration_works_without_anchors_anchors")}/>
        {#if alignment.enabled && !privateMode}
          <span class={["badge", { online: alignment.applied, warning }]} role="status">
            {#if warning}<CircleAlert size={16}/>
            {:else if working && phase !== "active"}<LoaderCircle class="spin" size={16}/>
            {:else}<i class="dot"></i>{/if}
            {alignmentPhases[phase] ?? msg("status_unknown")}
          </span>
        {/if}
        {#if steamVrRunning && !privateMode && alignment.station_source === "openhouse"}
          <span class="tag" data-tooltip={msg("using_a_separate_openhouse_map_calibrate_in")}>OpenHouse</span>
        {/if}
      </div>
      <div id="alignment-note" class={{ warning }} role={warning ? "alert" : "status"}>
        {#if privateMode}
          <p>{msg("private_steamvr_does_not_support_alignment")}</p>
        {:else if !alignment.enabled}
          {#if external}<p>{msg("external_transform_detected_fusion_uses_measured_transform")}</p>{/if}
          {#if alignment.message}<p class="warning"><Diagnostic raw={alignment.message} action={guidance}/></p>{/if}
        {:else}
          {#if external}
            <p class="title-line">{msg("external_transform_paused_auto_alignment_and_calibration")}
              <Help label={msg("external_offset")} text={msg("add_link_or_update_using_measured_values")}/>
            </p>
          {/if}
          {#if locked}
            <p>{msg("switch_when_done")}</p>
          {/if}
          {#if alignment.message && !manual && !catalogNote && (locale() === "zh" || guidance !== alignmentPhases[phase])}
            <p><Diagnostic raw={alignment.message} action={guidance} status={!warning}/></p>
          {/if}
          {#if !cached && (alignment.position_error_mm != null || alignment.angle_error_deg != null)}
            <p class="difference">
              {msg("anchor_deviation")}
              {#if alignment.position_error_mm != null}<b>{alignment.position_error_mm.toFixed(1)} mm</b>{/if}
              {#if alignment.angle_error_deg != null}<b>{alignment.angle_error_deg.toFixed(2)}°</b>{/if}
            </p>
          {/if}
        {/if}
      </div>
    </div>
    {#if ready && !syncing && alignment.can_cancel}
      <button class="secondary" disabled={busy}
        onclick={() => edit({ command: "alignment_action", args: { action: "cancel" } })}>{msg("cancel_action")}</button>
    {/if}
    <button class="switch" role="switch" aria-labelledby="alignment-label"
      aria-describedby="alignment-note" aria-checked={alignment.enabled}
      disabled={busy || locked || (privateMode && !alignment.enabled)}
      onclick={() => edit({ command: "set_alignment", args: { enabled: !alignment.enabled } })}></button>
  </div>
  {#if error && !dialog && !manual}
    <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={error} action={msg("alignment_incomplete_refresh")}/></div>
  {/if}

  {#if live}
    <section class="transform" aria-labelledby="transform-title">
      <div class="list-heading">
        <div class="line">
          <div class="card-title">
            <span class="tile"><Axis3d size={17}/></span>
            <h3 id="transform-title">{msg("current_transform")}</h3>
            <Help label={msg("current_transform")} text={msg("lighthouse_to_pico_with_leveling_rotation_is")}/>
          </div>
          {#if current}
            <span class="tag" data-tooltip={activeAnchor?.name || undefined}>{transformSources[current.source]}{activeAnchor ? " · " + (activeAnchor.name || activeAnchor.anchor) : ""}</span>
          {:else}
            <span class="counts">{msg("locating")}</span>
          {/if}
        </div>
      </div>
      {#if current}
        <div class="matrix"><PoseRow source={msg("current_transform")} matrix={current.transform} components/></div>
      {/if}
    </section>
    {#if manual || alignment.can_manual !== undefined}
      <ManualCalibration {alignment} {busy} {edit} error={manual && !dialog ? error : ""}/>
    {/if}
  {/if}

  {#if steamVrRunning}
    {#key alignment.station_universe}
      <StationTable {alignment}/>
    {/key}
  {/if}

  <section class="anchors" id="anchors-settings" aria-labelledby="anchors-title">
    <div class="list-heading">
      <div class="line">
        <div class="card-title">
          <span class="tile"><MapPin size={16}/></span>
          <h3 id="anchors-title" tabindex="-1">{msg("spatial_anchors")}</h3>
          <Help label={msg("spatial_anchors")} text={anchorGuide.help}/>
        </div>
        {#if cached}
          <span class="tag pending-location">{msg("last_sync_read_only")}</span>
          <span class="counts">{msg("total")} {anchors.length} {msg("linked_alt")} {alignment.saved}</span>
        {:else if ready}
          <span class="counts">{msg("total")} {anchors.length} {msg("linked_alt")} {alignment.saved} {msg("located")} {visible}</span>
        {/if}
      </div>
      <button class="primary" disabled={busy || !canAdd}
        onclick={() => edit({ command: "alignment_action", args: { action: "add" } })}>
        <Plus size={17}/>{msg("add_anchor")}
      </button>
    </div>
    {#if anchorGuide.text}
      <p class={["hint", { warning: catalogNote && alignment.phase === "error" }]}>
        {#if catalogNote}
          <Diagnostic raw={catalogNote} status={alignment.phase !== "error"}
            action={alignment.phase === "error" ? msg("sync_failed_alignment_active") : msg("waiting_for_anchor_sync")}/>
        {:else}{anchorGuide.text}{/if}
      </p>
    {/if}
    {#if noHeadsetDelete}
      <p class="hint" data-tooltip={msg("update_the_headset_app_and_reconnect")}>{msg("cannot_delete_from_headset_now")}</p>
    {/if}
    {#if anchors.some(canPreview)}
      <p class="hint" id="anchor-preview-note" data-tooltip={previewNote}>{msg("preview_pauses_streaming_until_you_exit")}</p>
    {/if}
    {#if anchors.length}
      <ul>
        {#each anchors as item (item.target)}
          <li>
            <div class="entry">
              <span class={["pin", { selected: item === activeAnchor }]}>
                {#if item === activeAnchor}<MapPinCheck size={19}/>{:else}<MapPin size={19}/>{/if}
              </span>
              <div class="description">
                <div class="line">
                  <strong>{item.name || msg("anchor") + item.anchor}</strong>
                  {#if item === activeAnchor}
                    <span class="tag selected">{msg("in_use")}</span>
                  {:else if !cached && item.visible}
                    <span class="tag">{msg("located_alt")}</span>
                  {:else if !cached}
                    <span class="tag pending-location" data-tooltip={msg("locate_to_update_or_delete")}>{msg("not_located")}</span>
                  {/if}
                </div>
                <div class="metadata">
                  {#if item.name}<span>{item.anchor}</span>{/if}
                  {#if item.saved}
                    <span>{msg("saved")} {item.stations} {msg("stations")}{#if item.stations > item.live_stations}{msg("valid_when_saved")} {item.live_stations} {msg("stations_alt")}{/if}</span>
                  {:else}
                    <span>{msg("no_alignment")}</span>
                  {/if}
                </div>
              </div>
              <div class="tools">
                {#if canPreview(item)}
                  <button class="link" disabled={busy} data-tooltip={previewNote} aria-describedby="anchor-preview-note"
                    onclick={() => edit({ command: "alignment_action", args: { action: "preview", target: item.target } })}>
                    <View size={15}/>{msg("preview_in_vr")}
                  </button>
                {/if}
                <button class="link" disabled={busy || (!cached && (!ready || syncing))}
                  onclick={() => details = { target: item.target, request: readDetails(item.target), compare: canCompare(item) }}>{msg("details")}</button>
                {#if canUpdate(item)}
                  <button class="link" disabled={busy}
                    onclick={() => dialog = { action: "update", anchor: item, source: current?.source, activeTarget: activeAnchor?.target }}>
                    {item.saved ? msg("update_anchor") : msg("link_alignment")}
                  </button>
                {/if}
                <button class="icon" data-tooltip={msg("rename")} aria-label={msg("rename")} disabled={busy || !canEditAnchors}
                  onclick={() => dialog = { action: "rename", anchor: item }}><Pencil size={16}/></button>
                {#if item.saved}
                  <button class="local" disabled={busy || !canEditAnchors}
                    onclick={() => dialog = { action: "forget", anchor: item }}>{msg("unlink")}</button>
                {/if}
                {#if canDelete(item)}
                  <button class="remove" disabled={busy}
                    onclick={() => dialog = { action: "delete", anchor: item }}><Trash2 size={15}/>{msg("delete_anchor")}</button>
                {/if}
              </div>
            </div>
            {#if canCompare(item) && item.station_summary}
              <p class="row-summary"><Diagnostic raw={item.station_summary} status
                action={item.live_stations < 2 || (alignment.station_status_known && alignment.valid_stations < 2)
                  ? msg("layout_requires_pair") : msg("inspect_layout")}/></p>
            {/if}
            {#if !cached && item.warning}
              <p class="row-warning"><CircleAlert size={15}/><Diagnostic raw={item.warning} action={msg("review_anchor")}/></p>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </section>
</section>

{#if dialog}
  <AnchorDialog {...dialog} {busy} {error} {edit} close={() => dialog = null}/>
{:else if details && inspected}
  <AnchorDetailsDialog anchor={inspected} {cached} request={details.request}
    compare={details.compare && canCompare(inspected)} close={() => details = null}/>
{/if}

<style>
  .entry, .list-heading, .line, .tools, .metadata { display: flex; align-items: center }
  .entry, .list-heading { justify-content: space-between; gap: 14px }
  .option .title-line { flex-wrap: wrap }
  .option .secondary { margin-left: auto }
  .secondary + .switch { margin-left: 0 }
  .alignment > :global(section) { padding-block: 16px; border-top: 1px solid var(--border) }
  .alignment :global(.card-title h3) { font-size: 14px }
  .alignment :global(.card-title .tile) { width: 18px; height: 18px; background: none }
  #alignment-note p { margin-top: 4px }
  .option > div, .description { min-width: 0; overflow-wrap: anywhere }
  .line, .metadata { flex-wrap: wrap; gap: 6px 12px }
  .transform .line { min-width: 0 }
  .transform .tag { max-width: 100%; overflow: hidden; white-space: nowrap; text-overflow: ellipsis }
  .matrix { margin-top: 10px; border-radius: 9px; background: var(--inset-bg); font-variant-numeric: tabular-nums; overflow: auto }
  .metadata, .counts, .difference { font-size: 13px; color: var(--secondary); font-variant-numeric: tabular-nums }
  .difference b { color: var(--strong); margin-left: 4px; white-space: nowrap }
  .badge { color: var(--strong); font-weight: 600; font-size: 14px }
  .badge.warning, p.warning, .warning :is(p, b), p.row-warning { color: var(--warning) }
  .primary, .secondary { padding: 7px 14px; border-radius: 9px; min-height: 35px; font-size: 13px; white-space: nowrap }
  button:disabled { opacity: .5 }
  p.hint { margin: 6px 0 0 }
  ul { padding: 0; margin: 12px 0 0; list-style: none }
  li { border-top: 1px solid var(--border); padding: 12px 0 }
  li:last-child { padding-bottom: 0 }
  .pin { display: grid; place-items: center; width: 36px; height: 36px; border-radius: 10px; background: var(--subtle); color: var(--secondary); flex-shrink: 0 }
  .description { flex: 1 }
  strong { font-weight: 600 }
  .tag { border-radius: 5px; font-size: 12px; color: var(--blue); background: var(--blue-bg); padding: 2px 7px }
  .pending-location { color: var(--detail); background: var(--subtle) }
  .selected { background: var(--success-bg); color: var(--success) }
  .metadata { margin-top: 5px; font-size: 12px }
  .metadata span + span { border-left: 1px solid var(--border); padding-left: 12px }
  .tools { gap: 4px; flex-wrap: wrap }
  .tools button { min-width: 33px; min-height: 33px; padding: 5px 7px; font-size: 13px; border-radius: 8px; gap: 5px }
  .icon, .local { color: var(--secondary) }
  .icon:hover:not(:disabled), .local:hover:not(:disabled) { background: var(--blue-bg); color: var(--blue) }
  .remove { color: var(--danger) }
  .remove:hover:not(:disabled) { background: var(--danger-bg) }
  p.row-warning, p.row-summary { margin-left: 50px; overflow-wrap: anywhere }
  p.row-summary { font-size: 13px; font-variant-numeric: tabular-nums }
  p.row-warning { display: flex; align-items: center; gap: 7px }
  @media (max-width: 850px) {
    .entry { flex-wrap: wrap; gap: 5px 10px }
    .tools { width: 100%; padding-left: 39px }
    .tools:empty { display: none }
    .metadata { gap: 3px 8px }
    p.row-warning, p.row-summary { margin-left: 46px }
  }
  @media (max-height: 600px) {
    .alignment > :global(section) { padding-block: 12px }
    li { padding-block: 11px }
    ul { margin-top: 10px }
  }
</style>
