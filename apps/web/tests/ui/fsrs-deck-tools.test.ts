/**
 * The deck's filters, search and Markdown (`FsrsDeckToolbar`), and what a session ends on
 * (`FsrsSessionSummary`): the figures of its answers and another round of the missed cards.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { marked } from 'marked';
import { afterEach, describe, expect, it, vi } from 'vitest';

import FsrsDeckPanel from '$lib/features/fsrs/FsrsDeckPanel.svelte';
import FsrsReviewSession from '$lib/features/fsrs/FsrsReviewSession.svelte';
import { textMarkdown } from '$lib/logic/fsrs-export.ts';
import { FsrsStore } from '$lib/state/fsrs.svelte.ts';
import type { FsrsCardView } from '$lib/state/fsrs-types.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

async function opened() {
  const { world, readerId } = seedWorld([]);
  const backend = new MemoryBackend(world, readerId);
  const workspace = new Workspace({ backend, locale: () => 'en-US' });
  const workspaceId = (await backend.workspaces())[0]?.id ?? '';
  const api = await backend.fsrs();
  const make = (front: string, back = 'Answer', tags: string[] = []) =>
    api.createCard(workspaceId, { cardKind: 'qa', front, back, tags });
  return { workspace, workspaceId, api, make };
}

const fronts = () =>
  screen.queryAllByTestId('fsrs-card-front').map((each) => each.textContent.trim());

describe('the deck of flashcards', () => {
  /** A deck of which the server gives `cards`, those due alone where that is asked. */
  async function deckOf(over: (card: FsrsCardView, at: number) => FsrsCardView, total?: number) {
    const made = await opened();
    const base = await made.make('Base');
    const names = ['Due plain', 'Later leech', 'Later difficult', 'Later new', 'Later plain'];
    const cards = names.map((front, at) => over({ ...base, id: `card-${String(at)}`, front }, at));
    const list = vi.spyOn(made.api, 'listCards').mockImplementation((_, query) => {
      const due = cards.filter((card) => card.dueAt <= Date.now());
      return Promise.resolve({
        cards: query?.dueOnly ? due : cards,
        dueCount: due.length,
        totalCount: total ?? cards.length,
        canUseFsrs: true,
      });
    });
    render(FsrsDeckPanel, {
      props: { workspace: made.workspace, workspaceId: made.workspaceId, onJumpSource: vi.fn() },
    });
    await waitFor(() => {
      expect(fronts()).toEqual(['Due plain']);
    });
    return { ...made, list };
  }

  const later = Date.now() + 86_400_000;
  const varied = (card: FsrsCardView, at: number): FsrsCardView => ({
    ...card,
    state: at === 3 ? 'new' : 'review',
    dueAt: at === 0 ? card.dueAt : later,
    lapses: at === 1 ? 2 : 0,
    difficulty: at === 2 ? 9 : at === 3 ? 0 : 5,
    tags: at === 2 ? ['Rust'] : [],
  });

  it('shows what is due, the hard cards and leeches, the new ones or all, read once for the last three', async () => {
    const { list, workspaceId } = await deckOf(varied);
    expect(list).toHaveBeenLastCalledWith(
      workspaceId,
      { dueOnly: true, limit: 500 },
      expect.any(AbortSignal),
    );
    await fireEvent.click(screen.getByTestId('fsrs-filter-hard'));
    await waitFor(() => {
      expect(fronts()).toEqual(['Later leech', 'Later difficult']);
    });
    expect(screen.getByTestId('fsrs-filter-hard')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('fsrs-card-lapses')).toHaveTextContent('2');
    expect(screen.getByTestId('fsrs-shown-count')).toHaveTextContent('2 of 5 cards');

    await fireEvent.click(screen.getByTestId('fsrs-filter-new'));
    expect(fronts()).toEqual(['Later new']);
    await fireEvent.click(screen.getByTestId('fsrs-filter-all'));
    expect(fronts()).toHaveLength(5);
    expect(list).toHaveBeenCalledTimes(2);
    expect(screen.queryByTestId('fsrs-shown-cut')).toBeNull();
  });

  it('finds a card by its words, and says when none is found or not all were read', async () => {
    await deckOf(varied, 900);
    await fireEvent.click(screen.getByTestId('fsrs-filter-all'));
    const search = screen.getByTestId('fsrs-search-input');
    await fireEvent.input(search, { target: { value: 'rust DIFF' } });
    await waitFor(() => {
      expect(fronts()).toEqual(['Later difficult']);
    });
    expect(screen.getByTestId('fsrs-shown-count')).toHaveTextContent('1 of 900 cards');
    expect(screen.getByTestId('fsrs-shown-cut')).toHaveTextContent('5');

    await fireEvent.input(search, { target: { value: 'nothing like it' } });
    expect(await screen.findByTestId('fsrs-deck-filtered-empty')).toBeVisible();
    expect(screen.getByTestId('fsrs-export-copy')).toBeDisabled();
    expect(screen.getByTestId('fsrs-export-download')).toBeDisabled();
  });

  it('lists a hundred cards at a time, from the start again for another search', async () => {
    const made = await opened();
    for (let at = 0; at < 130; at += 1) await made.make(`Card ${String(at)}`);
    render(FsrsDeckPanel, {
      props: { workspace: made.workspace, workspaceId: made.workspaceId, onJumpSource: vi.fn() },
    });
    const more = await screen.findByTestId('fsrs-show-more');
    expect(fronts()).toHaveLength(100);
    expect(more).toHaveTextContent('30');
    await fireEvent.click(more);
    expect(fronts()).toHaveLength(130);
    expect(screen.queryByTestId('fsrs-show-more')).toBeNull();
    await fireEvent.input(screen.getByTestId('fsrs-search-input'), { target: { value: 'card' } });
    await waitFor(() => {
      expect(fronts()).toHaveLength(100);
    });
  });

  it('copies the cards shown as Markdown, and says so, or that it could not', async () => {
    const writeText = vi.fn<(text: string) => Promise<void>>().mockResolvedValue(undefined);
    vi.stubGlobal(
      'navigator',
      Object.assign(Object.create(navigator), { clipboard: { writeText } }),
    );
    try {
      const made = await opened();
      await made.make('What is *it*?', 'This', ['rust']);
      await made.make('Another');
      render(FsrsDeckPanel, {
        props: { workspace: made.workspace, workspaceId: made.workspaceId, onJumpSource: vi.fn() },
      });
      const copy = await screen.findByTestId('fsrs-export-copy');
      await waitFor(() => {
        expect(copy).toBeEnabled();
      });
      await fireEvent.input(screen.getByTestId('fsrs-search-input'), { target: { value: 'rust' } });
      await waitFor(() => {
        expect(fronts()).toHaveLength(1);
      });
      await fireEvent.click(copy);
      await waitFor(() => {
        expect(copy).toHaveAttribute('data-copied');
      });
      const text = writeText.mock.calls[0]?.[0] ?? '';
      expect(text).toContain('What is \\*it\\*?');
      expect(text).toContain('- Cards: 1\n- Filter: Due\n- Search: rust\n- Exported: ');
      expect(text).toContain('- State: New\n- Tags: rust\n');
      expect(text).not.toContain('Another');

      writeText.mockRejectedValue(new Error('refused'));
      await fireEvent.click(copy);
      await waitFor(() => {
        expect(screen.getByTestId('fsrs-export-notice')).toHaveTextContent('Could not copy');
      });
      expect(screen.getByTestId('fsrs-export-notice')).toHaveAttribute('role', 'status');
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('saves the cards shown as a .md file named after the deck and the day', async () => {
    let saved: Blob | undefined;
    vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
      if (blob instanceof Blob) saved = blob;
      return 'blob:deck';
    });
    const names: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      names.push(this.download);
    });
    const made = await opened();
    await made.make('Saved front');
    render(FsrsDeckPanel, {
      props: { workspace: made.workspace, workspaceId: made.workspaceId, onJumpSource: vi.fn() },
    });
    await screen.findByTestId('fsrs-card-list');
    await fireEvent.click(screen.getByTestId('fsrs-export-download'));
    expect(names).toEqual([expect.stringMatching(/^Flashcards \(FSRS\) \d{4}-\d\d-\d\d\.md$/)]);
    expect(await saved?.text()).toContain('Saved front');
    expect(screen.getByTestId('fsrs-export-notice')).toHaveTextContent(names[0] ?? 'no name');
  });
});

describe('the end of a session', () => {
  it('tells the answers, the pass rate and the time, and starts another round of the missed cards', async () => {
    const made = await opened();
    await made.make('First');
    await made.make('Second');
    const store = new FsrsStore(made.workspace);
    await store.load(made.workspaceId, { dueOnly: true });
    let time = 1000;
    render(FsrsReviewSession, {
      props: {
        store,
        workspaceId: made.workspaceId,
        locale: 'en-US',
        initialQueue: store.cards,
        onJumpSource: vi.fn(),
        onClose: vi.fn(),
        now: () => time,
      },
    });
    const answer = async (front: string, key: string, ms: number) => {
      await waitFor(() => {
        expect(screen.getByTestId('fsrs-review-front')).toHaveTextContent(front);
        expect(screen.getByTestId('fsrs-reveal-button')).toBeVisible();
      });
      time += ms;
      await fireEvent.keyDown(window, { key: ' ', code: 'Space' });
      await fireEvent.keyDown(window, { key });
    };

    expect(screen.queryByTestId('fsrs-session-live')).toBeNull();
    await answer('First', '1', 8000);
    await waitFor(() => {
      expect(screen.getByTestId('fsrs-session-live')).toHaveTextContent('Recalled 0 of 1');
    });
    await answer('Second', '2', 3000);
    await answer('First', '3', 2500);

    expect(await screen.findByTestId('fsrs-review-complete')).toBeVisible();
    expect(screen.getByTestId('fsrs-session-total')).toHaveTextContent('3');
    expect(screen.getByTestId('fsrs-session-pass-rate')).toHaveTextContent('67%');
    expect(screen.getByTestId('fsrs-session-average')).toHaveTextContent('4.5 s');
    expect(screen.getByTestId('fsrs-session-time')).toHaveTextContent('0:14');
    const counts = ['again', 'hard', 'good', 'easy'].map((rating) =>
      screen.getByTestId(`fsrs-session-count-${rating}`).textContent.replace(/\s+/g, ' ').trim(),
    );
    expect(counts).toEqual(['Again 1', 'Hard 1', 'Good 1', 'Easy 0']);
    expect(document.activeElement).toHaveTextContent('Review session complete');

    await fireEvent.click(screen.getByTestId('fsrs-review-missed'));
    expect(screen.getByTestId('fsrs-review-progress')).toHaveTextContent('Card 1 of 1');
    expect(screen.queryByTestId('fsrs-session-live')).toBeNull();
    await answer('First', '4', 1000);
    expect(await screen.findByTestId('fsrs-session-pass-rate')).toHaveTextContent('100%');
    expect(screen.getByTestId('fsrs-session-total')).toHaveTextContent('1');
    expect(screen.queryByTestId('fsrs-review-missed')).toBeNull();
  });
});

describe('exported card Markdown DOM safety', () => {
  it('reads back as plain paragraphs, whatever it holds', () => {
    const hostile = [
      '<script>alert(1)</script>\n<!-- c -->\n&lt;b&gt;',
      '| a | b |\n| - | - |\n| 1 | 2 |',
      'title\n===\nsub\n---\n***\n___',
      '- a\n  - b\n1. c\n\n\tcode\n\n    code',
      '[a]: /x "t"\n![i](j) [l][a] <a:b> [l](/x)',
      '**b** __b__ *i* _i_ ~~s~~ ~s~ `` ` ``` `c',
      '```js\nlet a;\n```\n~~~\nb\n~~~',
      '$<img src=x onerror=y>$ and $a<b c>d$',
      '\\*a\\* \\<b> \\\\`c\\`',
      '`one\n- two`',
      '`one\n___\ntwo`',
      '`one\n<script>alert(1)</script>\ntwo`',
      '`a | b\n:--- | ---\nc`',
    ];
    const allowed = new Set(['P', 'BR', 'CODE']);
    for (const text of hostile) {
      const html = marked.parse(textMarkdown(text), { async: false });
      const doc = new DOMParser().parseFromString(html, 'text/html');
      const disallowed = [...doc.body.querySelectorAll('*')]
        .map((el) => el.tagName)
        .filter((tag) => !allowed.has(tag));
      expect(disallowed, `${text}\n${html}`).toEqual([]);
    }
  });
});
