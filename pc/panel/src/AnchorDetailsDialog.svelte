<script lang="ts">
  import { showModal } from "./modal";
  import Diagnostic from "./Diagnostic.svelte";
  import { msg, locale } from "./i18n.ts";
  import { onMount } from "svelte";
  import { CircleAlert, LoaderCircle, MapPin, X } from "@lucide/svelte";
  import Help from "./Help.svelte";
  import PoseRow from "./PoseRow.svelte";
  import { positionPreview, type AnchorDetails, type SpatialAnchor } from "./model";

  let { anchor, request, cached, compare, close }: {
    cached: boolean;
    compare: boolean;
    anchor: SpatialAnchor;
    request: Promise<AnchorDetails>;
    close: () => void;
  } = $props();

  // Use the snapshot captured when the dialog opened, not the latest poll.
  function comparison(check: NonNullable<AnchorDetails["station_check"]>) {
    const measured = check.rows.filter(r => r.position_mm != null && r.angle_deg != null);
    if (measured.length < 2) return msg("layout_requires_pair");
    const position = Math.max(...measured.map(r => r.position_mm!)).toFixed(1);
    const angle = Math.max(...measured.map(r => r.angle_deg!)).toFixed(2);
    return msg("layout_max", measured.length, position, angle);
  }

  let dialog: HTMLDialogElement;

  onMount(() => {
    const element = dialog;
    const dismiss = showModal(element);
    return dismiss;
  });
</script>

<dialog bind:this={dialog} aria-labelledby="details-title" oncancel={close}>
  <div class="heading">
    <div class="card-title">
      <span class="tile"><MapPin size={18}/></span>
      <h2 id="details-title">{msg("anchor_details")}</h2>
    </div>
    <button class="close" aria-label={msg("close_details")} onclick={close}><X size={19}/></button>
  </div>
  <div class="scroll">
    <div class="name">
      <strong>{anchor.name || msg("anchor") + anchor.anchor}</strong>
      <span>{cached ? msg("last_sync_read_only") : anchor.visible ? msg("located_alt") : msg("not_located")} · {anchor.saved ? msg("linked") : msg("unlinked")}</span>
    </div>
    {#await request}
      <div class="loading" role="status"><LoaderCircle class="spin" size={16}/>{msg("loading_anchor")}</div>
    {:then info}
      <dl>
        <dt>{msg("anchor_uuid")}</dt><dd>{info.anchor}</dd>
        <dt>{msg("format_version")}</dt>
        <dd class="version">
          <span>{info.format ?? (info.revision === 0 ? msg("not_written") : msg("none"))}</span>
          <span data-tooltip={msg("increments_on_each_write")}>{msg("revision")} {info.revision}</span>
        </dd>
        {#if info.format === "calibration_v2"}
          <dt>{msg("coordinates")}</dt><dd>{msg("anchor_space_meters")}</dd>
          <dt>{msg("calibration_center")}</dt>
          <dd class="center" data-tooltip={msg("uses_headset_position_at_save_otherwise_estimates")}>
            {#if info.center_m}
              {#each positionPreview(info.center_m) as value, i}
                <span>{"XYZ"[i]} {value}</span>
              {/each}
            {:else}
              {msg("not_recorded")}
            {/if}
          </dd>
        {:else}
          <dt>{msg("room_id")}</dt><dd>{info.universe ?? msg("not_recorded")}</dd>
          <dt>{msg("origin_station")}</dt><dd>{info.origin ?? msg("not_recorded")}</dd>
        {/if}
        {#if info.anchor_from_lighthouse || info.stations.length}
          <dt>{msg("euler_angles")}</dt><dd data-tooltip={msg("yaw_y_pitch_x_roll_z")}>{msg("intrinsic_y_x_z")}</dd>
        {/if}
      </dl>
      {#if info.anchor_from_lighthouse}
        <h3>{msg("relative_transform")} <Help label={msg("relative_transform")} text={msg("lighthouse_position_m_and_orientation_in_anchor")}/></h3>
        <div class="card">
          <PoseRow source={msg("lighthouse_anchor")} matrix={info.anchor_from_lighthouse}/>
        </div>
      {:else if !anchor.saved}
        <p>{msg("link_alignment_to_record_transforms_and_stations")}</p>
      {/if}
      {#if compare && info.station_check}
        <section aria-labelledby="station-check-title">
          <h3 id="station-check-title">{msg("compare_stations")} <span>{msg("snapshot_at_open")}</span>
            <Help label={msg("compare_stations")} text={msg("maximum_relative_position_and_angle_differences_across")}/>
          </h3>
          <p><Diagnostic raw={info.station_check.summary} action={comparison(info.station_check)} status/></p>
          {#if info.station_check.rows.some(row => row.exceeded)}
            <p class="limit">{msg("layout_over")}</p>
          {/if}
          {#if info.station_check.rows.length}
            <ul class="card checks">
              {#each info.station_check.rows as row (row.serial)}
                <li class={{ exceeded: row.exceeded }}>
                  <div class="comparison">
                    <strong>{row.serial}</strong>
                    {#if row.exceeded}<span class="limit"><CircleAlert size={14}/>{msg("out_of_range")}</span>{/if}
                    <div class="offsets">
                      {#if row.position_mm != null}<span>{msg("position_delta")} <b>{row.position_mm.toFixed(1)} mm</b></span>{/if}
                      {#if row.angle_deg != null}<span>{msg("angle_delta")} <b>{row.angle_deg.toFixed(2)}°</b></span>{/if}
                      {#if row.position_mm == null && row.angle_deg == null}<span>{msg("not_compared")}</span>{/if}
                    </div>
                  </div>
                  {#if row.note && (locale() === "zh" || (row.position_mm == null && row.angle_deg == null))}
                    <p><Diagnostic raw={row.note} action={msg("pose_missing")}/></p>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        </section>
      {/if}
      {#if info.stations.length || anchor.saved}
        <h3>{msg("station_poses")} <span>{msg("total")} {info.stations.length} {msg("units")}</span>
          <Help label={msg("station_poses")} text={info.format === "calibration_v2"
            ? msg("station_poses_relative_to_anchor_restoration_combines")
            : msg("saved_lighthouse_position_m_and_orientation_historical")}/>
        </h3>
        {#if !info.stations.length}<p>{msg("no_station_coordinates_at_save")}</p>{/if}
        {#each info.stations as station (station.serial)}
          <div class="card">
            <div class="serial">
              <strong>{station.serial}</strong>
              {#if info.origin === station.serial}<span>{msg("origin_station")}</span>{/if}
            </div>
            {#if info.format === "calibration_v2"}
              {#if station.anchor_from_station}
                <PoseRow source={msg("station_anchor")} matrix={station.anchor_from_station}/>
              {:else}
                <p class="missing">{msg("relative_pose_missing")}</p>
              {/if}
            {:else}
              {#if station.reported}<PoseRow source={msg("driver_at_save")} matrix={station.reported}/>{/if}
              {#if station.database}<PoseRow source={msg("historical_database")} matrix={station.database}/>{/if}
            {/if}
          </div>
        {/each}
      {/if}
    {:catch error}
      <div class="notice" role="alert">
        <CircleAlert size={16}/><Diagnostic raw={typeof error === "string" ? error : null} action={msg("cannot_load_anchor_retry_later")}/>
      </div>
    {/await}
  </div>
</dialog>

<style>
  dialog {
    border: 1px solid var(--border); padding: 0; border-radius: 16px; color: inherit;
    width: min(684px, calc(100vw - 48px)); max-height: min(760px, calc(100vh - 50px));
    overflow: hidden; overflow-wrap: anywhere; box-shadow: 0 20px 65px #10265030;
    font-variant-numeric: tabular-nums;
  }
  dialog[open] { display: flex; flex-direction: column }
  .heading, .name, .serial, .loading, h3 { display: flex; align-items: center; gap: 10px }
  h2 { font-size: 16px }
  .heading { justify-content: space-between; padding: 12px 16px 12px 20px; border-bottom: 1px solid var(--border) }
  .close { color: var(--secondary); padding: 7px; border-radius: 8px }
  .close:hover { color: var(--blue); background: var(--blue-bg) }
  .scroll { overflow: auto; padding: 16px 20px 20px; overscroll-behavior: contain }
  .name { justify-content: space-between; flex-wrap: wrap; font-size: 16px }
  .loading, .notice, dl { margin: 13px 0 0 }
  .loading, dd, dt, p, .name span, h3 span { font-size: 13px }
  .loading, dt, p, .name span, h3 span { color: var(--secondary); font-weight: 400 }
  dl { display: grid; grid-template-columns: 84px 1fr; gap: 7px }
  dd { margin: 0; user-select: text }
  .version, .center { display: flex; flex-wrap: wrap; gap: 5px 18px }
  p.missing { margin: 10px 14px }
  .version span + span { color: var(--secondary) }
  h3 { margin-top: 16px; font-size: 15px }
  p { margin-top: 5px }
  .card { margin-top: 10px; border-radius: 10px; border: 1px solid var(--border); overflow: hidden }
  .checks { padding: 0; margin-bottom: 0; list-style: none; user-select: text }
  .checks li { padding: 10px 14px }
  .checks li + li { border-top: 1px solid var(--border) }
  .comparison, .offsets, .limit { display: flex; align-items: center; flex-wrap: wrap; gap: 4px 10px }
  .offsets { margin-left: auto; color: var(--secondary); font-size: 13px; column-gap: 18px }
  .offsets b { font-weight: 600; color: var(--strong); white-space: nowrap }
  .exceeded { background: var(--warning-bg) }
  .exceeded :is(.limit, b, p) { color: var(--warning) }
  .limit { font-size: 13px; font-weight: 600; gap: 4px }
  @media (max-width: 560px) {
    .offsets { margin-left: 0; width: 100% }
  }
  .serial { padding: 10px 14px; border-bottom: 1px solid var(--border); background: var(--inset-bg) }
  .serial span { font-size: 12px; color: var(--success); background: var(--success-bg); border-radius: 5px; padding: 1px 6px; white-space: nowrap }
</style>
