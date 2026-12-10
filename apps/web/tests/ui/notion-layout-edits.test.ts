/**
 * Rows of columns and bookmark cards under what others do meanwhile: a row two people
 * each added a column to at once, the row whose own button was pressed, an address
 * whose card comes back after the text above it changed, an address of a card the
 * reader may see, and a title of emoji cut to the card's length.
 */
import { Editor } from '@tiptap/core';
import { TextSelection } from '@tiptap/pm/state';
import { marked } from 'marked';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { sanitizeBookmarkAttrs, type BookmarkCardAttrs } from '$lib/editor/bookmark-card-draw.ts';
import type { BookmarkCardOptions } from '$lib/editor/bookmark-card.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import { markdownToBlocks } from '$lib/editor/markdown.ts';
import type { ReferenceOptions } from '$lib/editor/reference.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';
import type { ChoiceList } from '$lib/editor/suggestion-list.ts';

const SEEN = '01930000-0000-7000-8000-00000000b001';
const CARD_ADDRESS = `https://app.example/w/ws/boards/b/v/${SEEN}`;
const WEB_ADDRESS = 'https://example.com/a';

const para = (words?: string): DocNode =>
  words ? { type: 'paragraph', content: [{ type: 'text', text: words }] } : { type: 'paragraph' };
const col = (...blocks: DocNode[]): DocNode => ({ type: 'columnItem', content: blocks });
const row = (...items: DocNode[]): DocNode => ({ type: 'columnList', content: items });
const doc = (...blocks: DocNode[]): DocNode => ({ type: 'doc', content: blocks });

let editor: Editor | undefined;

afterEach(() => {
  vi.unstubAllGlobals();
  editor?.destroy();
  editor = undefined;
  document.body.replaceChildren();
});

function create(
  content: DocNode,
  given: { reference?: Partial<ReferenceOptions>; bookmark?: BookmarkCardOptions } = {},
): Editor {
  editor = new Editor({
    element: document.body.appendChild(document.createElement('div')),
    extensions: bodyExtensions(given),
    content,
  });
  return editor;
}

const stored = (target: Editor): DocNode => toStoredDoc(target.getJSON() as DocNode);
const textOf = (node: DocNode | undefined): string =>
  node?.text ?? (node?.content ?? []).map(textOf).join('|');

/** Pastes text the way a browser reports it; whether the editor took it as its own. */
function paste(target: Editor, value: string): boolean {
  // The editor pastes the text again as a paste of its own, which the page here has none of.
  vi.stubGlobal('ClipboardEvent', class extends Event {});
  const event = new Event('paste', { bubbles: true, cancelable: true }) as Event & {
    clipboardData: { files: File[]; getData: (type: string) => string };
  };
  event.clipboardData = { files: [], getData: (type) => (type === 'text/plain' ? value : '') };
  return Boolean(
    target.view.someProp('handlePaste', (handle) =>
      handle(target.view, event as unknown as ClipboardEvent, target.state.doc.slice(0, 0)),
    ),
  );
}

/** A list of choices that remembers how often it opened, and chooses when told to. */
function choices(): {
  list: () => ChoiceList;
  opened: () => number;
  choose: (value: string) => void;
} {
  let opened = 0;
  let take: ((entry: { value: string; label: string }) => void) | undefined;
  return {
    list: () => ({
      open: (_view, _entries, choose) => {
        opened += 1;
        take = choose;
      },
      keyDown: () => false,
      close: () => undefined,
    }),
    opened: () => opened,
    choose: (value) => {
      take?.({ value, label: value });
    },
  };
}

describe('a row of columns', () => {
  it('keeps one column, or four, as two who edit it at once leave it', () => {
    expect(validateDoc(doc(row(col(para('only')))))).toEqual([]);
    expect(
      validateDoc(doc(row(col(para('1')), col(para('2')), col(para('3')), col(para('4'))))),
    ).toEqual([]);
    expect(validateDoc(doc({ type: 'columnList' }))).not.toEqual([]);
  });

  it('is changed by its own button, whichever row the caret is in', () => {
    const target = create(
      doc(
        row(col(para('A1')), col(para('A2')), col(para('A3'))),
        row(col(para('B1')), col(para('B2')), col(para('B3'))),
      ),
    );
    const first = target.state.doc.child(0);
    // The caret in the first row's second column.
    const inA2 = 1 + first.child(0).nodeSize + 2;
    target.view.dispatch(
      target.state.tr.setSelection(TextSelection.create(target.state.doc, inA2)),
    );
    expect(target.commands.removeColumn({ listPos: first.nodeSize })).toBe(true);
    const [a, b] = stored(target).content ?? [];
    expect(a?.content).toHaveLength(3);
    expect(b?.content?.map((column) => column.content?.map(textOf))).toEqual([
      ['B1'],
      ['B2', 'B3'],
    ]);
  });

  it('keeps the reading order when its first column goes', () => {
    const target = create(doc(row(col(para('1')), col(para('2')), col(para('3')))));
    expect(target.commands.removeColumn({ listPos: 0, itemIndex: 0 })).toBe(true);
    expect(
      stored(target).content?.[0]?.content?.map((column) => column.content?.map(textOf)),
    ).toEqual([['1', '2'], ['3']]);
  });

  it('leaves the caret after the text of the paragraph made into columns', () => {
    const target = create(doc(para('Plan')));
    target.commands.setTextSelection(5);
    expect(target.commands.setColumns(2)).toBe(true);
    target.commands.insertContent('x');
    expect(textOf(stored(target).content?.[0])).toBe('Planx|');
  });
});

describe('a row of columns in Markdown', () => {
  it('that cannot be a row is read as its blocks, and the reading says so', () => {
    const read = markdownToBlocks(':::columns\n\nonly\n\n:::');
    expect(read.content.map((node) => node.type)).toEqual(['paragraph']);
    expect(read.notes.columns).toBe(1);
  });

  it('that is never closed is a line of text, and what follows is read as it stands', () => {
    const read = markdownToBlocks(
      'Use :::columns like this:\n\n:::columns\n\nleft\n\n:::column\n\nright',
    );
    expect(read.content.map((node) => node.type)).toEqual([
      'paragraph',
      'paragraph',
      'paragraph',
      'paragraph',
      'paragraph',
    ]);
    expect(read.content[1]?.content?.[0]?.text).toBe(':::columns');
  });

  it('nested as deep as a paste makes it is read as its blocks, with no call as deep', () => {
    const depth = 20_000;
    const read = markdownToBlocks(
      `:::columns\n\nleft\n\n:::column\n\n${':::columns\n\n'.repeat(depth)}inner\n\n${':::\n\n'.repeat(depth)}:::`,
    );
    expect(read.content).toHaveLength(1);
    const [left, right] = read.content[0]?.content ?? [];
    expect(left?.content?.map((node) => node.content?.[0]?.text)).toEqual(['left']);
    expect(right?.content?.map((node) => node.content?.[0]?.text)).toEqual(['inner']);
  });

  it('whose openers nothing closes is read in one pass over the text', () => {
    const openers = 2_000;
    const reads = { count: 0 };
    const lexer = marked.lexer.bind(marked);
    const spy = vi.spyOn(marked, 'lexer').mockImplementation((text, options) => {
      const tokens = lexer(text, options);
      return new Proxy(tokens, {
        get(target, key, receiver) {
          if (typeof key === 'string' && /^\d+$/.test(key)) reads.count += 1;
          return Reflect.get(target, key, receiver) as unknown;
        },
      });
    });
    try {
      const read = markdownToBlocks(':::columns\n\n'.repeat(openers));
      expect(read.content).toHaveLength(openers);
    } finally {
      spy.mockRestore();
    }
    // Each opener is looked at a few times, not once for every one after it.
    expect(reads.count).toBeLessThan(openers * 8);
  });
});

describe('a pasted address', () => {
  it('of a card the reader may see is a reference, offered as no bookmark', () => {
    const offered = choices();
    const target = create(doc(para()), {
      reference: { named: (address) => address.split('/v/')[1], seen: () => Promise.resolve(true) },
      bookmark: { choices: offered.list, unfurl: () => Promise.reject(new Error('no egress')) },
    });
    expect(paste(target, CARD_ADDRESS)).toBe(true);
    expect(offered.opened()).toBe(0);
    expect(paste(target, WEB_ADDRESS)).toBe(true);
    expect(offered.opened()).toBe(1);
  });

  it('becomes its card where it is when the unfurl comes back, after the text above it changed', async () => {
    const offered = choices();
    let answer: ((attrs: BookmarkCardAttrs) => void) | undefined;
    const target = create(doc(para('above'), para()), {
      bookmark: {
        choices: offered.list,
        unfurl: () =>
          new Promise((resolve) => {
            answer = resolve;
          }),
      },
    });
    target.commands.setTextSelection(target.state.doc.content.size - 1);
    expect(paste(target, WEB_ADDRESS)).toBe(true);
    offered.choose('card');
    // Someone writes above the address while its page is read.
    target.view.dispatch(target.state.tr.insertText('more ', 1));
    answer?.({ url: WEB_ADDRESS, domain: 'example.com', title: 'A page' });
    await vi.waitFor(() => {
      expect(stored(target).content?.map((node) => node.type)).toEqual([
        'paragraph',
        'bookmarkCard',
      ]);
    });
    expect(textOf(stored(target).content?.[0])).toBe('more above');
  });
});

describe('a bookmark card', () => {
  it('has a title of emoji cut between whole characters, within the length the card takes', () => {
    const clean = sanitizeBookmarkAttrs({
      url: WEB_ADDRESS,
      domain: 'example.com',
      title: '😀'.repeat(300),
    });
    const title = clean?.title ?? '';
    expect(title.length).toBeLessThanOrEqual(240);
    expect(title.endsWith('…')).toBe(true);
    expect(
      /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/.test(title),
    ).toBe(false);
  });
});
