/**
 * The reader's article, drawn from the Markdown the server kept: nothing of a page runs
 * (no element a page named, no link that is not http(s), no image loaded), and the
 * highlights are found again by their offsets in the text, as a selection counts them.
 */
import { describe, expect, it } from 'vitest';

import { parseRoute, routePath } from '../../../src/app/route-path.ts';
import {
  drawMarkdown,
  markHighlights,
  offsetOf,
  selectionIn,
} from '$lib/features/reader/reader-markdown.ts';
import { quoteMarkdown } from '$lib/logic/reader-digest.ts';

function drawn(markdown: string): HTMLElement {
  const root = document.createElement('div');
  document.body.replaceChildren(root);
  drawMarkdown(markdown, root);
  return root;
}

describe('the article drawn from its Markdown', () => {
  it('makes the elements of Markdown alone, and links that go out safely', () => {
    const root = drawn(
      [
        '## A heading',
        '',
        'Some **strong** and _soft_ words, `code`, and [a link](https://example.com/a).',
        '',
        '> quoted',
        '',
        '- one',
        '- two',
      ].join('\n'),
    );
    expect(root.querySelector('h2')?.textContent).toBe('A heading');
    expect(root.querySelector('strong')?.textContent).toBe('strong');
    expect(root.querySelector('em')?.textContent).toBe('soft');
    expect(root.querySelector('code')?.textContent).toBe('code');
    expect(root.querySelectorAll('li')).toHaveLength(2);
    const link = root.querySelector('a');
    expect(link?.getAttribute('href')).toBe('https://example.com/a');
    expect(link?.target).toBe('_blank');
    expect(link?.rel).toBe('noopener noreferrer nofollow');
  });

  it('keeps markup a page tried to slip in as text, and runs nothing', () => {
    const root = drawn(
      [
        '<script>window.ran = true</script>',
        '',
        'Hi <img src=x onerror="window.ran = true"> there <b onclick="x()">bold</b>.',
        '',
        '[bad](javascript:alert(1)) [worse](JaVaScRiPt:alert(1)) [data](data:text/html,x)',
        '',
        '![picture](https://example.com/p.png)',
      ].join('\n'),
    );
    expect(root.querySelector('script, img, b, iframe, [onerror], [onclick]')).toBeNull();
    expect(root.textContent).toContain('<script>');
    expect(root.textContent).toContain('onerror');
    for (const link of root.querySelectorAll('a')) {
      expect(new URL(link.href).protocol).toMatch(/^https?:$/);
    }
    expect(root.querySelector('a[href^="javascript"], a[href^="data"]')).toBeNull();
    const image = root.querySelector('a.reader-image-link');
    expect(image?.getAttribute('href')).toBe('https://example.com/p.png');
    expect(image?.textContent).toBe('picture');
    expect(image?.textContent).not.toContain('🖼');
    expect((window as { ran?: boolean }).ran).toBeUndefined();
  });

  it('emits nothing for an image with empty alt text and a refused href', () => {
    const root = drawn('![](javascript:alert(1))\n\n![   ](data:image/png;base64,abc)');
    expect(root.querySelector('a')).toBeNull();
    for (const p of root.querySelectorAll('p')) {
      expect(p.childNodes).toHaveLength(0);
    }
  });

  it('reads character references in text, as Markdown does, and none in code', () => {
    const root = drawn('a &lt; b &#x26; c `x &amp; y`');
    expect(root.querySelector('p')?.firstChild?.textContent).toBe('a < b & c ');
    expect(root.querySelector('code')?.textContent).toBe('x &amp; y');
  });

  it('draws a very deep quote without running out of stack', () => {
    const root = drawn(`${'>'.repeat(200)} deep`);
    expect(root.textContent).toContain('deep');
  });
});

describe('highlights by their offsets', () => {
  const markdown = 'First **bold** words.\n\nA second paragraph here.';

  it('counts a selection over elements in the text drawn', () => {
    const root = drawn(markdown);
    const text = root.textContent;
    const strong = root.querySelector('strong')?.firstChild;
    const second = root.querySelectorAll('p')[1]?.firstChild;
    if (!strong || !second) throw new Error('not drawn');
    const range = document.createRange();
    range.setStart(strong, 1);
    range.setEnd(second, 8);
    const selection = document.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
    const passage = selectionIn(root, selection);
    expect(passage).toBeDefined();
    expect(passage?.text).toBe(text.slice(passage?.start, passage?.end));
    expect(passage?.text.startsWith('old')).toBe(true);
    expect(passage?.text.endsWith('A second')).toBe(true);
    expect(offsetOf(root, strong, 0)).toBe(text.indexOf('bold'));
  });

  it('marks across elements without changing the text, the first piece with its id', () => {
    const root = drawn(markdown);
    const text = root.textContent;
    const start = text.indexOf('bold');
    const end = text.indexOf('words') + 'words'.length;
    markHighlights(root, [{ id: 'h1', color: 'green', startOffset: start, endOffset: end }]);
    expect(root.textContent).toBe(text);
    const marks = root.querySelectorAll('mark');
    expect([...marks].map((mark) => mark.textContent).join('')).toBe(text.slice(start, end));
    expect(marks[0]?.id).toBe('hl-h1');
    expect(marks[1]?.id).toBe('');
    expect(marks[0]?.className).toContain('reader-mark-green');
    // A point after the marks counts as it did before them.
    const last = root.querySelectorAll('p')[1]?.firstChild;
    if (!last) throw new Error('not drawn');
    expect(offsetOf(root, last, 2)).toBe(text.indexOf('A second') + 2);
  });

  it('leaves out a highlight past the end of the text', () => {
    const root = drawn(markdown);
    markHighlights(root, [{ id: 'gone', color: 'yellow', startOffset: 900, endOffset: 950 }]);
    expect(root.querySelector('mark')).toBeNull();
  });

  it('captures and replays a highlight after an image on the exact same text range', () => {
    const withImage = '![diagram](https://example.com/d.png) followed by important words here.';
    const first = drawn(withImage);
    const afterImage = first.querySelector('a.reader-image-link')?.nextSibling;
    if (!afterImage) throw new Error('expected text after image');
    const target = 'important words';
    const startInNode = (afterImage.textContent ?? '').indexOf(target);
    const range = document.createRange();
    range.setStart(afterImage, startInNode);
    range.setEnd(afterImage, startInNode + target.length);
    const selection = document.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
    const captured = selectionIn(first, selection);
    expect(captured?.text).toBe(target);
    if (!captured) throw new Error('expected captured highlight');

    const replayed = drawn(withImage);
    markHighlights(replayed, [
      { id: 'after-img', color: 'yellow', startOffset: captured.start, endOffset: captured.end },
    ]);
    expect(replayed.querySelector('mark')?.textContent).toBe(target);
  });
});

describe('a quote in Markdown', () => {
  it('quotes each line and links the article after the last', () => {
    expect(quoteMarkdown('One line.\nAnother.', 'A [title]', 'https://e.com/a (b)')).toBe(
      '> One line.\n> Another. — [A \\[title\\]](https://e.com/a%20%28b%29)',
    );
    expect(quoteMarkdown('Quoted.', 'Path\\', 'https://e.com/x')).toBe(
      '> Quoted. — [Path\\\\](https://e.com/x)',
    );
  });
});

describe('the address of the reader', () => {
  it('names the article open by `?item=`', () => {
    expect(parseRoute('/w/ws-1/reader', '', '?item=it-1')).toEqual({
      kind: 'reader',
      workspaceId: 'ws-1',
      readerItemId: 'it-1',
    });
    expect(parseRoute('/w/ws-1/reader', '')).toEqual({ kind: 'reader', workspaceId: 'ws-1' });
    expect(routePath({ kind: 'reader', workspaceId: 'ws-1', readerItemId: 'it 1' }, '')).toBe(
      '/w/ws-1/reader?item=it%201',
    );
    expect(routePath({ kind: 'reader', workspaceId: 'ws-1' }, '')).toBe('/w/ws-1/reader');
  });
});
