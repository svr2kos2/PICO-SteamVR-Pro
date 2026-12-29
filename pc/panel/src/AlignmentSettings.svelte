<script lang="ts">
  import { CircleAlert, LoaderCircle, LocateFixed, MapPin, MapPinCheck, Pause, Pencil, Play, Plus, Trash2, View } from "@lucide/svelte";
  import { alignmentPhases, calibrationHint, type Alignment, type AlignmentChange, type AnchorDetails, type SpatialAnchor } from "./model";
  import AnchorDialog from "./AnchorDialog.svelte";
  import AnchorDetailsDialog from "./AnchorDetailsDialog.svelte";
  import ManualCalibration from "./ManualCalibration.svelte";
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

  const inSession = $derived(!["idle", "listening", "error"].includes(session));
  const live = $derived(session === "streaming" && alignment.enabled && !privateMode);
  const syncing = $derived(alignment.phase === "syncing");
  const cached = $derived(alignment.cached);
  const ready = $derived(live && alignment.catalog_ready && !cached);
  const anchors = $derived(cached || ready || (live && syncing) ? alignment.anchors : []);
  const working = $derived(syncing || alignment.can_cancel || ["creating", "measuring", "applying", "deleting", "previewing"].includes(alignment.phase));
  const phase = $derived(alignment.applied && alignment.phase === "conflict" ? "active" : alignment.phase);
  const warning = $derived(["blocked", "error", "conflict"].includes(phase));
  const visible = $derived(anchors.filter(a => a.visible).length);
  const manageable = $derived(ready && !working);
  const manual = $derived(alignment.manual);
  const canEditAnchors = $derived(manageable && !manual);
  const canSave = $derived(manageable && (!manual ||
    (!manual.measuring && manual.fit && manual.fitted && manual.ready && alignment.can_add)));
  const canAdd = $derived(canSave && alignment.can_add);
  const canUpdate = (a: SpatialAnchor) => canSave && a.visible && a.can_update;
  const canDelete = (a: SpatialAnchor) => canEditAnchors && a.visible && a.can_delete;
  const canPreview = (a: SpatialAnchor) => canEditAnchors && a.visible && a.can_preview;
  const previewNote = "预览会暂停串流，SteamVR 将继续运行。在头显中退出预览后会自动恢复串流。";
  const noHeadsetDelete = $derived(canEditAnchors && visible > 0 && !anchors.some(canDelete));
  const useCurrent = $derived(alignment.applied || alignment.phase === "active");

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
    current?: boolean;
    manualId?: number;
  } | null>(null);

  // Keep a draft over status polls. Never transfer a pending change to another
  // anchor with the same short name, or overwrite a record that has changed.
  $effect(() => {
    if (!dialog) return;
    const { action, anchor } = dialog;
    const current = anchors.find(a => a.target === anchor.target);
    if (!manageable || !current || current.name !== anchor.name || current.saved !== anchor.saved ||
        dialog.manualId !== manual?.id ||
        (action === "delete" && !canDelete(current)) ||
        (action === "update" && (!canUpdate(current) || dialog.current !== useCurrent))) dialog = null;
  });
</script>

<section class="settings-card alignment" aria-labelledby="alignment-label">
  <div class="option">
    <span class="tile"><LocateFixed size={23}/></span>
    <div>
      <h3 id="alignment-label">空间对齐</h3>
      <div id="alignment-note">
        <p>串流时可以手动多点校准。将各台基站的位置和朝向保存到 PICO 锚点后，回到房间即可自动恢复对齐。</p>
        {#if alignment.enabled && !privateMode && alignment.station_source === "openhouse"}
          <p>本次使用 PSVRP 独立的 OpenHouse 房间地图。首次校准请在此会话中完成。</p>
        {/if}
        {#if privateMode}
          <p>请在「设置」中关闭「使用私有 SteamVR 实例」，再重新连接头显。</p>
        {:else if inSession}
          <p>更改开关前，请在概览页停止串流。</p>
        {:else}
          <p>开启后，在头显上点选这台电脑，按系统提示允许访问空间数据。</p>
        {/if}
      </div>
    </div>
    <button class="switch" role="switch" aria-labelledby="alignment-label"
      aria-describedby="alignment-note" aria-checked={alignment.enabled}
      disabled={busy || inSession || (privateMode && !alignment.enabled)}
      onclick={() => edit({ command: "set_alignment", args: { enabled: !alignment.enabled } })}></button>
  </div>

  {#if (alignment.enabled && !privateMode) || alignment.phase === "error"}
    <div class="status-row">
      <div class={["state", { warning }]} role={warning ? "alert" : "status"}>
        <div class="line">
          <span class={["badge", { online: alignment.applied }]}>
            {#if warning}<CircleAlert size={16}/>
            {:else if working}<LoaderCircle class="spin" size={16}/>
            {:else}<i class="dot"></i>{/if}
            {alignmentPhases[phase] ?? "状态未知"}
          </span>
          {#if !cached && (alignment.position_error_mm != null || alignment.angle_error_deg != null)}
            <span class="difference">
              锚点间偏差
              {#if alignment.position_error_mm != null}<b>{alignment.position_error_mm.toFixed(1)} mm</b>{/if}
              {#if alignment.angle_error_deg != null}<b>{alignment.angle_error_deg.toFixed(2)}°</b>{/if}
            </span>
          {/if}
        </div>
        {#if alignment.message}<p>{alignment.message}</p>{/if}
      </div>
      {#if ready && !syncing && alignment.can_cancel}
        <button class="secondary" disabled={busy}
          onclick={() => edit({ command: "alignment_action", args: { action: "cancel" } })}>取消操作</button>
      {:else if canEditAnchors && alignment.can_pause}
        <button class="secondary" disabled={busy}
          onclick={() => edit({ command: "alignment_action", args: { action: "pause" } })}>
          <Pause size={15}/>暂停对齐
        </button>
      {:else if canEditAnchors && alignment.can_resume}
        <button class="secondary" disabled={busy}
          onclick={() => edit({ command: "alignment_action", args: { action: "resume" } })}>
          <Play size={15}/>恢复自动对齐
        </button>
      {/if}
    </div>
  {/if}
  {#if error && !dialog && !manual}
    <div class="notice" role="alert"><CircleAlert size={17}/>{error}</div>
  {/if}
</section>

{#if live && (manual || alignment.can_manual !== undefined)}
  {#key manual?.id ?? alignment.station_universe}
    <ManualCalibration {alignment} {busy} {edit} {manageable} error={manual && !dialog ? error : ""}/>
  {/key}
{/if}

{#if steamVrRunning}
  {#key alignment.station_universe}
    <StationTable {alignment}/>
  {/key}
{/if}

<section class="settings-card anchors" id="anchors-settings" aria-labelledby="anchors-title">
  <div class="list-heading">
    <div class="line">
      <h3 id="anchors-title" tabindex="-1">空间锚点</h3>
      {#if cached}
        <span class="tag pending-location">上次同步 · 只读</span>
        <span class="counts">共 {anchors.length} 个 · 已绑定 {alignment.saved}</span>
      {:else if ready}
        <span class="counts">共 {anchors.length} 个 · 已绑定 {alignment.saved} · 已定位 {visible}</span>
      {/if}
    </div>
    <button class="primary" disabled={busy || !canAdd}
      onclick={() => edit(manual
        ? { command: "manual_calibration", args: { change: { action: "save", id: manual.id } } }
        : { command: "alignment_action", args: { action: "add" } })}>
      <Plus size={17}/>添加锚点
    </button>
  </div>
  {#if cached}
    <p class="hint">当前显示上次同步到这台电脑的锚点。连接头显并完成同步后可编辑。</p>
  {:else if !live}
    <p class="hint">锚点和校准保存在头显上。开启空间对齐并连接头显后，可查看全部锚点。</p>
  {:else if !ready && !syncing}
    <p class="hint">等待头显同步锚点。旧版头显客户端请更新后重连。</p>
  {:else if manual && !manual.fitted}
    <p class="hint">应用拟合结果后，可将它保存到新锚点或已定位的锚点。</p>
  {:else if manageable && !canAdd && !alignment.valid_stations}
    <p class="hint">保存锚点需要至少一台基站的有效位姿。请打开手柄或 Tracker，放到基站能看到的位置。</p>
  {:else if canAdd || anchors.some(canUpdate)}
    {#if manual}
      <p class="hint">保存将使用手动拟合结果并结束校准。{manual.external
        ? "同步完成后请先撤销外部偏移，再恢复自动对齐。" : "同步完成后可恢复自动对齐。"}</p>
    {:else if useCurrent}
      <p class="hint">新锚点将使用当前对齐，只保存位姿有效的基站。要用外部工具重新校准，请先暂停对齐。</p>
    {:else}
      <p class="hint">{calibrationHint}</p>
    {/if}
  {:else if ready && !working && !anchors.length}
    <p class="hint">头显中暂无锚点。</p>
  {/if}
  {#if noHeadsetDelete}
    <p class="hint">暂时无法从头显删除锚点。旧版头显客户端请更新后重连。</p>
  {/if}
  {#if anchors.some(canPreview)}
    <p class="hint" id="anchor-preview-note">{previewNote}</p>
  {/if}
  {#if anchors.length}
    <ul>
      {#each anchors as item (item.target)}
        <li>
          <div class="entry">
            <span class={["pin", { selected: !cached && item.selected }]}>
              {#if !cached && item.selected}<MapPinCheck size={19}/>{:else}<MapPin size={19}/>{/if}
            </span>
            <div class="description">
              <div class="line">
                <strong>{item.name || "锚点 " + item.anchor}</strong>
                {#if !cached && item.selected}
                  <span class="tag selected">当前使用</span>
                {:else if !cached && item.visible}
                  <span class="tag">已定位</span>
                {:else if !cached}
                  <span class="tag pending-location" title="定位后可更新或删除锚点">未定位</span>
                {/if}
              </div>
              <div class="metadata">
                {#if item.name}<span>{item.anchor}</span>{/if}
                {#if item.saved}
                  <span>已保存 {item.stations} 台基站{#if item.stations > item.live_stations}（保存时驱动位姿有效 {item.live_stations} 台）{/if}</span>
                {:else}
                  <span>未绑定对齐</span>
                {/if}
              </div>
            </div>
            <div class="tools">
              {#if canPreview(item)}
                <button class="link" disabled={busy} title={previewNote} aria-describedby="anchor-preview-note"
                  onclick={() => edit({ command: "alignment_action", args: { action: "preview", target: item.target } })}>
                  <View size={15}/>在头显中预览
                </button>
              {/if}
              <button class="link" disabled={busy || (!cached && (!ready || syncing))}
                onclick={() => details = { target: item.target, request: readDetails(item.target), compare: canCompare(item) }}>详细信息</button>
              {#if canUpdate(item)}
                <button class="link" disabled={busy}
                  onclick={() => dialog = { action: "update", anchor: item, current: useCurrent, manualId: manual?.id }}>
                  {item.saved ? "更新锚点" : "绑定对齐"}
                </button>
              {/if}
              <button class="icon" title="重命名" aria-label="重命名" disabled={busy || !canEditAnchors}
                onclick={() => dialog = { action: "rename", anchor: item }}><Pencil size={16}/></button>
              {#if item.saved}
                <button class="local" disabled={busy || !canEditAnchors}
                  onclick={() => dialog = { action: "forget", anchor: item }}>解除绑定</button>
              {/if}
              {#if canDelete(item)}
                <button class="remove" disabled={busy}
                  onclick={() => dialog = { action: "delete", anchor: item }}><Trash2 size={15}/>删除锚点</button>
              {/if}
            </div>
          </div>
          {#if canCompare(item) && item.station_summary}
            <p class="row-summary">{item.station_summary}</p>
          {/if}
          {#if !cached && item.warning}
            <p class="row-warning"><CircleAlert size={15}/>{item.warning}</p>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

{#if dialog}
  <AnchorDialog {...dialog} {busy} {error} {edit} {useCurrent} external={manual?.external} close={() => dialog = null}/>
{:else if details && inspected}
  <AnchorDetailsDialog anchor={inspected} {cached} request={details.request}
    compare={details.compare && canCompare(inspected)} close={() => details = null}/>
{/if}

<style>
  .status-row, .entry, .list-heading, .line, .tools, .metadata { display: flex; align-items: center }
  .status-row, .entry, .list-heading { justify-content: space-between; gap: 14px }
  .status-row { border-top: 1px solid var(--border); padding: 16px 0 }
  .state, .description { min-width: 0; overflow-wrap: anywhere }
  .line, .metadata { flex-wrap: wrap; gap: 6px 12px }
  .metadata, .counts, .difference { font-size: 13px; color: var(--secondary); font-variant-numeric: tabular-nums }
  .difference b { color: #273a5b; margin-left: 4px; white-space: nowrap }
  .badge { color: #314460; font-weight: 600; font-size: 14px }
  .warning :is(.badge, p, b), p.row-warning { color: #965208 }
  .primary, .secondary { padding: 7px 14px; border-radius: 9px; min-height: 35px; font-size: 13px; white-space: nowrap }
  button:disabled { opacity: .5 }
  .anchors { padding-block: 19px }
  p.hint { margin: 9px 0 0 }
  ul { padding: 0; margin: 16px 0 0; list-style: none }
  li { border-top: 1px solid var(--border); padding: 15px 0 }
  li:last-child { padding-bottom: 0 }
  .pin { display: grid; place-items: center; width: 36px; height: 36px; border-radius: 10px; background: #f0f3f9; color: #637089; flex-shrink: 0 }
  .description { flex: 1 }
  strong { font-weight: 600 }
  .tag { border-radius: 5px; font-size: 12px; color: var(--blue); background: #eaf1ff; padding: 2px 7px }
  .pending-location { color: #546683; background: #f0f3f9 }
  .selected { background: #e5f7f1; color: #08664b }
  .metadata { margin-top: 5px; font-size: 12px }
  .metadata span + span { border-left: 1px solid var(--border); padding-left: 12px }
  .tools { gap: 4px; flex-wrap: wrap }
  .tools button { min-width: 33px; min-height: 33px; padding: 5px 7px; font-size: 13px; border-radius: 8px; gap: 5px }
  .icon, .local { color: var(--secondary) }
  .icon:hover:not(:disabled), .local:hover:not(:disabled) { background: #eef3ff; color: var(--blue) }
  .remove { color: #ad4037 }
  .remove:hover:not(:disabled) { background: #fff0ed }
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
    .status-row, li { padding-block: 11px }
    .anchors { padding-block: 13px }
    ul { margin-top: 10px }
  }
</style>
