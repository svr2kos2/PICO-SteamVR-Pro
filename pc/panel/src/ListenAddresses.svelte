<script lang="ts">
  import { Check, ChevronDown, Copy, Network } from "@lucide/svelte";
  import { onDestroy } from "svelte";
  import { msg } from "./i18n.ts";
  import type { Network as NetworkState } from "./model.ts";

  let { network, port }: { network: NetworkState; port: number } = $props();
  const rows = $derived(network.adapters
    .filter(a => !network.active || a.id === network.active.id)
    .flatMap(a => a.addresses.map(ip => ({ name: a.name, address: ip + ":" + port }))));
  let copied = $state("");
  let failed = $state(false);
  let timer: number;
  onDestroy(() => window.clearTimeout(timer));

  async function copy(address: string) {
    try {
      await navigator.clipboard.writeText(address);
      copied = address;
      failed = false;
    } catch {
      copied = "";
      failed = true;
    }
    window.clearTimeout(timer);
    timer = window.setTimeout(() => { copied = ""; failed = false; }, 2200);
  }
</script>

{#snippet copyButton(address: string)}
  <button aria-label={msg("copy_address", address)} data-tooltip={copied === address ? msg("address_copied") : msg("copy_address", address)}
    onclick={() => copy(address)}>
    {#if copied === address}<Check size={16} color="var(--success)" />{:else}<Copy size={15} />{/if}
  </button>
{/snippet}

{#if rows.length > 1}
  <details>
    <summary><Network size={16}/>{msg("pc_addresses", rows.length)}<strong>{rows[0].address}</strong><ChevronDown size={16}/></summary>
    <ul>
      {#each rows as row}
        <li><span>{row.name}</span><strong>{row.address}</strong>{@render copyButton(row.address)}</li>
      {/each}
    </ul>
  </details>
{:else if rows.length === 1}
  <div class="single"><Network size={16}/><span>{msg("pc_address")}</span><strong>{rows[0].address}</strong>{@render copyButton(rows[0].address)}</div>
{:else if network.active}
  <span class="warning" role="status">{msg("waiting_interface", network.active.name)}</span>
{:else}
  <span class="warning" role="status">{msg("no_lan_address")}</span>
{/if}
{#if failed}<span role="alert" class="warning">{msg("address_copy_failed")}</span>{/if}

<style>
  details { max-width: min(430px, 88cqi); margin: auto }
  summary, .single, li { display: flex; align-items: center; gap: 9px; justify-content: center }
  summary { cursor: pointer; border-radius: 8px; padding: 5px 10px; list-style: none }
  summary strong { user-select: none }
  summary:hover, button:hover { color: var(--blue); background: var(--blue-bg) }
  details[open] summary :global(svg:last-child) { transform: rotate(180deg) }
  ul { padding: 4px 12px; margin: 6px 0 0; border: 1px solid var(--border); border-radius: 12px;
    background: var(--surface); max-height: min(185px, 26vh); overflow: auto }
  li { padding: 4px 0 }
  li + li { border-top: 1px solid var(--divider) }
  li span { flex: 1; text-align: left; overflow-wrap: anywhere }
  strong { font-weight: 600; color: var(--strong); user-select: all; font-variant-numeric: tabular-nums; white-space: nowrap }
  button { width: 28px; height: 28px; border-radius: 6px; flex: none }
  .warning { color: var(--warning); overflow-wrap: anywhere }
</style>
