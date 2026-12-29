<script lang="ts">
  import { ChevronDown, CircleAlert, Crosshair, FileUp, Gamepad2, RotateCcw, Trash2 } from "@lucide/svelte";
  import {
    currentFusionSources, fusionNote, fusionOptions, gestureKinds, type DialChange, type GestureChange, type Snapshot,
  } from "./model";
  import GestureTargets from "./GestureTargets.svelte";
  import DialSettings from "./DialSettings.svelte";

  let { core, busy, error, edit, dialError, showSection, fusionError, setFusion }: {
    core: Snapshot;
    busy: boolean;
    error: string;
    dialError: string;
    showSection: (section: "passthrough") => void;
    fusionError: string;
    setFusion: (preset?: string) => Promise<void>;
    edit: (change: GestureChange | DialChange) => Promise<boolean>;
  } = $props();

  const stream = $derived(core.phase === "streaming" ? core.stream : null);
  const fusion = $derived(fusionNote(core));
  const presets = $derived(fusionOptions(core));
  const activeInputs = $derived(currentFusionSources(core));
  const modules = $derived(core.gestures?.modules ?? []);
  const names = $derived(new Map(core.gestures?.destinations.map(d => [d.id, d.name])));
  const sources = $derived.by(() => {
    const ports = new Map<string, string>();
    for (const m of modules) {
      for (const output of m.outputs) {
        for (const target of output.targets) {
          if (target.startsWith("module:")) ports.set(target, m.name + " · " + output.name);
        }
      }
    }
    return ports;
  });
  let confirming = $state<{ remove: string } | "reset" | null>(null);
  let editing = $state<{ id: string; output: string } | null>(null);
  const selected = $derived(modules.find(m => m.id === editing?.id));
  const output = $derived(selected?.outputs.find(o => o.id === editing?.output));
</script>

<div class="settings-card tracking">
  <span class="tile"><Crosshair size={23} /></span>
  <div>
    <div class="tracking-title">
      <h2>手部与眼动</h2>
      <div class="signals">
        {#if stream}
          {#each ["左手", "右手"] as hand, side}
            {const active = $derived(stream.hands_enabled && stream.hands_active[side])}
            <span class={["badge", { online: active }]}><i class="dot"></i>{hand}{active ? "已追踪" : "未追踪"}</span>
          {/each}
          <span class={["badge", { online: stream.gaze_active }]}><i class="dot"></i>{stream.gaze_active ? "眼动已就绪" : "暂无眼动数据"}</span>
        {:else}
          <span class="badge"><i class="dot"></i>等待串流</span>
        {/if}
      </div>
    </div>
    <p>每项输出可发送给多个目标。选好 SteamVR 设备后，可在 SteamVR Input 中为各应用改绑动作。</p>
    {#if stream && (!stream.hands_enabled || !stream.gaze_active)}
      <p>请在头显上允许手部追踪和眼动追踪。更改权限后重新连接。</p>
    {/if}
  </div>
</div>

{#if core.fusion_preset !== undefined || core.index_fusion !== undefined}
  <div class="settings-card tracking">
    <span class="tile"><Gamepad2 size={23}/></span>
    <div>
      <div class="tracking-title">
        <h3 id="fusion-label">手柄自动融合</h3>
        {#if core.fusion_preset !== undefined}
          <div class="preset">
            <select aria-labelledby="fusion-label" aria-describedby="fusion-note" value={core.fusion_preset}
              disabled={busy || (core.private_steamvr && core.fusion_preset === "off")}
              onchange={(e) => {
                const next = e.currentTarget.value;
                // Keep the last saved value visible until the core confirms the change.
                e.currentTarget.value = core.fusion_preset ?? "";
                if (next !== core.fusion_preset) void setFusion(next);
              }}>
              {#each presets.names as [id, name] (id)}
                <option value={id} disabled={(core.private_steamvr && id !== "off") || (presets.unavailable && id === core.fusion_preset)}>{name}</option>
              {/each}
            </select>
            <ChevronDown size={15}/>
          </div>
        {:else}
          <button class="switch" role="switch" aria-labelledby="fusion-label" aria-describedby="fusion-note"
            aria-checked={core.index_fusion} disabled={busy || (core.private_steamvr && !core.index_fusion)}
            onclick={() => setFusion()}></button>
        {/if}
      </div>
      <div id="fusion-note">
        {#if core.fusion_preset !== undefined}
          {#if presets.unavailable}
            <p role="status">已保存的预设在本机不可用，请改选「自动识别」或「关闭」。</p>
          {/if}
          <p>首次打开即可选择本机的 Lighthouse 手柄预设，选定后只匹配该型号。选择「自动识别」时会优先使用预设，再学习未知手柄的输入。</p>
          <p>请在 SteamVR 个人环境中开启 PICO 手追。手柄配对且能确定左右手后，才会自动切换。每次会话只支持一种型号。</p>
        {:else}
          <p>在 SteamVR 个人环境中开启 PICO 手追后，左右手可分别在手追与兼容的 Lighthouse 手柄之间自动切换。每次会话只支持一种手柄型号。</p>
          <p>Index 1.0 优先使用内置配置。其他手柄首次正常注册时，系统会学习它的输入。完整匹配后，下次启动 SteamVR 时启用融合。部分型号不兼容，会保留普通输入。</p>
        {/if}
        {#if core.fusion_preset !== undefined ? core.fusion_preset !== "off" : core.index_fusion}
          <p>在 Dashboard 拿起手柄可接管激光，放下后同侧恢复视线瞄准。扣扳机或捏合食指可换手并点击，拖动时先松开再换手。</p>
        {/if}
        {#if core.private_steamvr}
          <p>请先在「设置」关闭私有 SteamVR 实例。</p>
        {:else}
          <p>更改在下次启动 SteamVR 时生效，不影响空间对齐设置。</p>
        {/if}
        {#if fusion}<p role="status">{fusion}</p>{/if}
        {#if activeInputs.length}
          <div class="signals fusion-sources" role="status" aria-label="当前输入来源">
            <span>当前输入</span>
            {#each activeInputs as input (input.hand)}
              <span class={["badge", { online: input.tracked }]}>
                <i class="dot"></i>{input.hand} · {input.source}
              </span>
            {/each}
          </div>
        {/if}
      </div>
      {#if fusionError}
        <div class="notice" role="alert"><CircleAlert size={17}/>{fusionError}</div>
      {/if}
    </div>
  </div>
{/if}

{#if core.dial && core.capture}
  <DialSettings dial={core.dial} capture={core.capture} passthrough={core.passthrough}
    setup={core.headset_setup} input={stream?.headset_input} streaming={!!stream} {busy} {edit} {showSection} error={dialError} />
{/if}

<div class="toolbar">
  <h2>手势模块</h2>
  {#if core.gestures}
    <button class="link" disabled={busy} onclick={() => confirming = "reset"}>
      <RotateCcw size={15}/>恢复默认
    </button>
    <button class="primary" disabled={busy} onclick={() => {
      confirming = null;
      edit({ command: "import_gesture" });
    }}><FileUp size={16}/>导入模块</button>
  {/if}
</div>

{#if (error && !editing) || core.gestures?.error || !core.gestures}
  <div class="notice" role="alert">
    <CircleAlert size={17}/>{error || core.gestures?.error || "当前核心不支持手势模块，请更新桌面程序。"}
  </div>
{/if}
{#if core.gestures?.restart_required}
  <div class="notice" role="status"><CircleAlert size={17}/>SteamVR 输入设备的配置已更改。退出游戏后，在概览页停止串流，再开启服务并连接头显。SteamVR 会自动重启。</div>
{/if}
{#if confirming === "reset"}
  <div class="notice confirm">
    <span>恢复预装模块和默认目标？已导入的模块会保留，清空其绑定并停用。</span>
    <button disabled={busy} onclick={() => confirming = null}>取消</button>
    <button class="link" disabled={busy} onclick={() => {
      confirming = null;
      edit({ command: "reset_gestures" });
    }}>确认恢复</button>
  </div>
{/if}

{#each modules as gesture (gesture.id)}
  <section class="settings-card module" aria-label={gesture.name}>
    <div class="module-top">
      <h3>{gesture.name}</h3>
      <span class="source">{gesture.builtin ? "预装" : "导入"}</span>
      {#if !gesture.builtin}
        <span class="identifier">{gesture.id}</span>
        <button class="remove" aria-label={"移除" + gesture.name} disabled={busy}
          onclick={() => confirming = { remove: gesture.id }}><Trash2 size={15}/>移除</button>
      {/if}
      <button class="switch" role="switch" aria-label={"启用" + gesture.name}
        aria-checked={gesture.enabled} disabled={busy} onclick={() => {
          confirming = null;
          edit({ command: "enable_gesture", args: { id: gesture.id, enabled: !gesture.enabled } });
        }}></button>
    </div>
    {#if gesture.error}
      <div class="notice" role="alert"><CircleAlert size={17}/>{gesture.error}</div>
    {/if}
    {#if confirming && confirming !== "reset" && confirming.remove === gesture.id}
      <div class="notice confirm">
        <span>移除此模块和它的绑定？原始文件不受影响。</span>
        <button disabled={busy} onclick={() => confirming = null}>取消</button>
        <button class="danger" disabled={busy} onclick={() => {
          confirming = null;
          edit({ command: "remove_gesture", args: { id: gesture.id } });
        }}>确认移除</button>
      </div>
    {/if}
    {#if gesture.id === "psvrp.index"}
      <p>在 Dashboard 看向目标，左右手都能捏合拇指和食指来点击。捏住并移动手掌可拖动，松开后再换手。</p>
    {:else if gesture.id === "psvrp.swipes"}
      <p>左手伸直食指和中指，收起无名指和小指。默认掌心朝下下滑打开 Dashboard，掌心朝上上滑关闭。</p>
    {:else if gesture.id === "psvrp.middle"}
      <p>左右手各有一个虚拟摇杆。伸直食指，捏合拇指和中指。在 Dashboard 中，捏合可锁定光标，移动手掌可连续滚动。</p>
      <p>以捏合时的掌心位置为摇杆中心。下移或前伸为前推，上移或后收为后拉，左右同向，松手回中。</p>
      <p>VRChat 默认用左手移动（Move）、右手转向（Turn，动作名 Rotate）。融合侧沿用实体手柄的游戏绑定。</p>
    {/if}
    {#each gesture.inputs as input (input.id)}
      <div class="input-port">
        <span class="kind">输入 · {gestureKinds[input.kind]}</span>
        <span class="name">{input.name}</span>
        <span class="origin">{sources.get("module:" + gesture.id + ":" + input.id) ?? "未连接"}</span>
      </div>
    {/each}
    {#each gesture.outputs as output (output.id)}
      {const active = $derived(!!stream?.hands_enabled && gesture.enabled && !gesture.error && output.active)}
      <div class="output">
        <span class="kind">输出 · {gestureKinds[output.kind]}</span>
        <span class="name">{output.name}</span>
        <span class={["badge", { online: active }]}><i class="dot"></i>
          {active ? (output.kind === "button" ? "已触发" : output.value.toFixed(2)) :
            gesture.error ? "已暂停" : gesture.enabled ? "待触发" : "已停用"}
        </span>
        <button class="targets" aria-haspopup="dialog"
          aria-label={gesture.name + " · " + output.name + " 的目标"} disabled={busy}
          onclick={() => {
            confirming = null;
            editing = { id: gesture.id, output: output.id };
          }}>
          {#each output.targets as target (target)}
            <span>{names.get(target) ?? target}</span>
          {:else}
            <span class="empty">未绑定</span>
          {/each}
          <ChevronDown size={15} />
        </button>
      </div>
    {/each}
  </section>
{/each}

{#if core.gestures}
  <div class="notes">
    <p>导入的 .wasm 模块默认停用。点击输出右侧的目标，选择兼容的设备、功能或模块输入，再启用模块。</p>
  </div>
  {#if selected && output}
    <GestureTargets gestures={core.gestures} module={selected} {output} {sources} {error} {busy} {edit}
      close={() => editing = null} />
  {/if}
{/if}

<style>
  .tracking, .tracking-title, .signals, .module-top, .toolbar {
    display: flex; align-items: center; gap: 12px;
  }
  .tracking, .module { padding: 16px clamp(18px, 2.6vw, 30px) }
  .tracking { gap: 16px }
  .tracking > div { flex: 1; min-width: 0 }
  .preset { position: relative; width: min(220px, 100%); min-width: 0 }
  .preset select {
    appearance: none; width: 100%; padding: 8px 34px 8px 12px; font-size: 14px;
    background: white; border: 1px solid #c9d2e2; border-radius: 9px; text-overflow: ellipsis;
  }
  .preset select:disabled { background: #f5f7fa; color: var(--secondary) }
  .preset :global(svg) { position: absolute; right: 12px; top: 50%; transform: translateY(-50%); pointer-events: none }
  .tracking-title { flex-wrap: wrap; row-gap: 5px; justify-content: space-between }
  .tracking-title h2 { font-size: 16px }
  .signals { gap: 16px; flex-wrap: wrap }
  .fusion-sources { gap: 6px 14px; margin-top: 9px; font-size: 13px }
  .fusion-sources .badge { white-space: normal }
  .fusion-sources .dot { flex-shrink: 0 }
  .toolbar { margin: 20px 0 12px; gap: 18px }
  .toolbar h2 { margin-right: auto }
  .toolbar .primary { border-radius: 9px; padding: 8px 14px }
  .toolbar button:disabled, .remove:disabled, .targets:disabled { opacity: .55 }
  .module + .module { margin-top: 12px }
  .module-top { gap: 9px }
  .module-top h3, .identifier, .name { overflow-wrap: anywhere; min-width: 0 }
  .source, .kind { font-size: 12px; color: var(--secondary); flex-shrink: 0 }
  .identifier { font-size: 12px; color: var(--secondary) }
  .remove { margin-left: auto; flex-shrink: 0; font-size: 13px; color: var(--secondary); gap: 5px }
  .remove:hover, .danger { color: #ae3e29 }
  .remove + .switch { margin-left: 8px }
  .module .notice { margin: 10px 0 0 }
  .confirm span { margin-right: auto }
  .confirm button { flex-shrink: 0 }
  .output, .input-port {
    display: grid; grid-template-columns: 78px minmax(0, 1fr) 68px min(45%, 300px);
    align-items: center; gap: 12px; padding: 8px 0;
  }
  .origin { grid-column: span 2; text-align: right; color: var(--secondary); font-size: 13px; overflow-wrap: anywhere }
  :is(.output, .input-port):last-child { padding-bottom: 0 }
  :is(.output, .input-port) + :is(.output, .input-port) { border-top: 1px solid var(--border) }
  .badge { font-variant-numeric: tabular-nums }
  .targets {
    border: 1px solid #c9d2e2; border-radius: 9px; position: relative;
    min-height: 34px; padding: 5px 32px 5px 6px; font-size: 13px;
    flex-wrap: wrap; justify-content: flex-start; gap: 4px; text-align: left;
  }
  .targets span { padding: 2px 7px; color: #264d9a; background: #edf3ff; border-radius: 5px; overflow-wrap: anywhere }
  .targets .empty { color: var(--secondary); background: transparent }
  .targets:hover:not(:disabled) { border-color: #7596e9 }
  .targets :global(svg) { position: absolute; right: 10px; color: var(--secondary) }
  .notes { color: var(--secondary); font-size: 13px; margin-top: 13px; line-height: 1.65 }
  @media (max-width: 720px) {
    .tracking .tile { display: none }
    .signals { gap: 9px }
    .identifier { display: none }
    .output { gap: 8px }
  }
  @media (max-height: 700px) {
    .tracking, .module { padding-block: 12px }
    .toolbar { margin: 14px 0 10px }
  }
</style>
