/**
 * The citations of a body only read are places of their own the keyboard reaches
 * (editor/citation-keys.ts): each group of a run of text is a button, one in code or a
 * link's text is not, and a body being written draws none, as its caret reads them.
 * They are buttons only while the previews are drawn on the page.
 */
import { Editor } from '@tiptap/core';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { CITATION_ATTRIBUTE, PREVIEWS_ATTRIBUTE, PREVIEWS_EVENT } from '$lib/editor/citations.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import type { DocNode } from '$lib/editor/schema.ts';

import { doc, link, paragraph, text } from '../support/body-docs.ts';

let editors: Editor[] = [];

beforeEach(() => {
  document.documentElement.setAttribute(PREVIEWS_ATTRIBUTE, '');
});

afterEach(() => {
  for (const each of editors) each.destroy();
  editors = [];
  document.documentElement.removeAttribute(PREVIEWS_ATTRIBUTE);
});

function made(content: DocNode, editable: boolean): Editor {
  const element = document.createElement('div');
  document.body.append(element);
  const editor = new Editor({
    element,
    injectCSS: false,
    editable,
    extensions: bodyExtensions(),
    content,
  });
  editors.push(editor);
  return editor;
}

const buttons = (target: Editor): HTMLElement[] =>
  Array.from(target.view.dom.querySelectorAll<HTMLElement>(`[${CITATION_ATTRIBUTE}]`));

describe('the citations of a body only read', () => {
  const body = doc(
    paragraph(
      text('As shown [@kim2026; @lee2025, p. 3] and \\[@escaped] and '),
      text('[@coded]', 'code'),
      text(' and '),
      text('[@linked]', link('https://example.com')),
      text(' and [@last].'),
    ),
  );

  it('are buttons the keyboard reaches, each group once', () => {
    const shown = buttons(made(body, false));
    expect(shown.map((each) => each.textContent)).toEqual([
      '[@kim2026; @lee2025, p. 3]',
      '[@last]',
    ]);
    for (const each of shown) {
      expect(each.tabIndex).toBe(0);
      expect(each.getAttribute('role')).toBe('button');
      expect(each.getAttribute('aria-haspopup')).toBe('dialog');
    }
  });

  it('are no buttons where the body is written, and become ones when it is only read', () => {
    const target = made(body, true);
    expect(buttons(target)).toEqual([]);
    target.setEditable(false);
    expect(buttons(target)).toHaveLength(2);
    target.setEditable(true);
    expect(buttons(target)).toEqual([]);
  });

  it('are buttons only while the previews are drawn on the page', () => {
    document.documentElement.removeAttribute(PREVIEWS_ATTRIBUTE);
    const target = made(body, false);
    expect(buttons(target)).toEqual([]);
    document.documentElement.setAttribute(PREVIEWS_ATTRIBUTE, '');
    document.dispatchEvent(new Event(PREVIEWS_EVENT));
    expect(buttons(target)).toHaveLength(2);
    document.documentElement.removeAttribute(PREVIEWS_ATTRIBUTE);
    document.dispatchEvent(new Event(PREVIEWS_EVENT));
    expect(buttons(target)).toEqual([]);
  });

  it('leave the document as it was', () => {
    const target = made(body, false);
    expect(target.getJSON()).toEqual(made(body, true).getJSON());
  });
});
