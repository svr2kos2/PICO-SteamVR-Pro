<script lang="ts">
  import { msg } from "./i18n.ts";
  import { Activity, ChevronDown } from "@lucide/svelte";
  import { sample, trend, type Sample } from "./streamMetrics";
  import type { Snapshot } from "./model";

  let { stream, history }: {
    stream: NonNullable<Snapshot["stream"]>;
    history: Sample[];
  } = $props();
  const metrics = $derived([
    { key: "fps", label: msg("frame_rate"), unit: "fps", range: 6, color: "var(--blue)" },
    { key: "bitrate", label: msg("measured_rate"), unit: "Mbps", range: 40, color: "light-dark(#008474, #58dac6)" },
    { key: "encode", label: msg("encode_time"), unit: "ms", range: 1, color: "light-dark(#7955ca, #c3a1ff)" },
    { key: "decode", label: msg("decode_p95"), unit: "ms", range: 1, color: "light-dark(#bb631e, #ffb572)" },
  ] as const);
  const current = $derived(sample(stream));
  const t = $derived(stream.telemetry);
  let expanded = $state(false);
</script>

<section aria-label={msg("performance")}>
  <button aria-expanded={expanded} onclick={() => expanded = !expanded}>
    <Activity size={20} />{msg("performance")}
    <span>{msg("recent_seconds")}</span>
    <span class="action">{expanded ? msg("collapse") : msg("statistics")}<ChevronDown size={16} /></span>
  </button>
  <dl>
    {#each metrics as metric}
      {const value = $derived(current[metric.key])}
      <div>
        <dt>{metric.label}</dt>
        <dd>
          {#if value != null && Number.isFinite(value)}
            {value.toFixed(1)} <small>{metric.unit}</small>
          {:else}—{/if}
        </dd>
        <svg aria-hidden="true" viewBox="0 0 150 32" preserveAspectRatio="none">
          <path d="M0 31H150" stroke="var(--divider)" vector-effect="non-scaling-stroke" />
          <path d={trend(history, metric.key, metric.range)} stroke={metric.color} stroke-width="1.9"
            fill="none" stroke-linejoin="round" vector-effect="non-scaling-stroke" />
        </svg>
      </div>
    {/each}
  </dl>
  {#if expanded}
    <dl class="details">
      <div><dt>{msg("frame_number")}</dt><dd>{stream.frames}</dd></div>
      <div><dt>{msg("drop_frames")}</dt><dd>{stream.dropped}</dd></div>
      <div><dt>{msg("tcp_round_trip")}</dt><dd>{t?.tcp_rtt_ms == null ? "—" : t.tcp_rtt_ms.toFixed(1) + " ms"}</dd></div>
      <div><dt>{msg("frame_reuse")}</dt><dd>{t ? t.reuse_pct.toFixed(1) + "%" : "—"}</dd></div>
    </dl>
  {/if}
</section>

<style>
  section { padding: 0 var(--inset) var(--inset) }
  button {
    width: 100%; font-size: 16px; font-weight: 600; gap: 9px; height: var(--strip);
    border-radius: 6px;
  }
  button :global(svg), .action { color: var(--blue) }
  span { font-size: 13px; color: var(--secondary); font-weight: 400 }
  .action { margin-left: auto; display: flex; align-items: center; gap: 6px }
  button:hover .action { text-decoration: underline }
  button[aria-expanded=true] .action :global(svg) { transform: rotate(180deg) }
  dl { display: grid; grid-template-columns: repeat(4,minmax(0,1fr)); margin: 0; gap: 4% }
  dt, small { color: var(--detail); font-size: 13px; font-weight: 400 }
  dd { font-size: 24px; margin: 4px 0 0; font-weight: 600; line-height: 1.25 }
  small { font-size: 14px }
  dl svg { display: block; width: 100%; height: 32px; margin-top: 8px }
  .details { margin-top: 16px }
  .details dd { font-size: 16px }
  @container page (max-width: 710px) {
    dl { gap: 2.5% }
    dd { font-size: 19px }
    small { font-size: 12px }
  }
  @media (max-height: 560px) {
    dd { margin: 0; font-size: 18px }
    dl svg { margin-top: 4px; height: 18px }
  }
</style>
