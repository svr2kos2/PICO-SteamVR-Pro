<script lang="ts">
  import { onMount, tick } from "svelte";
  import { CircleAlert } from "@lucide/svelte";
  import { calibrationHint, type AlignmentChange, type SpatialAnchor } from "./model";

  let { action, anchor, useCurrent, manualId, external, busy, error, edit, close }: {
    action: "rename" | "update" | "forget" | "delete";
    anchor: SpatialAnchor;
    useCurrent: boolean;
    manualId?: number;
    external?: boolean;
    busy: boolean;
    error: string;
    edit: (change: AlignmentChange) => Promise<boolean>;
    close: () => void;
  } = $props();

  let dialog: HTMLDialogElement;
  let draft = $state("");
  let failed = $state(false);
  const invalid = $derived(action === "rename" &&
    (!draft.trim() || Array.from(draft.trim()).length > 64 || /\p{Cc}/u.test(draft)));
  const deleting = $derived(action === "forget" || action === "delete");
  const labels = $derived({
    rename: ["重命名锚点", "保存名称"],
    update: anchor.saved ? ["更新锚点", "确认更新"] : ["绑定对齐", "确认绑定"],
    forget: ["解除绑定", "确认解除绑定"],
    delete: ["删除锚点", "确认删除锚点"],
  }[action]);

  onMount(() => {
    const element = dialog;
    draft = anchor.name;
    element.showModal();
    if (action === "rename") void tick().then(() => element.querySelector("input")?.select());
    return () => element.close();
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy || invalid) return;
    const target = anchor.target;
    failed = false;
    const ok = await edit(action === "update" && manualId !== undefined ? {
      command: "manual_calibration",
      args: { change: { action: "save", id: manualId, target } },
    } : {
      command: "alignment_action",
      args: action === "rename" ? { action, target, name: draft.trim() } : { action, target },
    });
    if (ok) close();
    else failed = true;
  }
</script>

<dialog bind:this={dialog} aria-labelledby="anchor-dialog-title" aria-describedby="anchor-dialog-note"
  oncancel={e => { e.preventDefault(); if (!busy) close(); }}>
  <form onsubmit={submit}>
    <h2 id="anchor-dialog-title">{labels[0]}</h2>
    <p class="identity">{anchor.name}{anchor.name ? " · " : ""}{anchor.anchor}</p>
    {#if action === "rename"}
      <label for="anchor-name">锚点名称</label>
      <input id="anchor-name" bind:value={draft} disabled={busy}
        aria-describedby="anchor-dialog-note" aria-invalid={invalid} autocomplete="off" placeholder="例如，客厅靠窗处"/>
      <p id="anchor-dialog-note" class={{ invalid }}>名称限 1 至 64 个字符，不能包含控制字符。</p>
    {:else}
      <p id="anchor-dialog-note">
        {#if action === "delete"}
          {#if anchor.saved}
            将永久删除头显中的空间锚点、名称和校准数据。若房间内没有其他可用锚点，需要重新校准并添加锚点。
          {:else}
            将永久删除头显中的空间锚点。此锚点尚未绑定对齐，删除后无法恢复。
          {/if}
        {:else if action === "forget"}
          将清除头显中此锚点的名称、校准数据和基站记录。空间锚点本身会保留，之后可重新绑定。
        {:else}
          {#if anchor.saved}将替换此锚点的对齐和基站记录。{/if}
          {#if manualId !== undefined}将使用手动拟合结果并结束校准。
            {#if external}保存后请先撤销外部偏移，再恢复自动对齐。{/if}
          {:else if useCurrent}将使用当前对齐。{/if}
          仅保存当前位姿有效的基站，记录其相对于此锚点的位置和朝向。
          {#if !useCurrent && manualId === undefined}{calibrationHint}{/if}
        {/if}
      </p>
    {/if}
    {#if failed && error}
      <div class="notice" role="alert"><CircleAlert size={17}/>{error}</div>
    {/if}
    <div class="actions">
      <button class="secondary" type="button" disabled={busy} onclick={close}>取消</button>
      <button class={["primary", { deleting }]} type="submit" disabled={busy || invalid}>
        {labels[1]}
      </button>
    </div>
  </form>
</dialog>

<style>
  dialog {
    border: 1px solid var(--border); border-radius: 17px; color: inherit; padding: 24px;
    width: min(410px, calc(100vw - 56px)); box-shadow: 0 20px 65px #10265030;
    overflow-wrap: anywhere;
  }
  dialog::backdrop { background: #10265066 }
  p { line-height: 1.65; margin-top: 15px }
  .identity, input + p { font-size: 13px; margin-top: 7px; color: var(--secondary) }
  label { display: block; margin: 18px 0 7px; font-weight: 600 }
  input { border: 1px solid #c9d2e2; border-radius: 8px; padding: 10px; width: 100%; color: inherit; font: inherit }
  input:focus { outline: solid 2px #6ca6ff; outline-offset: 1px }
  p.invalid { color: #a43832 }
  .notice { margin: 15px 0 0 }
  .actions button { min-height: 36px; font-size: 13px; padding: 8px 15px }
  .deleting { background: #ba3d36 }
  .deleting:hover:not(:disabled) { background: #9b2f2a }
</style>
