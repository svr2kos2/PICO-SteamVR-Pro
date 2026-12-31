<script lang="ts">
  import { msg, locale } from "./i18n.ts";
  let { raw, action = "" }: { raw?: string | null; action?: string } = $props();
  let expanded = $state(false);
</script>

{#if !raw || raw === action}
  <span>{action}</span>
{:else if locale === "zh"}
  <span>{raw}</span>
{:else}
  <span class="diagnostic">
    {action}
    <button type="button" aria-expanded={expanded} onclick={() => expanded = !expanded}>
      {expanded ? msg("close_details") : msg("details")}
    </button>
    {#if expanded}<span class="raw">{raw}</span>{/if}
  </span>
{/if}

<style>
  .diagnostic { min-width: 0; overflow-wrap: anywhere }
  button { display: inline; color: inherit; text-decoration: underline; text-underline-offset: 3px; padding: 3px }
  .raw { display: block; white-space: pre-wrap; user-select: text; max-height: 12em; overflow: auto }
</style>
