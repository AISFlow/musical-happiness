/**
 * Going to a heading of the outline in the document shown: it is brought into view and takes the
 * focus, in whichever way the document is drawn. A Word or Hangul document's heading is a
 * paragraph of its page; a text file's is a place in its field, or, where only how it reads is
 * drawn ("읽기"), the heading as it reads.
 */
import { markdownToBlocks } from '$lib/editor/markdown.ts';

import type { Heading } from './studio-outline.ts';

type Blocks = ReturnType<typeof markdownToBlocks>['content'];

/** How many headings blocks are drawn with, those in a list, a quote or a toggle too. */
const headingsIn = (blocks: Blocks): number =>
  blocks.reduce(
    (sum, block) => sum + (block.type === 'heading' ? 1 : headingsIn(block.content ?? [])),
    0,
  );

function show(target: HTMLElement): void {
  // Under a closed toggle nothing shows or takes the focus.
  for (let fold = target.closest('details'); fold;) {
    fold.open = true;
    fold = fold.parentElement?.closest('details') ?? null;
  }
  if (!(target instanceof HTMLTextAreaElement)) target.tabIndex = -1;
  target.scrollIntoView({ block: 'center' });
  target.focus({ preventScroll: true });
}

function showInField(field: HTMLTextAreaElement, before: string): void {
  // The field has a line end as one character, whatever the file has.
  const at = before.replaceAll('\r\n', '\n').length;
  field.blur();
  field.setSelectionRange(at, at);
  // From its end, so that the browser scrolls up to the heading: going down, Safari stops as soon
  // as the line shows, at the foot of the field with nothing of what is under the heading.
  field.scrollTop = field.scrollHeight;
  // The focus last: Safari brings a selection into view only as its field takes the focus.
  field.focus();
}

/** A line of a text drawn as it is: the text has the focus, and the caret at the line. */
function showInPlain(plain: HTMLElement, pane: HTMLElement, at: number): void {
  const words = plain.firstChild;
  if (!words) return;
  plain.tabIndex = -1;
  plain.focus({ preventScroll: true });
  const mark = document.createRange();
  mark.setStart(words, at);
  mark.setEnd(words, at + 1);
  const above = mark.getBoundingClientRect().top - pane.getBoundingClientRect().top;
  pane.scrollTop += above - pane.clientHeight / 2;
  document.getSelection()?.collapse(words, at);
}

/** Goes to `heading`; `text` is a text file's as it is shown, none for a Word or Hangul document. */
export function goToHeading({ at }: Heading, text: string | undefined): void {
  if (text === undefined) {
    const block = document.getElementById(`studio-block-${at}`);
    if (block) show(block);
    return;
  }
  const before = text.slice(0, at);
  const field = document.querySelector<HTMLTextAreaElement>('[data-testid="studio-text-field"]');
  if (field) {
    showInField(field, before);
    return;
  }
  const pane = document.querySelector<HTMLElement>('[data-testid="studio-text-preview"]');
  if (!pane) return;
  const plain = pane.querySelector<HTMLElement>(':scope > pre');
  if (plain) {
    showInPlain(plain, pane, at);
    return;
  }
  // Told by its place: as many headings are drawn before it as the text before it is read to have.
  const drawn = pane.querySelectorAll<HTMLElement>('h1, h2, h3');
  show(drawn[headingsIn(markdownToBlocks(before).content)] ?? pane);
}
