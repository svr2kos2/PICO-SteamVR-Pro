<script lang="ts">
  import { Axis3d, CircleAlert, FileInput, LoaderCircle, LocateFixed, MapPin, MapPinCheck, Pencil, Plus, Trash2, View } from "@lucide/svelte";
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
  const warning = $derived(["blocked", "error", "conflict"].includes(phase));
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
  const previewNote = "预览会暂停串流，SteamVR 将继续运行。在头显中退出预览后会自动恢复串流。";
  const noHeadsetDelete = $derived(canEditAnchors && visible > 0 && !anchors.some(canDelete));
  const activeAnchor = $derived(!cached && current?.source === "anchor" ? anchors.find(a => a.selected) : undefined);
  const anchorGuide = $derived.by(() => {
    const storage = "添加、绑定或更新锚点时，将当前变换和位姿有效的基站记录保存到头显。下次定位到锚点后可自动恢复对齐。";
    if (cached) return { text: "", help: "当前显示上次同步到这台电脑的锚点。连接头显并完成同步后可编辑。" };
    if (!live) return { text: alignment.enabled && !privateMode ? "连接头显后同步" : "开启空间对齐后可用", help: storage };
    if (!ready) return { text: catalogNote || (syncing ? "" : "等待头显同步锚点"), help: "同步完成前也可以校准或导入。旧版头显客户端请更新后重连。" };
    if (manual) return { text: "本次操作结束后可保存", help: storage };
    if (manageable && !canAdd && !alignment.valid_stations) {
      return { text: "保存锚点需要至少一台基站的有效位姿", help: "请打开手柄或 Tracker，放到基站能看到的位置。" };
    }
    if (!canAdd && !anchors.some(canUpdate)) return { text: !working && !anchors.length ? "头显中暂无锚点" : "", help: storage };
    return { text: "使用当前变换", help: storage };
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
        <h2 id="alignment-label">空间对齐</h2>
        <Help label="空间对齐" text="开启后可手动多点校准或导入变换。头显锚点可自动恢复对齐，未授权锚点也能校准。关闭后撤销偏移并停止同步，独立的 OpenHouse 地图保持不变。旧版头显应用需更新后才能实时切换。"/>
        {#if alignment.enabled && !privateMode}
          <span class={["badge", { online: alignment.applied, warning }]} role="status">
            {#if warning}<CircleAlert size={16}/>
            {:else if working && phase !== "active"}<LoaderCircle class="spin" size={16}/>
            {:else}<i class="dot"></i>{/if}
            {alignmentPhases[phase] ?? "状态未知"}
          </span>
        {/if}
        {#if steamVrRunning && !privateMode && alignment.station_source === "openhouse"}
          <span class="tag" title="本次使用 PSVRP 独立的 OpenHouse 房间地图。首次校准请在此会话中完成。">OpenHouse</span>
        {/if}
      </div>
      <div id="alignment-note" class={{ warning }} role={warning ? "alert" : "status"}>
        {#if privateMode}
          <p>私有 SteamVR 实例不支持空间对齐</p>
        {:else if !alignment.enabled}
          {#if alignment.message}<p class="warning">{alignment.message}</p>{/if}
        {:else}
          {#if locked}
            <p>当前操作结束后可切换</p>
          {/if}
          {#if alignment.message && !manual && !catalogNote}
            <p>{alignment.message}</p>
          {/if}
          {#if !cached && (alignment.position_error_mm != null || alignment.angle_error_deg != null)}
            <p class="difference">
              锚点间偏差
              {#if alignment.position_error_mm != null}<b>{alignment.position_error_mm.toFixed(1)} mm</b>{/if}
              {#if alignment.angle_error_deg != null}<b>{alignment.angle_error_deg.toFixed(2)}°</b>{/if}
            </p>
          {/if}
        {/if}
      </div>
    </div>
    {#if ready && !syncing && alignment.can_cancel}
      <button class="secondary" disabled={busy}
        onclick={() => edit({ command: "alignment_action", args: { action: "cancel" } })}>取消操作</button>
    {/if}
    <button class="switch" role="switch" aria-labelledby="alignment-label"
      aria-describedby="alignment-note" aria-checked={alignment.enabled}
      disabled={busy || locked || (privateMode && !alignment.enabled)}
      onclick={() => edit({ command: "set_alignment", args: { enabled: !alignment.enabled } })}></button>
  </div>
  {#if error && !dialog && !manual}
    <div class="notice" role="alert"><CircleAlert size={17}/>{error}</div>
  {/if}

  {#if live}
    <section class="transform" aria-labelledby="transform-title">
      <div class="list-heading">
        <div class="line">
          <div class="card-title">
            <span class="tile"><Axis3d size={17}/></span>
            <h3 id="transform-title">当前变换</h3>
            <Help label="当前变换" text="本次会话从 Lighthouse 到 PICO 的变换，已计入调平补偿。旋转按偏航、俯仰、滚转（Y、X、Z）显示。导入会读取 Space Calibrator 已保存的静态档案并立即应用，不修改锚点。"/>
          </div>
          {#if current}
            <span class="tag" title={activeAnchor?.name || undefined}>{transformSources[current.source]}{activeAnchor ? " · " + (activeAnchor.name || activeAnchor.anchor) : ""}</span>
          {:else}
            <span class="counts">等待定位</span>
          {/if}
        </div>
        <button class="secondary" disabled={busy || !!manual || !alignment.can_import}
          title="读取静态档案并应用到本次会话。请放稳已定位的手柄或 Tracker，以核对外部偏移。"
          onclick={() => edit({ command: "manual_calibration", args: { change: { action: "import" } } })}>
          <FileInput size={16}/>导入 Space Calibrator
        </button>
      </div>
      {#if current}
        <div class="matrix"><PoseRow source="当前变换" matrix={current.transform} components/></div>
        {#if current.external}
          <p class="warning title-line">本次保持外部偏移不变，下次按锚点恢复前请先撤销。
            <Help label="外部偏移" text="当前变换已包含外部工具施加的偏移。保存锚点会记录完整结果，下次使用锚点前请撤销外部偏移，避免重复应用。"/>
          </p>
        {/if}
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
          <h3 id="anchors-title" tabindex="-1">空间锚点</h3>
          <Help label="空间锚点" text={anchorGuide.help}/>
        </div>
        {#if cached}
          <span class="tag pending-location">上次同步 · 只读</span>
          <span class="counts">共 {anchors.length} 个 · 已绑定 {alignment.saved}</span>
        {:else if ready}
          <span class="counts">共 {anchors.length} 个 · 已绑定 {alignment.saved} · 已定位 {visible}</span>
        {/if}
      </div>
      <button class="primary" disabled={busy || !canAdd}
        onclick={() => edit({ command: "alignment_action", args: { action: "add" } })}>
        <Plus size={17}/>添加锚点
      </button>
    </div>
    {#if anchorGuide.text}<p class={["hint", { warning: catalogNote && alignment.phase === "error" }]}>{anchorGuide.text}</p>{/if}
    {#if noHeadsetDelete}
      <p class="hint" title="旧版头显客户端请更新后重连。">暂时无法从头显删除锚点</p>
    {/if}
    {#if anchors.some(canPreview)}
      <p class="hint" id="anchor-preview-note" title={previewNote}>预览会暂停串流，退出预览后自动恢复</p>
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
                  <strong>{item.name || "锚点 " + item.anchor}</strong>
                  {#if item === activeAnchor}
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
                    onclick={() => dialog = { action: "update", anchor: item, source: current?.source, activeTarget: activeAnchor?.target }}>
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
  .matrix { margin-top: 10px; border-radius: 9px; background: #f5f8ff; font-variant-numeric: tabular-nums; overflow: auto }
  .metadata, .counts, .difference { font-size: 13px; color: var(--secondary); font-variant-numeric: tabular-nums }
  .difference b { color: #273a5b; margin-left: 4px; white-space: nowrap }
  .badge { color: #314460; font-weight: 600; font-size: 14px }
  .badge.warning, p.warning, .warning :is(p, b), p.row-warning { color: #965208 }
  .primary, .secondary { padding: 7px 14px; border-radius: 9px; min-height: 35px; font-size: 13px; white-space: nowrap }
  button:disabled { opacity: .5 }
  p.hint { margin: 6px 0 0 }
  ul { padding: 0; margin: 12px 0 0; list-style: none }
  li { border-top: 1px solid var(--border); padding: 12px 0 }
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
    .alignment > :global(section) { padding-block: 12px }
    li { padding-block: 11px }
    ul { margin-top: 10px }
  }
</style>
