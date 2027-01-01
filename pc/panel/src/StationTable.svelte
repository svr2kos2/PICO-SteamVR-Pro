<script lang="ts">
  import { msg } from "./i18n.ts";
  import { ChevronDown, RadioTower } from "@lucide/svelte";
  import Help from "./Help.svelte";
  import { driverPose, stationSource, stationUncertainty, type Alignment, type StationStatus } from "./model";
  import PoseRow from "./PoseRow.svelte";

  let { alignment }: { alignment: Alignment } = $props();
  let expanded = $state<string[]>([]);
  const source = $derived(stationSource(alignment));

  function toggle(serial: string) {
    expanded = expanded.includes(serial)
      ? expanded.filter(id => id !== serial)
      : [...expanded, serial];
  }

  function poseState(station: StationStatus) {
    if (station.connected === false) return msg("offline");
    if (station.connected == null || station.valid == null) return msg("unknown");
    return driverPose(station) ? msg("valid") : msg("awaiting_pose");
  }
</script>

<section class="stations" aria-labelledby="stations-label">
  <div class="title">
    <div class="card-title">
      <span class="tile"><RadioTower size={16}/></span>
      <h3 id="stations-label">{msg("station_status")}</h3>
      <Help label={msg("station_status")} text={msg("only_valid_driver_poses_are_compared_history")}/>
    </div>
    {#if alignment.station_universe}
      <span class="room">{msg("current_room")} {alignment.station_universe}</span>
      <span>
        {#if alignment.station_status_known}
          {msg("online_stations")} {alignment.online_stations} {msg("valid_poses_alt")} {alignment.valid_stations} {msg("units")}
        {:else}
          {msg("station_status_unknown")}
        {/if}
      </span>
    {/if}
  </div>
  {#if !alignment.station_universe}
    <p>{msg("waiting_for_lighthouse_and_room_detection")}</p>
  {:else if alignment.stations.length}
    <table aria-labelledby="stations-label">
      <thead>
        <tr>
          <th scope="col">{msg("serial")}</th>
          <th scope="col">{msg("connection")}</th>
          <th scope="col">{msg("driver_pose")}</th>
          <th scope="col">
            {msg("position_uncertainty")}
            {#if source === "database"}
              <Help label={msg("past_uncertainty")} text={msg("estimated_from_historical_variance_assuming_m_unconfirmed")}/>
            {/if}
            <span>{source === "openhouse" ? "OpenHouse" : msg("database_reference")}</span>
          </th>
          <th scope="col">{msg("position_and_orientation")}</th>
        </tr>
      </thead>
      {#each alignment.stations as station (station.serial)}
        {const current = $derived(driverPose(station))}
        {const hasPose = $derived(!!(station.database || current))}
        {const open = $derived(hasPose && expanded.includes(station.serial))}
        {const uncertainty = $derived(stationUncertainty(station, source))}
        <tbody>
          <tr>
            <th scope="row">
              {station.serial}
              {#if station.origin}<span class="origin">{msg("origin")}</span>{/if}
            </th>
            <td>
              <span class={["state", { online: station.connected === true }]}>
                <span class="dot"></span>{station.connected == null ? msg("unknown") : station.connected ? msg("connected") : msg("disconnected")}
              </span>
            </td>
            <td>{poseState(station)}</td>
            <td class="uncertainty" data-tooltip={uncertainty.title}>{uncertainty.text}</td>
            <td>
              {#if hasPose}
                <button class="link" aria-expanded={open} aria-label={station.serial + msg("position_and_orientation_alt")}
                  onclick={() => toggle(station.serial)}>
                  {open ? msg("collapse") : current ? msg("view") : msg("view_history")} <ChevronDown size={15}/>
                </button>
              {:else}
                <span class="missing">{msg("not_provided")}</span>
              {/if}
            </td>
          </tr>
          {#if open}
            <tr>
              <td colspan="5" class="poses">
                {#if current && station.standing}
                  <p>{msg("steamvr_readback_m_intrinsic_y_x_z")}</p>
                  <PoseRow source={msg("steamvr_standing")} matrix={station.standing}/>
                {/if}
                <p>{msg("lighthouse_raw_m_intrinsic_y_x_z")}</p>
                {#if current}<PoseRow source={msg("current_driver")} matrix={current}/>{/if}
                {#if station.database}<PoseRow source={msg("historical_database")} matrix={station.database}/>{/if}
              </td>
            </tr>
          {/if}
        </tbody>
      {/each}
    </table>
    {#if source === "database"}
      <p>{msg("historical_estimate_only_current_accuracy_unknown")}</p>
    {/if}
  {:else}
    <p>{msg("no_station_records_in_this_room")}</p>
  {/if}
  {#if alignment.station_universe && alignment.station_status_known && alignment.online_stations > alignment.valid_stations}
    <p>{msg("stations_online_awaiting_poses")}</p>
  {/if}
</section>

<style>
  .stations { font-size: 13px; font-variant-numeric: tabular-nums }
  .title, .state { display: flex; align-items: center; gap: 7px }
  .title { gap: 6px 14px; flex-wrap: wrap }
  .room, .uncertainty { user-select: text }
  .title > span, thead, .missing, .state:not(.online) { color: var(--secondary) }
  .title > span:last-child { margin-left: auto }
  table { width: 100%; table-layout: fixed; border-collapse: collapse; margin-top: 9px }
  th, td { text-align: left; padding: 5px 6px 5px 0; overflow-wrap: anywhere }
  thead th { font-weight: 500; font-size: 12px; padding-bottom: 9px }
  thead th span { display: block }
  thead th:first-child { width: 31% }
  thead th:nth-child(2) { width: 15% }
  thead th:nth-child(3) { width: 14% }
  thead th:nth-child(4) { width: 23% }
  th:last-child, td:last-child:not(.poses) { text-align: right; padding-right: 0 }
  tbody { border-top: 1px solid var(--border) }
  tbody th { font-weight: 600; user-select: text }
  tbody tr:first-child { height: 40px }
  .origin { margin-left: 5px; border-radius: 5px; font-size: 12px; color: var(--success); background: var(--success-bg); padding: 2px 6px; white-space: nowrap }
  .link { font-size: 13px; gap: 4px }
  .link[aria-expanded="true"] :global(svg) { transform: rotate(180deg) }
  .poses { padding: 0; background: var(--inset-bg); text-align: left }
  .poses p { margin: 0; padding: 8px 14px 2px; font-size: 12px }
  @media (max-height: 600px) {
    tbody tr:first-child { height: 35px }
    th, td { padding-block: 3px }
  }
</style>
