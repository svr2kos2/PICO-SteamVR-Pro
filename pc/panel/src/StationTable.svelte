<script lang="ts">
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
    if (station.connected === false) return "离线";
    if (station.connected == null || station.valid == null) return "未知";
    return driverPose(station) ? "有效" : "待上报";
  }
</script>

<section class="stations" aria-labelledby="stations-label">
  <div class="title">
    <div class="card-title">
      <span class="tile"><RadioTower size={16}/></span>
      <h3 id="stations-label">基站状态</h3>
      <Help label="基站状态" text="仅驱动上报的有效位姿参与比对。历史数据库坐标仅供查看。标有「待上报」的基站已在线，驱动暂未提供有效的位置和朝向。"/>
    </div>
    {#if alignment.station_universe}
      <span class="room">当前房间 {alignment.station_universe}</span>
      <span>
        {#if alignment.station_status_known}
          当前基站在线 {alignment.online_stations} 台 · 位姿有效 {alignment.valid_stations} 台
        {:else}
          暂时无法确认基站状态
        {/if}
      </span>
    {/if}
  </div>
  {#if !alignment.station_universe}
    <p>等待 Lighthouse 设备上线并识别当前房间</p>
  {:else if alignment.stations.length}
    <table aria-labelledby="stations-label">
      <thead>
        <tr>
          <th scope="col">序列号</th>
          <th scope="col">连接状态</th>
          <th scope="col">驱动位姿</th>
          <th scope="col">
            位置不确定度
            {#if source === "database"}
              <Help label="历史不确定度" text="不确定度由历史方差估算，不代表当前精度。换算假设方差单位为平方米，尚未确认。悬停数值可查看原值。"/>
            {/if}
            <span>{source === "openhouse" ? "OpenHouse" : "数据库历史参考"}</span>
          </th>
          <th scope="col">位置与朝向</th>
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
              {#if station.origin}<span class="origin">原点</span>{/if}
            </th>
            <td>
              <span class={["state", { online: station.connected === true }]}>
                <span class="dot"></span>{station.connected == null ? "未知" : station.connected ? "已连接" : "未连接"}
              </span>
            </td>
            <td>{poseState(station)}</td>
            <td class="uncertainty" data-tooltip={uncertainty.title}>{uncertainty.text}</td>
            <td>
              {#if hasPose}
                <button class="link" aria-expanded={open} aria-label={station.serial + " 位置与朝向"}
                  onclick={() => toggle(station.serial)}>
                  {open ? "收起" : current ? "查看" : "查看历史"} <ChevronDown size={15}/>
                </button>
              {:else}
                <span class="missing">未提供</span>
              {/if}
            </td>
          </tr>
          {#if open}
            <tr>
              <td colspan="5" class="poses">
                {#if current && station.standing}
                  <p>SteamVR 实际回读 · 位置（米） · Y-X-Z 内旋（度）</p>
                  <PoseRow source="SteamVR 站姿" matrix={station.standing}/>
                {/if}
                <p>Lighthouse 原始空间 · 位置（米） · Y-X-Z 内旋（度）</p>
                {#if current}<PoseRow source="当前驱动" matrix={current}/>{/if}
                {#if station.database}<PoseRow source="历史数据库" matrix={station.database}/>{/if}
              </td>
            </tr>
          {/if}
        </tbody>
      {/each}
    </table>
    {#if source === "database"}
      <p>历史估值仅供参考，无法确认当前精度。</p>
    {/if}
  {:else}
    <p>当前房间暂无基站记录。</p>
  {/if}
  {#if alignment.station_universe && alignment.station_status_known && alignment.online_stations > alignment.valid_stations}
    <p>部分基站在线，驱动位姿待上报</p>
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
  .origin { margin-left: 5px; border-radius: 5px; font-size: 12px; color: #08664b; background: #e5f7f1; padding: 2px 6px; white-space: nowrap }
  .link { font-size: 13px; gap: 4px }
  .link[aria-expanded="true"] :global(svg) { transform: rotate(180deg) }
  .poses { padding: 0; background: #f7f9fd; text-align: left }
  .poses p { margin: 0; padding: 8px 14px 2px; font-size: 12px }
  @media (max-height: 600px) {
    tbody tr:first-child { height: 35px }
    th, td { padding-block: 3px }
  }
</style>
