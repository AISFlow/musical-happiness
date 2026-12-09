/**
 * `/북마크` web preview card node (`bookmarkCard`), standalone URL paste choice
 * (`"링크로 유지"` vs `"북마크 카드로 변환"`), and inline `/북마크` composer host.
 *
 * Metadata is resolved through the server's SSRF-safe `/bookmarks/unfurl`
 * endpoint (zero third-party image/favicon hotlinks; graceful domain fallback
 * on offline/403/422 failure).
 */
import { mergeAttributes, Node, type Editor } from '@tiptap/core';
import {
  NodeSelection,
  Plugin,
  PluginKey,
  type EditorState,
  type Selection,
} from '@tiptap/pm/state';
import type { EditorView } from '@tiptap/pm/view';
import { mount, unmount } from 'svelte';

import { m } from '$lib/i18n/paraglide/messages.js';

import {
  BOOKMARK_CARD,
  fallbackBookmarkOf,
  fillBookmarkCardDom,
  resolveBookmark,
  sanitizeBookmarkAttrs,
  type BookmarkCardAttrs,
  type UnfurlBookmarkFn,
} from './bookmark-card-draw.ts';
import BookmarkCardView from './BookmarkCardView.svelte';
import { isWebUrl } from './schema-rules.ts';
import type { SlashEntry } from './slash-menu.ts';
import type { ChoiceList } from './suggestion-list.ts';

export {
  BOOKMARK_CARD,
  fallbackBookmarkOf,
  resolveBookmark,
  type BookmarkCardAttrs,
  type UnfurlBookmarkFn,
} from './bookmark-card-draw.ts';

export interface BookmarkCardOptions {
  unfurl?: UnfurlBookmarkFn | undefined;
  choices?: (() => ChoiceList) | undefined;
}

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    bookmarkCard: {
      /** Inserts a validated `/북마크` web preview card at or after the active block. */
      setBookmarkCard: (attrs: BookmarkCardAttrs) => ReturnType;
    };
  }
}

const STARTS_WITH_PARA = new Set(['listItem', 'taskItem']);

export function bookmarkInsertPlace(
  selection: Selection,
): { from: number; to: number } | undefined {
  const cardType = selection.$from.doc.type.schema.nodes[BOOKMARK_CARD];
  if (!cardType) return undefined;
  if (selection instanceof NodeSelection) {
    const parent = selection.$from.parent;
    return parent.type.contentMatch.matchType(cardType)
      ? { from: selection.to, to: selection.to }
      : undefined;
  }
  const { $from } = selection;
  if ($from.depth < 1 || !$from.parent.isTextblock) return undefined;
  const holder = $from.node($from.depth - 1);
  const index = $from.index($from.depth - 1);
  const match = holder.contentMatchAt(index);
  const empty = $from.parent.type.name === 'paragraph' && $from.parent.content.size === 0;
  const canReplace =
    empty &&
    !(STARTS_WITH_PARA.has(holder.type.name) && index === 0) &&
    Boolean(match.matchType(cardType));
  if (canReplace) return { from: $from.before(), to: $from.after() };
  const afterMatch = holder.contentMatchAt(index + 1);
  return afterMatch.matchType(cardType) ? { from: $from.after(), to: $from.after() } : undefined;
}

/**
 * A place held across the edits made while an unfurl is awaited, mapped through each
 * of them: an address pasted (`from`..`to`, whose text is `url`), or the caret where
 * the `/북마크` prompt was opened (`from` = `to`, no `url`). It is let go of when what
 * waited for it is done.
 */
interface HeldPlace {
  key: number;
  from: number;
  to: number;
  url?: string | undefined;
}

type HeldMeta = { add: HeldPlace } | { done: number };
const heldKey = new PluginKey<HeldPlace[]>('bookmarkPlaces');
let places = 0;

function holdPlace(view: EditorView, from: number, to: number, url?: string): HeldPlace {
  places += 1;
  const place: HeldPlace = { key: places, from, to, url };
  view.dispatch(view.state.tr.setMeta(heldKey, { add: place } satisfies HeldMeta));
  return place;
}

function letGo(view: EditorView, key: number): void {
  if (view.isDestroyed || !heldKey.getState(view.state)?.some((each) => each.key === key)) return;
  view.dispatch(view.state.tr.setMeta(heldKey, { done: key } satisfies HeldMeta));
}

/** Where the place `key` is now, if it is still held. */
function heldAt(state: EditorState, key: number): HeldPlace | undefined {
  return heldKey.getState(state)?.find((each) => each.key === key);
}

function inCode(state: EditorState): boolean {
  const { $from } = state.selection;
  return Boolean($from.parent.type.spec.code) || $from.marks().some((mk) => mk.type.spec.code);
}

function standing(state: EditorState, pasted: HeldPlace): boolean {
  return (
    pasted.from < pasted.to &&
    pasted.to <= state.doc.content.size &&
    state.doc.textBetween(pasted.from, pasted.to) === pasted.url &&
    state.selection.empty &&
    state.selection.from === pasted.to
  );
}

/**
 * Replaces the pasted address with its card once it is unfurled, where the address is
 * then: the range is held, and mapped through every edit made meanwhile, by the
 * writer or by others, until the card is in.
 */
async function convertPastedUrl(
  editor: Editor,
  view: EditorView,
  pasted: HeldPlace,
  unfurl?: UnfurlBookmarkFn,
): Promise<void> {
  try {
    const attrs = await resolveBookmark(pasted.url ?? '', unfurl);
    if (!attrs || view.isDestroyed || !editor.isEditable) return;
    const current = heldAt(view.state, pasted.key);
    const stillThere =
      current !== undefined &&
      current.from < current.to &&
      current.to <= view.state.doc.content.size &&
      view.state.doc.textBetween(current.from, current.to) === pasted.url;
    if (!stillThere) return;
    editor
      .chain()
      .focus()
      .deleteRange({ from: current.from, to: current.to })
      .setBookmarkCard(attrs)
      .run();
  } finally {
    letGo(view, pasted.key);
  }
}

/** An address alone on the clipboard, `http(s)://` and nothing else, or `undefined`. */
function pastedAddress(event: ClipboardEvent): string | undefined {
  const raw = event.clipboardData?.getData('text/plain').trim() ?? '';
  return /^https?:\/\/\S+$/i.test(raw) && fallbackBookmarkOf(raw) ? raw : undefined;
}

function createBookmarkPastePlugin(editor: Editor, options: BookmarkCardOptions): Plugin {
  let openOffer: { pasted: HeldPlace; list: ChoiceList } | undefined;

  const closeOffer = (view?: EditorView, keep = false): void => {
    if (!openOffer) return;
    const { pasted, list } = openOffer;
    openOffer = undefined;
    list.close();
    if (view && !keep) letGo(view, pasted.key);
  };

  return new Plugin<HeldPlace[]>({
    key: heldKey,
    state: {
      init: () => [],
      apply(tr, held) {
        const meta = tr.getMeta(heldKey) as HeldMeta | undefined;
        let next = held;
        if (tr.docChanged) {
          next = next.map((each) =>
            each.from === each.to
              ? { ...each, from: tr.mapping.map(each.from), to: tr.mapping.map(each.to) }
              : { ...each, from: tr.mapping.map(each.from, 1), to: tr.mapping.map(each.to, -1) },
          );
        }
        if (meta && 'add' in meta) next = [...next, meta.add];
        if (meta && 'done' in meta) next = next.filter((each) => each.key !== meta.done);
        return next;
      },
    },
    view: () => ({
      update(view) {
        if (openOffer && !standing(view.state, openOffer.pasted)) closeOffer(view);
      },
      destroy() {
        closeOffer();
      },
    }),
    props: {
      // An address of a card the reader may see is a reference (`reference.ts`), whose
      // paste handler runs first: this extension's priority is below it.
      handlePaste(view, event) {
        if (!options.choices || !view.state.selection.empty || inCode(view.state)) return false;
        const raw = pastedAddress(event);
        if (raw === undefined || !bookmarkInsertPlace(view.state.selection)) return false;
        closeOffer(view);
        const from = view.state.selection.from;
        view.pasteText(raw);
        const pasted = holdPlace(view, from, view.state.selection.from, raw);
        const list = options.choices();
        openOffer = { pasted, list };
        const at = view.coordsAtPos(pasted.to);
        list.open(
          view,
          [
            { value: 'link', label: m.editor_bookmark_as_link() },
            { value: 'card', label: m.editor_bookmark_as_card() },
          ],
          (chosen) => {
            const takeCard = chosen.value === 'card';
            closeOffer(view, takeCard);
            if (takeCard) void convertPastedUrl(editor, view, pasted, options.unfurl);
          },
          new DOMRect(at.left, at.top, 0, at.bottom - at.top),
        );
        return true;
      },
      handleKeyDown(view, event) {
        if (!openOffer) return false;
        const handled = openOffer.list.keyDown(event);
        if (event.key === 'Escape' && handled) closeOffer(view);
        return handled;
      },
      handleDOMEvents: {
        blur(view) {
          closeOffer(view);
          return false;
        },
      },
    },
  });
}

/**
 * Puts the card at the place the prompt was opened from, as it is now, or, if that is
 * no longer in a line of text, wherever the caret is.
 */
function insertAtHeld(editor: Editor, held: HeldPlace, attrs: BookmarkCardAttrs): void {
  const { doc } = editor.state;
  const inText = held.from <= doc.content.size && doc.resolve(held.from).parent.isTextblock;
  const chain = editor.chain().focus();
  (inText ? chain.setTextSelection(held.from) : chain).setBookmarkCard(attrs).run();
}

interface PromptStorage {
  openPrompt: () => boolean;
  closePrompt: () => void;
}

export const BookmarkCard = Node.create<BookmarkCardOptions, PromptStorage>({
  name: BOOKMARK_CARD,
  group: 'block',
  atom: true,
  selectable: true,
  // Below `Reference`, whose paste handler must see an address before this one does.
  priority: 90,

  addOptions() {
    return { unfurl: undefined, choices: undefined };
  },

  addStorage() {
    return {
      openPrompt: () => false,
      closePrompt: () => undefined,
    };
  },

  onCreate() {
    let hostEl: HTMLDivElement | undefined;
    let mounted: Record<string, unknown> | undefined;
    // Each prompt is its own: one closed or replaced while its unfurl is awaited
    // inserts nothing and closes no other.
    let prompts = 0;
    let held: HeldPlace | undefined;

    const close = (): void => {
      prompts += 1;
      if (held) letGo(this.editor.view, held.key);
      held = undefined;
      if (mounted) {
        void unmount(mounted);
        mounted = undefined;
      }
      hostEl?.remove();
      hostEl = undefined;
    };

    this.storage.closePrompt = close;
    this.storage.openPrompt = () => {
      close();
      const { view } = this.editor;
      const parent = view.dom.parentElement;
      if (!parent || !this.editor.isEditable) return false;
      const mine = prompts;
      const caret = view.state.selection.from;
      const place = holdPlace(view, caret, caret);
      held = place;
      hostEl = document.createElement('div');
      parent.insertBefore(hostEl, view.dom.nextSibling);
      mounted = mount(BookmarkCardView, {
        target: hostEl,
        props: {
          onSubmit: async (targetUrl: string) => {
            const attrs = await resolveBookmark(targetUrl, this.options.unfurl);
            if (mine !== prompts || this.editor.isDestroyed) return;
            const at = heldAt(this.editor.state, place.key) ?? place;
            close();
            if (attrs) insertAtHeld(this.editor, at, attrs);
          },
          onCancel: () => {
            close();
            if (!this.editor.isDestroyed) this.editor.commands.focus();
          },
        },
      });
      return true;
    };
  },

  onDestroy() {
    this.storage.closePrompt();
  },

  addAttributes() {
    return {
      url: { default: null },
      domain: { default: null },
      title: { default: null },
      description: { default: null },
      siteName: { default: null },
    };
  },

  parseHTML() {
    return [{ tag: 'div[data-bookmark-card]' }];
  },

  renderHTML({ HTMLAttributes }) {
    return [
      'div',
      mergeAttributes(HTMLAttributes, { class: 'doc-bookmark-card', 'data-bookmark-card': '' }),
    ];
  },

  addCommands() {
    return {
      setBookmarkCard:
        (rawAttrs) =>
        ({ tr, dispatch }) => {
          const clean = sanitizeBookmarkAttrs(rawAttrs);
          const type = tr.doc.type.schema.nodes[BOOKMARK_CARD];
          const place = bookmarkInsertPlace(tr.selection);
          if (!clean || !type || !place) return false;
          if (dispatch) {
            tr.replaceWith(place.from, place.to, type.create(clean));
            tr.setSelection(NodeSelection.create(tr.doc, place.from)).scrollIntoView();
          }
          return true;
        },
    };
  },

  addProseMirrorPlugins() {
    return [createBookmarkPastePlugin(this.editor, this.options)];
  },

  addNodeView() {
    return ({ node }) => {
      const page = document;
      const dom = page.createElement('div');
      dom.className = 'doc-bookmark-card';
      dom.setAttribute('data-bookmark-card', '');
      const paint = (attrs: Record<string, unknown>): void => {
        const url = typeof attrs.url === 'string' && isWebUrl(attrs.url) ? attrs.url : '';
        const domain = typeof attrs.domain === 'string' ? attrs.domain : '';
        const title = typeof attrs.title === 'string' ? attrs.title : domain;
        const description = typeof attrs.description === 'string' ? attrs.description : '';
        const siteName = typeof attrs.siteName === 'string' ? attrs.siteName : '';
        if (url !== '' && domain !== '') {
          fillBookmarkCardDom(page, dom, { url, domain, title, description, siteName });
        } else {
          dom.replaceChildren();
        }
      };
      paint(node.attrs);
      return {
        dom,
        update(updated) {
          if (updated.type.name !== BOOKMARK_CARD) return false;
          paint(updated.attrs);
          return true;
        },
      };
    };
  },
});

/** Slash menu entry `/북마크` (`/bookmark`), offered wherever a bookmark card may stand. */
export function bookmarkEntry(editor: Editor): SlashEntry[] {
  if (!editor.isEditable || !bookmarkInsertPlace(editor.state.selection)) return [];
  return [
    {
      value: 'bookmark',
      label: m.editor_slash_bookmark(),
      words: [
        'bookmark',
        'link',
        'preview',
        'unfurl',
        'url',
        'web',
        '북마크',
        '웹',
        '링크',
        '카드',
      ],
      run: (chosen) => {
        const storage = (chosen.storage as unknown as { bookmarkCard?: PromptStorage })
          .bookmarkCard;
        return storage ? storage.openPrompt() : false;
      },
    },
  ];
}
