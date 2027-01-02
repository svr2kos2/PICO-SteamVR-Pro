<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { showModal } from "./modal";
  import { msg } from "./i18n.ts";
  import type { GestureChange, GestureModule, GestureValues } from "./model";

  let { module, busy, error, edit, close }: {
    module: GestureModule;
    busy: boolean;
    error: string;
    edit: (change: GestureChange) => Promise<boolean>;
    close: () => void;
  } = $props();

  let dialog: HTMLDialogElement;
  const schema = $derived(module.settings ?? []);
  const grid = $derived(module.ui?.grid);
  const grouped = $derived(new Set(grid?.rows.flatMap(row => row.ids)));
  const rows = $derived(schema.filter(s => !grouped.has(s.id)));
  const names = $derived(new Map(schema.map(s => [s.id, s.name])));
  const defaults = () => Object.fromEntries(schema.map(s => [s.id, s.default]));
  const initial = untrack(() => ({ ...defaults(), ...module.values }));
  let draft = $state<GestureValues>({ ...initial });
  const changed = $derived(schema.some(s => draft[s.id] !== initial[s.id]));
  let failed = $state(false);
  async function save() {
    if (busy || !changed) return;
    failed = false;
    const values = Object.fromEntries(schema.filter(s => draft[s.id] !== s.default)
      .map(s => [s.id, draft[s.id]]));
    if (await edit({ command: "configure_gesture", args: { id: module.id, values } })) close();
    else failed = true;
  }
  onMount(() => showModal(dialog));
</script>

<dialog bind:this={dialog} aria-labelledby="settings-title"
  oncancel={(e) => { e.preventDefault(); if (!busy) close(); }}>
  <header>
    <h2 id="settings-title">{module.name} · {msg("settings")}</h2>
  </header>
  <div class="fields">
    {#if module.ui?.hint}<p>{module.ui.hint}</p>{/if}
    {#if grid}
      <div class="modes" style:--columns={grid.columns.length}>
        <span></span>
        {#each grid.columns as column}<span class="column">{column}</span>{/each}
        {#each grid.rows as row}
          <span>{row.name}</span>
          {#each row.ids as key}
            <button role="switch" aria-checked={!!draft[key]} disabled={busy}
              aria-label={names.get(key)} onclick={() => draft[key] = !draft[key]}>
              {grid.labels[draft[key] ? 1 : 0]}
            </button>
          {/each}
        {/each}
      </div>
    {/if}
    {#each rows as s, i (s.id)}
      {#if s.type === "bool"}
        <div class="row">
          <span id={"setting-" + i}>{s.name}</span>
          <button class="switch" role="switch" aria-checked={!!draft[s.id]} aria-labelledby={"setting-" + i}
            disabled={busy}
            onclick={() => draft[s.id] = !draft[s.id]}></button>
        </div>
      {:else}
        <label>
          <span class="row">{s.name}<output>{draft[s.id]}</output></span>
          <input type="range" min={s.min} max={s.max} disabled={busy} aria-label={s.name}
            step={s.type === "int" ? 1 : "any"} value={Number(draft[s.id])}
            oninput={(e) => {
              const value = e.currentTarget.valueAsNumber;
              const precision = Math.max(1, 3 - Math.ceil(Math.log10(s.max - s.min)));
              draft[s.id] = s.type === "int" || value === s.min || value === s.max ? value
                : Math.max(s.min, Math.min(s.max, Number(value.toFixed(precision))));
            }}/>
        </label>
      {/if}
    {/each}
  </div>
  {#if failed && error}<div class="notice" role="alert">{error}</div>{/if}
  <footer class="actions">
    <button class="link" disabled={busy} onclick={() => draft = defaults()}>{msg("restore_defaults")}</button>
    <button class="secondary" disabled={busy} onclick={close}>{msg("cancel")}</button>
    <button class="primary" disabled={busy || !changed} onclick={save}>{msg("apply")}</button>
  </footer>
</dialog>

<style>
  dialog { color: inherit; width: min(92vw, 460px); max-height: calc(100vh - 38px);
    border: none; border-radius: 18px; padding: 0; overflow: hidden; box-shadow: 0 16px 54px #12244f35 }
  dialog[open] { display: flex; flex-direction: column }
  header, .actions { padding: 16px 22px; margin: 0 }
  h2 { font-size: 16px; overflow-wrap: anywhere }
  p { overflow-wrap: anywhere; color: var(--secondary); font-size: 13px; line-height: 1.5; margin-top: 6px }
  .fields { overflow: auto; overscroll-behavior: contain; border-block: 1px solid var(--border); padding: 5px 22px }
  .row { display: flex; align-items: center; gap: 14px; justify-content: space-between; overflow-wrap: anywhere; min-height: 40px }
  .modes { display: grid; overflow-wrap: anywhere; grid-template-columns: minmax(0, 1.6fr) repeat(var(--columns), minmax(0, 1fr));
    gap: 6px 10px; align-items: center; padding: 6px 0 14px; border-bottom: 1px solid var(--border) }
  .modes .column { color: var(--secondary); font-size: 13px; text-align: center }
  .modes button { background: var(--subtle); border-radius: 8px; padding: 6px; font-size: 13px; justify-content: center }
  .modes button[aria-checked=true] { color: var(--blue-strong); background: var(--blue-bg) }
  .modes button:hover { box-shadow: inset 0 0 0 1px var(--blue) }
  label { display: block; padding-bottom: 6px }
  output { color: var(--blue-strong); font-variant-numeric: tabular-nums }
  input { width: 100%; accent-color: var(--blue); margin: 0; cursor: pointer }
  .actions .link { margin-right: auto; padding-inline: 0 }
  .actions button { min-height: 36px; padding-block: 7px }
</style>
