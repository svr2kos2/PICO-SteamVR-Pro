<script lang="ts">
  import { msg } from "./i18n.ts";
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import { panelVisible } from "./dashboard";
  import type { FaceReport, FaceSample } from "./model";

  let { live, report }: { live: boolean; report: FaceReport } = $props();
  let container: HTMLElement;
  let visible = $state(false);
  let sample = $state.raw<FaceSample | null>(null);
  let failed = $state(false);

  onMount(() => {
    let inView = false;
    const update = () => visible = inView && panelVisible();
    const observer = new IntersectionObserver(([entry]) => {
      inView = entry.isIntersecting;
      update();
    });
    observer.observe(container);
    document.addEventListener("visibilitychange", update);
    return () => {
      observer.disconnect();
      document.removeEventListener("visibilitychange", update);
    };
  });

  // Read only while the preview is visible. Don't queue overlapping requests
  // or leave a frozen expression on screen while waiting for the pipe.
  $effect(() => {
    sample = null;
    failed = false;
    if (!live || !visible) return;
    let closed = false;
    let next: number | undefined;
    let expiry: number | undefined;
    async function poll() {
      try {
        const value = await invoke<FaceSample>("face_preview");
        if (closed) return;
        failed = false;
        sample = value.blob.length === 102 ? value : null;
        window.clearTimeout(expiry);
        expiry = window.setTimeout(() => sample = null, 250);
      } catch {
        if (closed) return;
        failed = true;
        sample = null;
      }
      next = window.setTimeout(poll, failed ? 800 : 60);
    }
    void poll();
    return () => {
      closed = true;
      window.clearTimeout(next);
      window.clearTimeout(expiry);
    };
  });

  // Mirror the wearer's face. In the OSC blob, paired keys are right, left.
  const sides = [1, 0];
  const weight = (index: number) => (sample?.blob[index] ?? 0) / 255;
  const limited = (x: number) => Math.min(1, Math.max(-1, x));
  const dx = $derived(report.gaze ? limited((sample?.yaw ?? 0) / 35) * 9 : 0);
  const dy = $derived(report.gaze ? limited((sample?.pitch ?? 0) / 30) * 5 : 0);
  const jaw = $derived(Math.max(0, weight(36) - weight(43)));
  const corners = $derived(sides.map(i => 130 + (weight(74 + i) - weight(70 + i)) * 13));
  const halfWidth = $derived(19 + 4 * (weight(76) + weight(77)) - 6 * (weight(54) + weight(55)));
  const shift = $derived((weight(66) - weight(67)) * 10);
</script>

<figure bind:this={container} aria-label={msg("live_face_preview")}>
  <svg viewBox="0 0 210 202" role="img" aria-label={msg("local_mirror")} class={{ inactive: !sample }}>
    <ellipse cx="105" cy="102" rx="94" ry="94" fill="light-dark(#e2f5f4, #215057)"/>
    <path d="M33 90 Q34 23 105 23 Q176 23 177 90 Q181 160 125 178 Q105 184 85 178 Q29 160 33 90Z"
      fill="white" stroke="#4b8491" stroke-width="3"/>
    {#each sides as i}
      {const x = $derived(i ? 74 : 136)}
      {const blink = $derived(weight(8 + i))}
      {const open = $derived((1 - blink) * (1 - .4 * weight(14 + i) + .24 * weight(16 + i)))}
      {const brow = $derived(62 - weight(22 + i) * 9 + weight(20 + i) * 11)}
      {const puff = $derived(weight(32 + i))}
      <g opacity={sample && !report.upper ? .3 : 1} transform={"translate(" + x + ", 90)"}>
        <path d={"M" + (i ? 13 : -13) + " " + (brow - 90) + " Q0 " + (brow - 101) +
            " " + (i ? -15 : 15) + " " + (brow - 90 - weight(24 + i) * 8)}
          fill="none" stroke="#385370" stroke-width="4.5" stroke-linecap="round"/>
        <g transform={"scale(1," + open + ")"}>
          <ellipse rx="11" ry="14" cx={dx} cy={dy} fill="#16476b"/>
          <circle r="6" cx={dx} cy={dy} fill="#146e79"/>
          <circle r="3.2" cx={dx - 3} cy={dy - 5} fill="white"/>
        </g>
        <path d="M-13 -2 Q0 6 13 -2" fill="none" stroke="#16476b" stroke-width="4"
          stroke-linecap="round" opacity={Math.max(0, (blink - .6) / .4)}/>
      </g>
      <ellipse cx={i ? 57 : 153} cy="117" rx={11 + puff * 7} ry={5 + puff * 9}
        fill="#fa998e" opacity={.3 + puff * .55}/>
    {/each}
    <g transform={"translate(" + shift + " 0)"} opacity={sample && !report.lower ? .3 : 1}>
      <path d={"M" + (105 - halfWidth) + " " + corners[0] + " Q105 134 " +
          (105 + halfWidth) + " " + corners[1] + " Q105 " + (135 + jaw * 48) + " " +
          (105 - halfWidth) + " " + corners[0] + "Z"}
        stroke-linejoin="round" stroke="#16476b" fill="#385370" stroke-width="3.5"/>
      {#if weight(86) > .03}
        <rect rx="9" x="96" y="134" width="18" height={4 + weight(86) * 22} fill="#ec8a84"/>
      {/if}
    </g>
  </svg>
  <figcaption>
    <strong>{msg("local_mirror")}</strong>
    {#if failed}
      <span>{msg("preview_failed_retrying")}</span>
    {:else if !sample}
      <span>{report.settings.enabled ? msg("waiting_for_tracking") : msg("enable_face_tracking_to_preview")}</span>
    {:else}
      <span>{report.gaze ? msg("horizontal") + sample.yaw.toFixed(1) + msg("vertical") + sample.pitch.toFixed(1) + "°" : msg("no_eye_data")}</span>
      <span>{report.lower ? msg("mouth") + Math.round(weight(36) * 100) + msg("smile") + Math.round((weight(70) + weight(71)) * 50) + "%" : msg("no_lower_face_data")}</span>
    {/if}
  </figcaption>
</figure>

<style>
  figure {
    margin: 0; border-radius: 12px; background: light-dark(#f3f9fa, #1a1a1a);
    text-align: center; padding: 14px 6px; align-content: center; align-self: stretch;
  }
  svg { width: min(100%, 190px); margin: 0 auto 11px }
  .inactive { opacity: .42; filter: grayscale(.75) }
  strong { color: light-dark(#295970, #abdfeb); font-size: 13px }
  figcaption { min-height: 64px; color: var(--secondary); font-size: 12px; font-variant-numeric: tabular-nums }
  span { display: block; margin-top: 5px }
</style>
