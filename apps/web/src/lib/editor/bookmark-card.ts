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

import BookmarkCardView from './BookmarkCardView.svelte';
import { LINK_ATTRIBUTES } from './drawing.ts';
import type { DocNode } from './schema.ts';
import {
  BOOKMARK_DESCRIPTION_MAX,
  BOOKMARK_DOMAIN_MAX,
  BOOKMARK_SITE_NAME_MAX,
  BOOKMARK_TITLE_MAX,
  isWebUrl,
} from './schema-rules.ts';
import type { SlashEntry } from './slash-menu.ts';
import type { ChoiceList } from './suggestion-list.ts';

export const BOOKMARK_CARD = 'bookmarkCard';

export interface BookmarkCardAttrs {
  url: string;
  domain: string;
  title: string;
  description?: string | null | undefined;
  siteName?: string | null | undefined;
}

export type UnfurlBookmarkFn = (url: string) => Promise<BookmarkCardAttrs>;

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

function clampText(raw: unknown, max: number): string {
  if (typeof raw !== 'string') return '';
  const collapsed = raw.replace(/\s+/g, ' ').trim();
  return collapsed.length <= max ? collapsed : `${collapsed.slice(0, Math.max(0, max - 1))}…`;
}

export function sanitizeBookmarkAttrs(input: BookmarkCardAttrs): BookmarkCardAttrs | undefined {
  if (!isWebUrl(input.url)) return undefined;
  const domain = clampText(input.domain, BOOKMARK_DOMAIN_MAX).toLowerCase();
  if (domain === '') return undefined;
  const title = clampText(input.title, BOOKMARK_TITLE_MAX) || domain;
  const description = clampText(input.description, BOOKMARK_DESCRIPTION_MAX);
  const siteName = clampText(input.siteName, BOOKMARK_SITE_NAME_MAX);
  return {
    url: input.url,
    domain,
    title,
    description: description !== '' ? description : null,
    siteName: siteName !== '' ? siteName : null,
  };
}

/** Builds a clean domain-only fallback card when unfurl is unavailable or refused. */
export function fallbackBookmarkOf(rawUrl: string): BookmarkCardAttrs | undefined {
  const trimmed = rawUrl.trim();
  if (trimmed === '' || /\s/.test(trimmed)) return undefined;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return undefined;
    if (parsed.username !== '' || parsed.password !== '') return undefined;
    const href = parsed.href;
    const domain = parsed.hostname.toLowerCase().slice(0, BOOKMARK_DOMAIN_MAX);
    if (!isWebUrl(href) || domain === '') return undefined;
    return { url: href, domain, title: domain, description: null, siteName: null };
  } catch {
    return undefined;
  }
}

/** Resolves `rawUrl` via `unfurl`, falling back to a domain card on any failure. */
export async function resolveBookmark(
  rawUrl: string,
  unfurl?: UnfurlBookmarkFn,
): Promise<BookmarkCardAttrs | undefined> {
  const fallback = fallbackBookmarkOf(rawUrl);
  if (!fallback) return undefined;
  if (!unfurl) return fallback;
  try {
    const metadata = await unfurl(fallback.url);
    return sanitizeBookmarkAttrs(metadata) ?? fallback;
  } catch {
    return fallback;
  }
}

/** Shared DOM builder for `render-blocks.ts` (`BodyView`) and `BookmarkCard` (`BodyEditor`). */
export function drawBookmarkCard(page: Document, node: DocNode): HTMLElement | undefined {
  const url = typeof node.attrs?.url === 'string' ? node.attrs.url : '';
  const domain = typeof node.attrs?.domain === 'string' ? node.attrs.domain : '';
  const title = typeof node.attrs?.title === 'string' ? node.attrs.title : '';
  if (!isWebUrl(url) || domain === '' || title === '') return undefined;
  const description = typeof node.attrs?.description === 'string' ? node.attrs.description : '';
  const siteName = typeof node.attrs?.siteName === 'string' ? node.attrs.siteName : '';

  const root = page.createElement('div');
  root.className = 'doc-bookmark-card';
  root.setAttribute('data-bookmark-card', '');
  fillBookmarkCardDom(page, root, { url, domain, title, description, siteName });
  return root;
}

function fillBookmarkCardDom(
  page: Document,
  root: HTMLElement,
  attrs: Required<Record<'url' | 'domain' | 'title' | 'description' | 'siteName', string>>,
): void {
  const link = page.createElement('a');
  link.className = 'doc-bookmark-card-link';
  for (const [k, v] of Object.entries(LINK_ATTRIBUTES)) link.setAttribute(k, v);
  link.setAttribute('href', attrs.url);

  const titleEl = page.createElement('span');
  titleEl.className = 'doc-bookmark-card-title';
  titleEl.textContent = attrs.title;
  link.append(titleEl);

  if (attrs.description !== '') {
    const descEl = page.createElement('span');
    descEl.className = 'doc-bookmark-card-description';
    descEl.textContent = attrs.description;
    link.append(descEl);
  }

  const metaEl = page.createElement('span');
  metaEl.className = 'doc-bookmark-card-meta';
  const domainEl = page.createElement('span');
  domainEl.className = 'doc-bookmark-card-domain';
  domainEl.textContent = attrs.domain;
  metaEl.append(domainEl);

  if (attrs.siteName !== '' && attrs.siteName.toLowerCase() !== attrs.domain.toLowerCase()) {
    const siteEl = page.createElement('span');
    siteEl.className = 'doc-bookmark-card-site';
    siteEl.textContent = attrs.siteName;
    metaEl.append(siteEl);
  }
  link.append(metaEl);
  root.replaceChildren(link);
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

interface PastedUrl {
  key: number;
  from: number;
  to: number;
  url: string;
}

type PasteMeta = { add: PastedUrl } | { done: number };
const pasteKey = new PluginKey<PastedUrl | undefined>('bookmarkPaste');

function inCode(state: EditorState): boolean {
  const { $from } = state.selection;
  return Boolean($from.parent.type.spec.code) || $from.marks().some((mk) => mk.type.spec.code);
}

function standing(state: EditorState, pasted: PastedUrl): boolean {
  return (
    pasted.from < pasted.to &&
    pasted.to <= state.doc.content.size &&
    state.doc.textBetween(pasted.from, pasted.to) === pasted.url &&
    state.selection.empty &&
    state.selection.from === pasted.to
  );
}

async function convertPastedUrl(
  editor: Editor,
  view: EditorView,
  pasted: PastedUrl,
  unfurl?: UnfurlBookmarkFn,
): Promise<void> {
  const attrs = await resolveBookmark(pasted.url, unfurl);
  if (!attrs || view.isDestroyed || !editor.isEditable) return;
  const current = pasteKey.getState(view.state) ?? pasted;
  const stillThere =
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
}

function createBookmarkPastePlugin(editor: Editor, options: BookmarkCardOptions): Plugin {
  let seq = 0;
  let openOffer: { pasted: PastedUrl; list: ChoiceList } | undefined;

  const closeOffer = (view?: EditorView): void => {
    if (!openOffer) return;
    const { pasted, list } = openOffer;
    openOffer = undefined;
    list.close();
    if (view && !view.isDestroyed && pasteKey.getState(view.state)?.key === pasted.key) {
      view.dispatch(view.state.tr.setMeta(pasteKey, { done: pasted.key } satisfies PasteMeta));
    }
  };

  return new Plugin<PastedUrl | undefined>({
    key: pasteKey,
    state: {
      init: () => undefined,
      apply(tr, held) {
        const meta = tr.getMeta(pasteKey) as PasteMeta | undefined;
        if (meta && 'add' in meta) return meta.add;
        if (!held || (meta && 'done' in meta && meta.done === held.key)) return undefined;
        if (!tr.docChanged) return held;
        return { ...held, from: tr.mapping.map(held.from, 1), to: tr.mapping.map(held.to, -1) };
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
      handlePaste(view, event) {
        if (!options.choices || !view.state.selection.empty || inCode(view.state)) return false;
        const raw = event.clipboardData?.getData('text/plain').trim() ?? '';
        const fallback = fallbackBookmarkOf(raw);
        if (!fallback || (raw !== fallback.url.replace(/\/$/, '') && raw !== fallback.url)) {
          if (!fallback || !/^https?:\/\/\S+$/i.test(raw)) return false;
        }
        if (!bookmarkInsertPlace(view.state.selection)) return false;
        closeOffer(view);
        const from = view.state.selection.from;
        view.pasteText(raw);
        seq += 1;
        const pasted: PastedUrl = { key: seq, from, to: view.state.selection.from, url: raw };
        view.dispatch(view.state.tr.setMeta(pasteKey, { add: pasted } satisfies PasteMeta));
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
            closeOffer(view);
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

interface PromptStorage {
  openPrompt: () => boolean;
  closePrompt: () => void;
  unfurl: UnfurlBookmarkFn | undefined;
}

export const BookmarkCard = Node.create<BookmarkCardOptions, PromptStorage>({
  name: BOOKMARK_CARD,
  group: 'block',
  atom: true,
  selectable: true,

  addOptions() {
    return { unfurl: undefined, choices: undefined };
  },

  addStorage() {
    return {
      unfurl: undefined,
      openPrompt: () => false,
      closePrompt: () => undefined,
    };
  },

  onCreate() {
    this.storage.unfurl = this.options.unfurl;
    let hostEl: HTMLDivElement | undefined;
    let mounted: Record<string, unknown> | undefined;

    const close = (): void => {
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
      const parent = this.editor.view.dom.parentElement;
      if (!parent || !this.editor.isEditable) return false;
      hostEl = document.createElement('div');
      parent.insertBefore(hostEl, this.editor.view.dom.nextSibling);
      mounted = mount(BookmarkCardView, {
        target: hostEl,
        props: {
          onSubmit: async (targetUrl: string) => {
            const attrs = await resolveBookmark(targetUrl, this.options.unfurl);
            close();
            if (attrs && !this.editor.isDestroyed) {
              this.editor.chain().focus().setBookmarkCard(attrs).run();
            }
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
