// Svelte may remove a dialog before its cleanup closes it. In that case
// Chromium cannot restore focus automatically. Never override another dialog.
export function showModal(dialog: HTMLDialogElement) {
  const opener = document.activeElement;
  dialog.showModal();
  return () => {
    dialog.close();
    queueMicrotask(() => {
      if (opener instanceof HTMLElement && opener.isConnected && document.activeElement === document.body) {
        opener.focus();
      }
    });
  };
}
