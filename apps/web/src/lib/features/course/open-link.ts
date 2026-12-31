/**
 * Opens inside the app what a link of a course's screens leads to. A press that asks the browser
 * for more (a new tab, a window, a download) is left to the link itself.
 */
export function openLink(event: MouseEvent, open: () => void): void {
  if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
    return;
  }
  event.preventDefault();
  open();
}
