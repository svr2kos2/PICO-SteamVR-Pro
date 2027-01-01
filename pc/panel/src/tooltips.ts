export function positionTooltip(trigger: Element, popup: HTMLElement, hide: () => void) {
  const rect = trigger.getBoundingClientRect();
  if (!trigger.isConnected || !rect.width || rect.bottom < 0 || rect.top > innerHeight) return hide();
  const gap = 8;
  const left = rect.left + (rect.width - popup.offsetWidth) / 2;
  const above = rect.top - popup.offsetHeight - gap;
  const below = rect.bottom + gap;
  popup.style.left = Math.max(gap, Math.min(left, innerWidth - popup.offsetWidth - gap)) + "px";
  popup.style.top = (below + popup.offsetHeight + gap <= innerHeight ? below : Math.max(gap, above)) + "px";
}

// Native title hints have a system delay. Share one immediate popover for
// short descriptions, including icons inside buttons and disabled controls.
export function installTooltips() {
  const popup = document.createElement("span");
  popup.popover = "manual";
  popup.id = "quick-tip";
  popup.role = "tooltip";
  popup.className = "quick-tip";
  document.body.append(popup);
  let anchor: Element | null = null;
  const resize = new ResizeObserver(refresh);
  const changes = new MutationObserver(refresh);

  function refresh() {
    const text = anchor?.getAttribute("data-tooltip");
    if (!anchor || !text) return hide();
    popup.textContent = text;
    if (!popup.matches(":popover-open")) popup.showPopover();
    positionTooltip(anchor, popup, hide);
  }

  function hide() {
    if (!anchor) return;
    resize.disconnect();
    changes.disconnect();
    if (anchor.getAttribute("aria-describedby") === popup.id) anchor.removeAttribute("aria-describedby");
    anchor = null;
    popup.hidePopover();
  }

  function show(event: Event) {
    const target = event.target;
    if (!(target instanceof Element)) return;
    if (event.type === "focusin" && !target.matches(":focus-visible")) return;
    const next = target.closest("[data-tooltip]");
    if (anchor === next) return;
    hide();
    if (!next) return;
    anchor = next;
    if (!anchor.hasAttribute("aria-describedby")) anchor.setAttribute("aria-describedby", popup.id);
    changes.observe(anchor, { attributeFilter: ["data-tooltip"] });
    resize.observe(anchor);
    refresh();
  }

  const controller = new AbortController();
  const options = { capture: true, signal: controller.signal };
  window.addEventListener("pointerover", show, options);
  window.addEventListener("pointerout", event => {
    if (!(event.relatedTarget instanceof Element) || event.relatedTarget.closest("[data-tooltip]") !== anchor) hide();
  }, options);
  window.addEventListener("focusin", show, options);
  window.addEventListener("focusout", hide, options);
  window.addEventListener("pointerdown", hide, options);
  window.addEventListener("scroll", hide, options);
  window.addEventListener("resize", hide, options);
  window.addEventListener("blur", hide, { signal: controller.signal });
  // A passive hint must not intercept Escape intended for a dialog.
  window.addEventListener("keydown", event => {
    if (event.key === "Escape") hide();
  }, options);
  return () => {
    controller.abort();
    hide();
    popup.remove();
  };
}
