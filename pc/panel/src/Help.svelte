<script module lang="ts">
  let dismiss: (() => void) | undefined;
</script>

<script lang="ts">
  import { msg } from "./i18n.ts";
  import { CircleHelp } from "@lucide/svelte";

  let { label, text }: { label: string; text: string } = $props();
  const id = $props.id();
  let trigger: HTMLButtonElement;
  let tip = $state<HTMLSpanElement>();
  let visible = $state(false);
  let timer: number | undefined;

  function hide() {
    window.clearTimeout(timer);
    visible = false;
    if (dismiss === hide) dismiss = undefined;
  }

  function show() {
    window.clearTimeout(timer);
    if (visible) return;
    dismiss?.();
    dismiss = hide;
    visible = true;
  }

  function leave() {
    // Allow the pointer to cross the gap and select text in the tooltip.
    timer = window.setTimeout(hide, 120);
  }

  function escape(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    hide();
  }

  $effect(() => {
    if (!visible || !tip) return;
    // The top layer keeps help visible inside scrollable cards and dialogs.
    const popup = tip;
    popup.showPopover();
    function position() {
      const rect = trigger.getBoundingClientRect();
      const gap = 8;
      const left = rect.left + (rect.width - popup.offsetWidth) / 2;
      const above = rect.top - popup.offsetHeight - gap;
      const below = rect.bottom + gap;
      if (rect.bottom < 0 || rect.top > innerHeight) return hide();
      popup.style.left = Math.max(gap, Math.min(left, innerWidth - popup.offsetWidth - gap)) + "px";
      popup.style.top = (below + popup.offsetHeight + gap <= innerHeight ? below : Math.max(gap, above)) + "px";
    }
    position();
    const observer = new ResizeObserver(position);
    observer.observe(popup);

    window.addEventListener("keydown", escape, true);
    window.addEventListener("scroll", position, true);
    window.addEventListener("resize", position);
    return () => {
      window.clearTimeout(timer);
      if (dismiss === hide) dismiss = undefined;
      window.removeEventListener("keydown", escape, true);
      window.removeEventListener("scroll", position, true);
      window.removeEventListener("resize", position);
      observer.disconnect();
      if (popup.matches(":popover-open")) popup.hidePopover();
    };
  });
</script>

<span class="help" role="presentation" onpointerenter={show} onpointerleave={leave}>
  <button type="button" bind:this={trigger} aria-label={msg("help_label", label)} aria-describedby={visible ? id : undefined}
    onfocus={show} onblur={hide} onclick={show}>
    <CircleHelp size={15} />
  </button>
  {#if visible}
    <span bind:this={tip} {id} role="tooltip" popover="manual">{text}</span>
  {/if}
</span>

<style>
  .help, button { display: inline-flex; width: 20px; height: 20px; flex: none; vertical-align: middle }
  button { padding: 0; cursor: help; border-radius: 50%; color: var(--help-color, #75849d) }
  button:hover, button:focus-visible { color: var(--blue); background: #eaf1ff }
  [role="tooltip"] {
    position: fixed; inset: auto; margin: 0; padding: 10px 13px;
    width: max-content; max-width: min(350px, 100vw - 16px); max-height: calc(100vh - 16px);
    border: 0; border-radius: 10px;
    color: white; background: #182b4d; box-shadow: 0 5px 18px #10265024;
    font-size: 13px; font-weight: 400; line-height: 1.65; text-align: left;
    white-space: pre-line; overflow-wrap: anywhere; user-select: text;
  }
</style>
