<script lang="ts">
  import { showModal } from "./modal";
  import Diagnostic from "./Diagnostic.svelte";
  import { msg } from "./i18n.ts";
  import { onMount, tick } from "svelte";
  import { CircleAlert, MapPin } from "@lucide/svelte";
  import type { AlignmentChange, SpatialAnchor } from "./model";

  let { action, anchor, busy, error, edit, close }: {
    action: "rename" | "update" | "forget" | "delete";
    anchor: SpatialAnchor;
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
    rename: [msg("rename_anchor"), msg("save_name")],
    update: anchor.saved ? [msg("update_anchor"), msg("confirm_update")] : [msg("link_alignment"), msg("confirm_link")],
    forget: [msg("unlink"), msg("confirm_unlink")],
    delete: [msg("delete_anchor"), msg("confirm_deletion")],
  }[action]);

  onMount(() => {
    const element = dialog;
    draft = anchor.name;
    const dismiss = showModal(element);
    if (action === "rename") void tick().then(() => element.querySelector("input")?.select());
    return dismiss;
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy || invalid) return;
    const target = anchor.target;
    failed = false;
    const ok = await edit({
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
    <div class="card-title">
      <span class="tile"><MapPin size={18}/></span>
      <h2 id="anchor-dialog-title">{labels[0]}</h2>
    </div>
    <p class="identity">{anchor.name}{anchor.name ? " · " : ""}{anchor.anchor}</p>
    {#if action === "rename"}
      <label for="anchor-name">{msg("anchor_name")}</label>
      <input id="anchor-name" bind:value={draft} disabled={busy}
        aria-describedby="anchor-dialog-note" aria-invalid={invalid} autocomplete="off" placeholder={msg("living_room_window")}/>
      <p id="anchor-dialog-note" class={{ invalid }}>{msg("1_64_characters_no_control_codes")}</p>
    {:else}
      <p id="anchor-dialog-note">
        {#if action === "delete"}
          {#if anchor.saved}
            {msg("permanently_delete_this_headset_anchor_name_and")}
          {:else}
            {msg("permanently_delete_this_unlinked_anchor_from_the")}
          {/if}
        {:else if action === "forget"}
          {msg("clear_the_name_calibration_and_station_records")}
        {:else}
          {#if anchor.saved}{msg("replace_alignment_and_station_records_for_this")}{/if}
          {msg("save_current_transform_and_valid_station_poses")}
        {/if}
      </p>
    {/if}
    {#if failed && error}
      <div class="notice" role="alert"><CircleAlert size={17}/><Diagnostic raw={error} action={msg("alignment_incomplete_refresh")}/></div>
    {/if}
    <div class="actions">
      <button class="secondary" type="button" disabled={busy} onclick={close}>{msg("cancel")}</button>
      <button class={["primary", { deleting }]} type="submit" disabled={busy || invalid}>
        {labels[1]}
      </button>
    </div>
  </form>
</dialog>

<style>
  dialog {
    border: 1px solid var(--border); border-radius: 16px; color: inherit; padding: 20px;
    width: min(410px, calc(100vw - 56px)); box-shadow: 0 20px 65px #10265030;
    overflow-wrap: anywhere;
  }
  dialog::backdrop { background: #10265066 }
  h2 { font-size: 16px }
  p { line-height: 1.65; margin-top: 12px }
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
