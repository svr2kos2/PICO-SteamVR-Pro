<script lang="ts">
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

  let dialog: HTMLDialogElement;

  onMount(() => {
    const element = dialog;
    element.showModal();
    return () => element.close();
  });
</script>

<dialog bind:this={dialog} aria-labelledby="details-title" oncancel={close}>
  <div class="heading">
    <div class="card-title">
      <span class="tile"><MapPin size={18}/></span>
      <h2 id="details-title">锚点详细信息</h2>
    </div>
    <button class="close" aria-label="关闭详细信息" onclick={close}><X size={19}/></button>
  </div>
  <div class="scroll">
    <div class="name">
      <strong>{anchor.name || "锚点 " + anchor.anchor}</strong>
      <span>{cached ? "上次同步 · 只读" : anchor.visible ? "已定位" : "未定位"} · {anchor.saved ? "已绑定" : "未绑定"}</span>
    </div>
    {#await request}
      <div class="loading" role="status"><LoaderCircle class="spin" size={16}/>正在读取锚点…</div>
    {:then info}
      <dl>
        <dt>锚点 UUID</dt><dd>{info.anchor}</dd>
        <dt>格式版本</dt>
        <dd class="version">
          <span>{info.format ?? (info.revision === 0 ? "未写入" : "无")}</span>
          <span data-tooltip="每次写入锚点数据时加 1">修订号 {info.revision}</span>
        </dd>
        {#if info.format === "calibration_v2"}
          <dt>坐标系</dt><dd>锚点空间 · 位置单位为米</dd>
          <dt>校准中心</dt>
          <dd class="center" data-tooltip="优先使用保存时的头显位置，无法获取时用创建锚点时的头显位置估计。">
            {#if info.center_m}
              {#each positionPreview(info.center_m) as value, i}
                <span>{"XYZ"[i]} {value}</span>
              {/each}
            {:else}
              未记录
            {/if}
          </dd>
        {:else}
          <dt>房间编号</dt><dd>{info.universe ?? "未记录"}</dd>
          <dt>原点基站</dt><dd>{info.origin ?? "未记录"}</dd>
        {/if}
        {#if info.anchor_from_lighthouse || info.stations.length}
          <dt>欧拉角</dt><dd data-tooltip="偏航绕 Y，俯仰绕 X，滚转绕 Z">Y-X-Z 内旋</dd>
        {/if}
      </dl>
      {#if info.anchor_from_lighthouse}
        <h3>相对变换 <Help label="相对变换" text="Lighthouse 坐标系在锚点空间中的位置（米）和朝向。"/></h3>
        <div class="card">
          <PoseRow source="Lighthouse → 锚点" matrix={info.anchor_from_lighthouse}/>
        </div>
      {:else if !anchor.saved}
        <p>尚未绑定对齐，暂无相对变换和基站记录。</p>
      {/if}
      {#if compare && info.station_check}
        <section aria-labelledby="station-check-title">
          <h3 id="station-check-title">基站比对 <span>查看时快照</span>
            <Help label="基站比对" text="仅比对保存时和当前都有有效驱动位姿的基站。每台显示它相对其他共同基站的最大位置和角度偏差。"/>
          </h3>
          <p>{info.station_check.summary}</p>
          {#if info.station_check.rows.length}
            <ul class="card checks">
              {#each info.station_check.rows as row (row.serial)}
                <li class={{ exceeded: row.exceeded }}>
                  <div class="comparison">
                    <strong>{row.serial}</strong>
                    {#if row.exceeded}<span class="limit"><CircleAlert size={14}/>超限</span>{/if}
                    <div class="offsets">
                      {#if row.position_mm != null}<span>相对位置差 <b>{row.position_mm.toFixed(1)} mm</b></span>{/if}
                      {#if row.angle_deg != null}<span>相对角度差 <b>{row.angle_deg.toFixed(2)}°</b></span>{/if}
                      {#if row.position_mm == null && row.angle_deg == null}<span>未比对</span>{/if}
                    </div>
                  </div>
                  {#if row.note}<p>{row.note}</p>{/if}
                </li>
              {/each}
            </ul>
          {/if}
        </section>
      {/if}
      {#if info.stations.length || anchor.saved}
        <h3>基站位姿 <span>共 {info.stations.length} 台</span>
          <Help label="基站位姿" text={info.format === "calibration_v2"
            ? "各基站相对于此锚点的位置和朝向。恢复时按序列号匹配基站，多台匹配时联合计算对齐。"
            : "保存时在 Lighthouse 空间中的位置（米）和朝向。历史数据库坐标不参与比对。"}/>
        </h3>
        {#if !info.stations.length}<p>保存时未获取到基站坐标。</p>{/if}
        {#each info.stations as station (station.serial)}
          <div class="card">
            <div class="serial">
              <strong>{station.serial}</strong>
              {#if info.origin === station.serial}<span>原点基站</span>{/if}
            </div>
            {#if info.format === "calibration_v2"}
              {#if station.anchor_from_station}
                <PoseRow source="基站 → 锚点" matrix={station.anchor_from_station}/>
              {:else}
                <p class="missing">未记录此基站相对于锚点的位姿。</p>
              {/if}
            {:else}
              {#if station.reported}<PoseRow source="保存时驱动" matrix={station.reported}/>{/if}
              {#if station.database}<PoseRow source="历史数据库" matrix={station.database}/>{/if}
            {/if}
          </div>
        {/each}
      {/if}
    {:catch error}
      <div class="notice" role="alert">
        <CircleAlert size={16}/>{typeof error === "string" ? error : "读取锚点详情失败，请稍后重试。"}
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
  dialog::backdrop { background: #10265066 }
  .heading, .name, .serial, .loading, h3 { display: flex; align-items: center; gap: 10px }
  h2 { font-size: 16px }
  .heading { justify-content: space-between; padding: 12px 16px 12px 20px; border-bottom: 1px solid var(--border) }
  .close { color: var(--secondary); padding: 7px; border-radius: 8px }
  .close:hover { color: var(--blue); background: #eef3ff }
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
  .offsets b { font-weight: 600; color: #273a5b; white-space: nowrap }
  .exceeded { background: #fff7e9 }
  .exceeded :is(.limit, b, p) { color: #904908 }
  .limit { font-size: 13px; font-weight: 600; gap: 4px }
  @media (max-width: 560px) {
    .offsets { margin-left: 0; width: 100% }
  }
  .serial { padding: 10px 14px; border-bottom: 1px solid var(--border); background: #f5f7fb }
  .serial span { font-size: 12px; color: #08664b; background: #e0f5ed; border-radius: 5px; padding: 1px 6px; white-space: nowrap }
</style>
