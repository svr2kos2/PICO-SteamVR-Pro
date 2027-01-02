<script lang="ts">
  import { showModal } from "./modal";
  import Diagnostic from "./Diagnostic.svelte";
  import { targetName } from "./gestureLabels";
  import { msg } from "./i18n.ts";
  import { onMount, untrack } from "svelte";
  import { CircleAlert } from "@lucide/svelte";
  import Help from "./Help.svelte";
  import {
    gestureKinds, type GestureChange, type GestureModule, type GestureOutput, type Gestures,
  } from "./model";

  let { gestures, module, output, sources, error, busy, edit, close }: {
    gestures: Gestures;
    module: GestureModule;
    output: GestureOutput;
    sources: Map<string, string>;
    error: string;
    busy: boolean;
    edit: (change: GestureChange) => Promise<boolean>;
    close: () => void;
  } = $props();

  let dialog: HTMLDialogElement;
  // Opening the dialog snapshots only the selected IDs. Status polls can update
  // tracking and the destination list without overwriting these local edits.
  let targets = $state(untrack(() => output.targets.slice()));
  let failed = $state(false);
  const changed = $derived(targets.length !== output.targets.length ||
    targets.some(t => !output.targets.includes(t)));
  const isSteam = (id: string) => id.startsWith("steamvr.");
  const scrollHint = $derived.by(() => {
    if (module.id !== "psvrp.middle" && module.id !== "psvrp.pinch") return null;
    if (output.id === "left_middle" || output.id === "left_pinch" || output.id === "left_movement")
      return { hand: msg("left"), action: msg("move") };
    if (output.id === "middle" || output.id === "pinch" || output.id === "movement")
      return { hand: msg("right"), action: msg("turn_rotate") };
    return null;
  });
  const groups = $derived.by(() => {
    const groups = new Map([
      [msg("steamvr_devices"), [] as Gestures["destinations"]],
      [msg("psvrp_actions"), [] as Gestures["destinations"]],
      [msg("module_inputs"), [] as Gestures["destinations"]],
    ]);
    for (const target of gestures.destinations) {
      if (!target.kinds.includes(output.kind) || target.id.startsWith("module:" + module.id + ":")) continue;
      const section = isSteam(target.id) ? msg("steamvr_devices") :
        target.id.startsWith("module:") ? msg("module_inputs") : msg("psvrp_actions");
      groups.get(section)!.push(target);
    }
    return [...groups].filter(([, group]) => group.length);
  });
  const steamCount = $derived(gestures.modules.reduce((sum, m) =>
    sum + m.outputs.reduce((n, o) => n + (m.id === module.id && o.id === output.id ? 0 : o.targets.filter(isSteam).length), 0),
  0) + targets.filter(isSteam).length);

  async function save() {
    if (!changed || busy) return;
    failed = false;
    const ok = await edit({
      command: "bind_gesture",
      args: { id: module.id, output: output.id, targets: targets.slice() },
    });
    if (ok) close();
    else failed = true;
  }

  onMount(() => {
    const element = dialog;
    const dismiss = showModal(element);
    // Keep focus on the choices instead of opening help as soon as the dialog appears.
    element.querySelector<HTMLInputElement>("input:enabled")?.focus({ preventScroll: true });
    return dismiss;
  });
</script>

<dialog bind:this={dialog} aria-labelledby="route-title"
  aria-describedby="route-description"
  oncancel={(e) => { e.preventDefault(); if (!busy) close(); }}>
  <div class="heading">
    <div class="title-line">
      <h2 id="route-title">{msg("choose_output_targets")}</h2>
      {#if scrollHint}
        <Help label={msg("stick_and_scrolling")} text={msg("map_0_middle_pinch_and_1_palm", scrollHint.hand, scrollHint.hand, scrollHint.hand, scrollHint.action)}/>
      {/if}
    </div>
    <p id="route-description">{module.name} · {output.name} · {gestureKinds[output.kind]}</p>
  </div>
  <div class="options">
    {#each groups as [section, group] (section)}
      <fieldset>
        <legend>{section}</legend>
        {#each group as target (target.id)}
          {const source = $derived(output.targets.includes(target.id) ? null : sources.get(target.id))}
          {const blocked = $derived(!targets.includes(target.id) &&
            (targets.length >= 12 || (isSteam(target.id) && steamCount >= 96)))}
          <label>
            <input type="checkbox" value={target.id} bind:group={targets}
              disabled={busy || !!source || blocked}/>
            <span>{targetName(target)}{#if source}<small>{msg("connected_to")} {source}</small>{/if}</span>
          </label>
        {/each}
      </fieldset>
    {:else}
      <p>{msg("no_compatible_targets")}</p>
    {/each}
  </div>
  {#if steamCount >= 96}
    <p class="limit">{msg("steamvr_limit_of_96_targets_reached")}</p>
  {/if}
  {#if failed && error}
    <div role="alert" class="notice"><CircleAlert size={17} /><Diagnostic raw={error} action={msg("gestures_unchanged_refresh")}/></div>
  {/if}
  <div class="actions">
    <button class="link" disabled={busy || !targets.length} onclick={() => targets = []}>{msg("clear")}</button>
    <small>{targets.length} / 12</small>
    <button class="secondary" disabled={busy} onclick={close}>{msg("cancel")}</button>
    <button class="primary" disabled={busy || !changed} onclick={save}>{msg("apply")}</button>
  </div>
</dialog>

<style>
  dialog {
    color: inherit; border: none; border-radius: 18px; padding: 0; overflow: hidden;
    width: min(92vw, 500px); max-height: calc(100vh - 38px); box-shadow: 0 16px 54px #12244f35;
  }
  dialog[open] { display: flex; flex-direction: column }
  .heading { padding: 19px 23px 14px; border-bottom: 1px solid var(--border) }
  p { overflow-wrap: anywhere; color: var(--secondary); line-height: 1.5; font-size: 13px; margin-top: 5px }
  .heading p, .notice { max-height: 14vh; overflow: auto }
  .options { padding: 14px 23px; overflow: auto; overscroll-behavior: contain }
  h2 { font-size: 16px }
  fieldset { min-width: 0; padding: 0; border: 0; margin: 0 }
  fieldset + fieldset { margin-top: 12px }
  legend { font-weight: 600; margin-bottom: 5px; color: var(--secondary); font-size: 13px }
  label { display: flex; align-items: center; gap: 10px; padding: 8px 10px; border-radius: 8px; cursor: pointer }
  label:has(input:checked) { background: var(--blue-bg); color: var(--blue-strong) }
  label:has(input:disabled) { color: var(--secondary); cursor: default }
  label:hover:has(input:enabled) { background: light-dark(#e5efff, #304d74) }
  label span { min-width: 0; overflow-wrap: anywhere }
  input { width: 16px; height: 16px; margin: 0; flex-shrink: 0; cursor: inherit; accent-color: var(--blue) }
  small { color: var(--secondary); display: block; font-size: 12px }
  .limit { padding: 0 23px 12px }
  .notice { flex-shrink: 0; margin: 0 22px 12px }
  .actions { margin: 0; padding: 14px 23px; border-top: 1px solid var(--border) }
  .actions .link { padding-inline: 0 }
  .actions small { margin-right: auto; font-variant-numeric: tabular-nums }
  .actions button { min-height: 36px; padding-block: 7px }
  @media (max-height: 540px) {
    .heading, .options, .actions { padding-block: 10px }
    fieldset + fieldset { margin-top: 8px }
    label { padding-block: 6px }
  }
</style>
