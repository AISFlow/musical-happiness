/**
 * The highlights of the articles read here: made, changed, taken away, and made cards of.
 *
 * The article may be left before the server answers, and a list or an article asked for before
 * a change may be answered after it. What was changed here stands all the same, so that neither
 * the highlights nor how many of them an article has, which narrows the list, go back to what
 * they were (`detail`, `counted`).
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { FsrsCardKind } from '$lib/state/fsrs-types.ts';
import type {
  HighlightColor,
  ReaderCardText,
  ReaderHighlight,
  ReaderItem,
  ReaderItemDetail,
} from '$lib/state/reader-types.ts';

import type { ReaderStore } from './reader-store.svelte.ts';

const placeOf = ({ itemId, id }: ReaderHighlight) => ({ itemId, highlightId: id });

export class ReaderHighlighting {
  readonly #store: ReaderStore;
  /** The highlights of each article read, as they are now, and which change made them so. */
  readonly #known = new Map<string, { at: number; all: ReaderHighlight[] }>();

  constructor(store: ReaderStore) {
    this.#store = store;
  }

  /** An article asked for after the change `since`, with what was changed of it later. */
  detail(read: ReaderItemDetail, since: number): ReaderItemDetail {
    const known = this.#known.get(read.item.id);
    if (known && known.at > since) {
      return { ...read, item: this.counted(read.item, since), highlights: known.all };
    }
    this.#known.set(read.item.id, { at: known?.at ?? 0, all: read.highlights });
    return read;
  }

  /** An article of a list asked for after the change `since`, with as many highlights as it has. */
  counted(item: ReaderItem, since: number): ReaderItem {
    const known = this.#known.get(item.id);
    return known && known.at > since ? { ...item, highlightCount: known.all.length } : item;
  }

  #update(itemId: string, update: (all: ReaderHighlight[]) => ReaderHighlight[]): void {
    const store = this.#store;
    const open = store.open?.item.id === itemId ? store.open : undefined;
    const before = open?.highlights ?? this.#known.get(itemId)?.all;
    if (!before) return;
    const all = update(before);
    const highlightCount = all.length;
    store.changes += 1;
    this.#known.set(itemId, { at: store.changes, all });
    if (open) store.open = { ...open, item: { ...open.item, highlightCount }, highlights: all };
    store.items = store.items.map((one) => (one.id === itemId ? { ...one, highlightCount } : one));
  }

  #keep(kept: ReaderHighlight): void {
    this.#update(kept.itemId, (all) => all.map((one) => (one.id === kept.id ? kept : one)));
  }

  /** Highlights a passage of the article open. */
  async add(
    passage: { start: number; end: number; text: string },
    note: string,
    color: HighlightColor,
  ): Promise<ReaderHighlight | undefined> {
    const itemId = this.#store.open?.item.id;
    if (!itemId) return undefined;
    const body = {
      quoteText: passage.text,
      note,
      color,
      startOffset: passage.start,
      endOffset: passage.end,
    };
    const made = await this.#store.doing(
      (api) => api.highlight(this.#store.workspaceId, itemId, body),
      () => m.reader_notice_highlighted(),
    );
    if (made) this.#update(itemId, (all) => [...all.filter(({ id }) => id !== made.id), made]);
    return made;
  }

  async remove(highlight: ReaderHighlight): Promise<void> {
    const done = await this.#store.doing(
      (api) =>
        api.deleteHighlight(this.#store.workspaceId, placeOf(highlight)).then(() => true as const),
      () => m.reader_notice_unhighlighted(),
    );
    if (done) this.#update(highlight.itemId, (all) => all.filter(({ id }) => id !== highlight.id));
  }

  /** Changes the note or colour of the reader's own highlight; whether it was kept. */
  async edit(
    highlight: ReaderHighlight,
    change: { note?: string; color?: HighlightColor },
  ): Promise<boolean> {
    const kept = await this.#store.doing(
      (api) => api.patchHighlight(this.#store.workspaceId, placeOf(highlight), change),
      () => m.reader_notice_highlight_saved(),
    );
    if (kept) this.#keep(kept);
    return kept !== undefined;
  }

  /** Makes the card of the reader's own highlight in one press, as the server drafts it. */
  async makeCard(highlight: ReaderHighlight): Promise<void> {
    const made = await this.#store.doing(
      (api) => api.makeCard(this.#store.workspaceId, placeOf(highlight), 'qa'),
      (card) => (card.created ? m.reader_notice_card_made() : m.reader_notice_card_kept()),
    );
    if (made) this.#keep(made.highlight);
  }

  /**
   * Makes the card of the reader's own highlight as it was drafted. False where the highlight
   * had one already: that one stays, and nothing of `text` is kept. Throws what refuses it.
   */
  async saveCard(
    highlight: ReaderHighlight,
    kind: FsrsCardKind,
    text: ReaderCardText,
  ): Promise<boolean> {
    const api = await this.#store.api();
    const made = await api.makeCard(this.#store.workspaceId, placeOf(highlight), kind, text);
    this.#keep(made.highlight);
    return made.created;
  }
}
