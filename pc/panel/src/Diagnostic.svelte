<script lang="ts">
  import { msg, locale } from "./i18n.ts";
  // The core supplies free-form Chinese text. A localized summary is mandatory.
  // Routine status is already represented by structured fields.
  let { raw, action, status = false }: { raw?: string | null; action: string; status?: boolean } = $props();
  let opened = $state<string | null>(null);
  const expanded = $derived(!!raw && opened === raw);
</script>

{#if !raw || raw === action}
  <span>{action}</span>
{:else if locale() === "zh" && raw.length <= 96 && !/[\r\n]/.test(raw)}
  <span>{raw}</span>
{:else if status && locale() !== "zh"}
  <span>{action}</span>
{:else}
  <span class="diagnostic">
    {action}
    <button type="button" aria-expanded={expanded} onclick={() => opened = expanded ? null : raw ?? null}>
      {expanded ? msg("close_details") : msg("details")}
    </button>
    {#if expanded}<span class="raw">{raw}</span>{/if}
  </span>
{/if}

<style>
  span { overflow-wrap: anywhere }
  .diagnostic { min-width: 0 }
  button { display: inline; color: inherit; text-decoration: underline; text-underline-offset: 3px; padding: 3px }
  .raw { display: block; white-space: pre-wrap; user-select: text; max-height: 12em; overflow: auto }
</style>
