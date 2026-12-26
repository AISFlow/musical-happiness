/**
 * The line under a body in its editor (DocInfo.svelte): its length, what is
 * known of it, the way to its headings, and a copy of it as Markdown. Runs
 * the real editor in a simulated page, without layout.
 */
import type { Editor } from '@tiptap/core';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { SvelteMap } from 'svelte/reactivity';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import BodyEditor from '$lib/editor/BodyEditor.svelte';
import type { DocNode } from '$lib/editor/schema.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';

import {
  doc,
  heading,
  image,
  mention,
  paragraph,
  PEOPLE,
  reference,
  task,
  tasks,
  text,
  toggle,
} from '../support/body-docs.ts';
import { chooseIn, typeInto } from '../support/editor-input.ts';

const [PERSON = ''] = Object.keys(PEOPLE);
const PAGE = '01930000-0000-7000-8000-00000000d001';
const FILE = '01930000-0000-7000-8000-00000000f001';

const scrolled = vi.fn();
const writeText = vi.fn<(value: string) => Promise<void>>();

/** Choosing scrolls the selection into sight, which asks for the size of text: jsdom has none. */
Range.prototype.getClientRects = function getClientRects() {
  return [] as unknown as DOMRectList;
};

beforeEach(() => {
  scrolled.mockClear();
  writeText.mockReset().mockResolvedValue();
  Element.prototype.scrollIntoView = function scrollIntoView(this: Element) {
    scrolled(this.textContent);
  };
  vi.stubGlobal('ClipboardItem', undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
});
afterEach(async () => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  document.body.replaceChildren();
  await setLocale('en', { reload: false });
});

function shown(body: DocNode | null, props = {}): Editor {
  const { container } = render(BodyEditor, {
    doc: body,
    resolveUser: (id: string) => PEOPLE[id],
    ...props,
  });
  const root = container.querySelector<HTMLElement & { editor?: Editor }>('.ProseMirror');
  if (!root?.editor) throw new Error('no editor');
  return root.editor;
}
const opener = (): HTMLElement => screen.getByTestId('doc-info-open');
const copyButton = (): HTMLButtonElement => screen.getByTestId<HTMLButtonElement>('copy-markdown');
const said = (): string =>
  within(screen.getByTestId('doc-info')).getByRole('status').textContent.trim();
async function opened(): Promise<HTMLElement> {
  await fireEvent.click(opener());
  return screen.findByRole('dialog', { name: /About this text|본문 정보/ });
}

describe('the length of a body', () => {
  it('is in words in English and in letters in Korean, and follows the writing', async () => {
    const editor = shown(doc(paragraph(text('one two three'))));
    expect(opener().textContent).toContain('3 words · 1 min');
    chooseIn(editor, 14);
    typeInto(editor, ' four');
    await tick();
    expect(opener().textContent).toContain('4 words · 1 min');
  });

  it('is said in Korean', async () => {
    await setLocale('ko', { reload: false });
    shown(doc(paragraph(text('가'.repeat(1240)))));
    expect(opener().textContent).toContain('1,240자 · 3분');
  });

  it('is of one word, and of none', () => {
    shown(doc(paragraph(text('one'))));
    expect(opener().textContent).toContain('1 word · 1 min');
    document.body.replaceChildren();
    shown(null);
    expect(opener().textContent).toContain('0 words · 0 min');
    expect(copyButton().disabled).toBe(true);
  });

  it('is not under a synced block, which is a part of another body', () => {
    const block = document.createElement('div');
    block.setAttribute('data-synced-block-id', PAGE);
    document.body.append(block);
    render(BodyEditor, { target: block, props: { doc: doc(paragraph(text('one'))) } });
    expect(block.querySelector('.ProseMirror')).not.toBeNull();
    expect(screen.queryByTestId('doc-info')).toBeNull();
  });
});

describe('what is known of a body', () => {
  it('has its numbers, its tasks and its headings', async () => {
    shown(
      doc(
        heading(2, text('Plan for '), mention(PERSON)),
        tasks(task(true, paragraph(text('a'))), task(false, paragraph(text('b')))),
        heading(3, text('Later')),
      ),
    );
    const info = await opened();
    expect(info.textContent).toMatch(/Characters\s*16/);
    expect(info.textContent).toContain('✓ 1/2');
    expect(info.textContent).toContain('1 of 2 done');
    await waitFor(() => {
      expect(document.activeElement).toBe(info);
    });
    const outline = within(info).getByRole('navigation', { name: 'Contents' });
    expect(
      within(outline)
        .getAllByRole('button')
        .map((each) => each.textContent.trim()),
    ).toEqual(['Plan for @김하늘', 'Later']);
  });

  it('says nothing of tasks or headings there are none of', async () => {
    shown(doc(paragraph(text('a'))));
    const info = await opened();
    expect(info.textContent).not.toContain('Checklist');
    expect(within(info).queryByRole('navigation')).toBeNull();
  });

  it('names a page in a heading once its title is known, while it is open', async () => {
    const titles = new SvelteMap<string, string>();
    const references = {
      shown: (id: string) => {
        const title = titles.get(id);
        return title === undefined ? undefined : { title, icon: '', kind: 'page' as const };
      },
      search: () => [],
      named: () => undefined,
      seen: () => Promise.resolve(true),
    };
    shown(doc(heading(1, text('On '), reference(PAGE)), paragraph(text('a'))), { references });
    const info = await opened();
    const entry = (): string => within(info).getByRole('button').textContent.trim();
    expect(entry()).toBe('On …');
    titles.set(PAGE, 'Goals');
    await waitFor(() => {
      expect(entry()).toBe('On Goals');
    });
    titles.set(PAGE, 'Aims');
    await waitFor(() => {
      expect(entry()).toBe('On Aims');
    });
  });

  it('closes on Escape, with the focus back where it was opened', async () => {
    const editor = shown(doc(heading(1, text('Title'))));
    opener().focus();
    const info = await opened();
    await fireEvent.keyDown(info, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).toBeNull();
      expect(document.activeElement).toBe(opener());
    });
    expect(scrolled).not.toHaveBeenCalled();
    expect(editor.state.selection.from).toBe(1);
  });

  it('goes to a heading where it is now, in a closed toggle too', async () => {
    const editor = shown(
      doc(paragraph(text('x')), toggle([text('more')], paragraph(), heading(2, text('Hidden')))),
    );
    const info = await opened();
    // Written before it once the list is open: the heading is further down by now.
    editor.view.dispatch(editor.state.tr.insertText('new words ', 1));
    await tick();
    expect(editor.view.dom.querySelector('details[open], [data-open]')).toBeNull();
    await fireEvent.click(within(info).getByRole('button', { name: 'Hidden' }));
    expect(editor.state.selection.$from.parent.textContent).toBe('Hidden');
    expect(scrolled).toHaveBeenCalledWith('Hidden');
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).toBeNull();
      expect(document.activeElement).toBe(editor.view.dom);
    });
  });

  it('goes to a heading of a body that is only read', async () => {
    const editor = shown(doc(paragraph(text('x')), heading(1, text('Title'))), { editable: false });
    await fireEvent.click(within(await opened()).getByRole('button', { name: 'Title' }));
    expect(scrolled).toHaveBeenCalledWith('Title');
    await waitFor(() => {
      expect(document.activeElement).toBe(opener());
    });
    expect(editor.isEditable).toBe(false);
  });
});

describe('a copy as Markdown', () => {
  it('is the body as it is now, with the names of its people, pages and files', async () => {
    const loadAttachments = vi.fn(() => Promise.resolve([{ id: FILE, name: 'my plan.png' }]));
    const editor = shown(
      doc(
        paragraph(text('By '), mention(PERSON), text(' in '), reference(PAGE)),
        image(FILE, 'Plan'),
      ),
      {
        loadAttachments,
        references: {
          shown: () => ({ title: 'Goals', icon: '', kind: 'page', href: '/w/1/p/2' }),
          search: () => [],
          named: () => undefined,
          seen: () => Promise.resolve(true),
        },
      },
    );
    editor.view.dispatch(editor.state.tr.insertText('Now ', 1));
    await tick();
    expect(loadAttachments).not.toHaveBeenCalled();
    await fireEvent.click(copyButton());
    await waitFor(() => {
      expect(said()).toBe('Copied as Markdown');
    });
    expect(writeText).toHaveBeenCalledWith(
      `Now By @김하늘 in [Goals](${location.origin}/w/1/p/2)\n\n![Plan](<attachments/my plan.png>)\n`,
    );
  });

  it('waits for the title of a page that is still asked for, and copies without one', async () => {
    const known = new Map<string, string>();
    const references = {
      shown: (id: string) => {
        const title = known.get(id);
        return title === undefined ? undefined : { title, icon: '', kind: 'page' as const };
      },
      search: () => [],
      named: () => undefined,
      seen: (id: string) => {
        if (id !== PAGE) return Promise.reject(new Error('no connection'));
        known.set(id, 'Goals');
        return Promise.resolve(true);
      },
    };
    shown(doc(paragraph(reference(PAGE), text(' and '), reference(FILE))), { references });
    await fireEvent.click(copyButton());
    await waitFor(() => {
      expect(said()).toBe('Copied as Markdown');
    });
    expect(writeText.mock.calls[0]?.[0]).toMatch(/^Goals and \S/);
  });

  it('writes plain text where the browser takes no other', async () => {
    vi.stubGlobal('ClipboardItem', vi.fn());
    shown(doc(paragraph(text('hi'))));
    await fireEvent.click(copyButton());
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith('hi\n');
    });
  });

  it('asks for the clipboard within the press, before the files are known', async () => {
    const item = vi.fn();
    vi.stubGlobal('ClipboardItem', item);
    const write = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { write } });
    shown(doc(paragraph(text('hi'))), { loadAttachments: () => new Promise(() => undefined) });
    copyButton().click();
    expect(write).toHaveBeenCalledTimes(1);
    expect(item).toHaveBeenCalledWith({ 'text/plain': expect.any(Promise) as Promise<Blob> });
    await tick();
  });

  it('says so when the browser lets nothing be copied, and can be pressed again', async () => {
    writeText.mockRejectedValueOnce(new Error('denied'));
    shown(doc(paragraph(text('hi'))));
    await fireEvent.click(copyButton());
    await waitFor(() => {
      expect(said()).toContain('The Markdown was not copied');
    });
    await fireEvent.click(copyButton());
    await waitFor(() => {
      expect(said()).toBe('Copied as Markdown');
    });
  });
});
