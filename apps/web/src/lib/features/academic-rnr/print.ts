/**
 * Prints an HTML file of the app's own without a window of its own, which a browser may
 * refuse to open: in a frame out of sight, where no script runs (`sandbox`). It is given as
 * `srcdoc`, as the app's policy lets no frame open a `blob:` address.
 *
 * Answers what takes the frame away. Not at `afterprint`: a browser that prints from a sheet
 * tells of it while the pages are still being drawn.
 */
export function printHtml(html: string): () => void {
  const frame = document.createElement('iframe');
  frame.setAttribute('sandbox', 'allow-same-origin allow-modals');
  frame.setAttribute('aria-hidden', 'true');
  frame.tabIndex = -1;
  // Never focused: the focus stays with who pressed, in the dialog the frame is outside of.
  // Laid out, as a frame that is not drawn prints nothing; and of a page's size.
  frame.style.cssText = 'position:fixed;left:-300vw;top:0;width:210mm;height:297mm;border:0';
  frame.addEventListener(
    'load',
    () => {
      frame.contentWindow?.print();
    },
    { once: true },
  );
  frame.srcdoc = html;
  document.body.append(frame);
  return () => {
    frame.remove();
  };
}
