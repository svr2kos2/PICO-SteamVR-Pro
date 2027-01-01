<script lang="ts">
  import { msg } from "./i18n.ts";
  import { ChevronDown } from "@lucide/svelte";
  import { posePreview, type Matrix3x4 } from "./model";

  let { source, matrix, components = false }: { source: string; matrix: Matrix3x4; components?: boolean } = $props();
  const preview = $derived(posePreview(matrix));

  // Entries are row-major. Round only the compact pose preview, never the
  // expanded matrix so the user can select all 12 original values.
  function rawMatrix(matrix: Matrix3x4) {
    const cells = matrix.map(String);
    const width = (column: number) => Math.max(...[0, 4, 8].map(i => cells[i + column].length));
    return [0, 4, 8].map(i => cells.slice(i, i + 4)
      .map((v, column) => v.padStart(width(column))).join("  ")).join("\n");
  }
</script>

<details>
  <summary class={{ components }} data-tooltip={msg("show_raw_3_4_matrix")}>
    {#if components}
      <span class="source">{msg("translation_m")}</span>
      <span class="source">{msg("rotate")}</span>
    {:else}
      <span class="source">{source}</span>
    {/if}
    <span class="readings">
      {#each ["X", "Y", "Z"] as label, i}
        <span class="axis"><span>{label}</span>{preview.position[i]}</span>
      {/each}
      {#each [msg("yaw"), msg("pitch"), msg("roll")] as label, i}
        <span class="axis"><span>{label}</span>{preview.angles[i]}°</span>
      {/each}
      {#if preview.singular}
        <span class="singular">{msg("near_90_pitch_roll_is_included_in")}</span>
      {/if}
    </span>
    <span class="expand">{msg("matrix")} <ChevronDown size={15}/></span>
  </summary>
  <pre aria-label={source + msg("raw_3_4_matrix")}>{rawMatrix(matrix)}</pre>
</details>

<style>
  :global(details) + details { border-top: 1px solid var(--border) }
  .axis span { color: var(--secondary); font-weight: 400 }
  .expand { display: flex; align-items: center }
  summary {
    display: grid; padding: 10px 14px; grid-template-columns: minmax(116px, 1fr) 3fr auto;
    align-items: center; gap: 7px; cursor: pointer; list-style: none; font-size: 13px;
  }
  summary:hover { background: var(--hover) }
  summary:focus-visible { outline: 2px solid #6ca6ff; outline-offset: -2px }
  .source { font-weight: 600 }
  .readings { display: grid; grid-template-columns: repeat(3, 1fr); gap: 5px 8px }
  .components { grid-template-columns: auto repeat(3, 1fr) auto; gap: 5px 14px }
  .components .readings { display: contents }
  .components .source { grid-column: 1 }
  .components .source:nth-child(2) { grid-row: 2 }
  .components .expand { grid-column: 5; grid-row: 1 / 3 }
  .axis { white-space: nowrap }
  .axis span { display: inline-block; width: 30px; font-size: 12px }
  .singular { grid-column: 1 / -1; font-size: 12px; color: var(--secondary) }
  .expand { color: var(--blue); gap: 4px }
  details[open] .expand :global(svg) { transform: rotate(180deg) }
  pre { margin: 0; padding: 12px 14px; background: var(--inset-bg); font: 13px/1.65 Consolas, monospace; overflow: auto; user-select: text }
</style>
