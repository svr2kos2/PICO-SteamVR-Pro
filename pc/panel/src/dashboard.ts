import { invoke } from "@tauri-apps/api/core";
import { msg } from "./i18n.ts";

export const dashboard = !!(window as Window & { __PSVRP_DASHBOARD__?: boolean }).__PSVRP_DASHBOARD__;
let shown = true;
export const panelVisible = () => dashboard ? shown : document.visibilityState === "visible";

// A native select popup is a separate HWND and isn't part of the WebView
// texture. Keep the original select as the single source of values and events.
function choose(select: HTMLSelectElement) {
  const dialog = document.createElement("dialog");
  dialog.className = "dashboard-options";
  const label = select.labels?.[0]?.textContent || select.getAttribute("aria-label");
  if (label) dialog.setAttribute("aria-label", label);
  for (const option of select.options) {
    const button = document.createElement("button");
    button.textContent = option.label;
    button.disabled = option.matches(":disabled");
    button.setAttribute("aria-pressed", String(option.selected));
    button.onclick = () => {
      dialog.close();
      if (!select.isConnected || select.disabled || option.disabled || option.selected || !select.contains(option)) return;
      select.selectedIndex = option.index;
      select.dispatchEvent(new Event("input", { bubbles: true }));
      select.dispatchEvent(new Event("change", { bubbles: true }));
    };
    dialog.append(button);
  }
  const cancel = document.createElement("button");
  cancel.textContent = msg("cancel");
  cancel.onclick = () => dialog.close();
  dialog.append(cancel);
  dialog.onclick = event => { if (event.target === dialog) dialog.close(); };
  dialog.onclose = () => dialog.remove();
  document.body.append(dialog);
  dialog.showModal();
  dialog.querySelector<HTMLElement>('[aria-pressed="true"]')?.scrollIntoView({ block: "nearest" });
}

export function installDashboard() {
  const controller = new AbortController();
  const options = { capture: true, signal: controller.signal };
  let editing: HTMLInputElement | null = null;
  window.addEventListener("dashboard-visible", event => {
    if (!(event instanceof CustomEvent)) return;
    shown = event.detail;
    if (!shown) editing = null;
    document.dispatchEvent(new Event("visibilitychange"));
  }, options);
  document.addEventListener("mousedown", event => {
    if (event.target instanceof HTMLSelectElement) event.preventDefault();
  }, options);
  document.addEventListener("click", event => {
    const target = event.target;
    if (target instanceof HTMLSelectElement && !target.disabled) {
      event.preventDefault();
      choose(target);
    }
    if (target instanceof HTMLInputElement && ["text", "number"].includes(target.type) && !target.disabled) {
      editing = target;
      void invoke("dashboard_keyboard", { value: target.value });
    }
  }, options);
  window.addEventListener("dashboard-text", event => {
    const field = editing;
    editing = null;
    if (!field?.isConnected || field.disabled || !(event instanceof CustomEvent)) return;
    field.value = event.detail;
    field.dispatchEvent(new Event("input", { bubbles: true }));
    field.dispatchEvent(new Event("change", { bubbles: true }));
    field.blur();
  }, options);
  return () => controller.abort();
}
