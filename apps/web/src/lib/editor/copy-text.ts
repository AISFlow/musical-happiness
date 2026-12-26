/**
 * Puts `text` on the clipboard as it arrives: the browser is given the
 * promise of it at once, while the click still counts, as Safari wants. For
 * the line under a body (DocInfo.svelte) and the menu of a card or a page
 * (components/markdown/markdown-actions.ts).
 */
export async function copyWhenRead(text: Promise<string>): Promise<void> {
  const clipboard = navigator.clipboard;
  if (typeof ClipboardItem === 'undefined' || typeof clipboard.write !== 'function') {
    await clipboard.writeText(await text);
    return;
  }
  const plain = text.then((read) => new Blob([read], { type: 'text/plain' }));
  await clipboard.write([new ClipboardItem({ 'text/plain': plain })]);
}
