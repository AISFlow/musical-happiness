/**
 * A refusal the reader can act on keeps its reason, in the reader's words: the rule a
 * property name broke, an identifier that found no paper, a paper kept elsewhere, a query
 * to check. A failure of something else says what was not done, by the action's own line,
 * never another action's, and a button that did part of its steps says so.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { executeActionButton } from '../../src/app/embedded/action-button-run.ts';
import type { Router } from '../../src/app/router.svelte.ts';
import NoteQueryBlock from '$lib/features/card/knowledge/NoteQueryBlock.svelte';
import PagePropertiesBar from '$lib/features/card/knowledge/PagePropertiesBar.svelte';
import RevisionSealPanel from '$lib/features/card/wiki-revisions/RevisionSealPanel.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { BackendError } from '$lib/state/backend.ts';
import type { Knowledge, PageFrontmatter } from '$lib/state/knowledge-types.ts';
import type { LibraryApi } from '$lib/state/library-types.ts';
import { LibraryStore } from '$lib/state/library.svelte.ts';
import type { WikiRevisionSeal } from '$lib/state/wiki-revisions-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { openFirstBoard } from '../state/support.ts';

const BROKEN = 'the database said no';
const broken = () => new BackendError(500, { title: 'Internal Server Error', detail: BROKEN });

/** The server's refusal of a front matter, at this JSON Pointer, for this reason. */
const refusedAt = (pointer: string, reason = 'invalid') =>
  new BackendError(400, {
    detail: 'a name front matter does not keep for itself',
    errors: [{ pointer, reason, detail: BROKEN }],
  });

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

async function alertSays(line: string): Promise<void> {
  await waitFor(() => {
    expect(screen.getByRole('alert')).toHaveTextContent(line);
  });
  expect(screen.getByRole('alert')).not.toHaveTextContent(BROKEN);
}

describe('a page’s properties the server refused', () => {
  /** Opens the bar on `kept`, saves it as it is, and has the server refuse it with `refusal`. */
  async function saveRefused(kept: PageFrontmatter, refusal: BackendError): Promise<void> {
    const knowledge: Partial<Knowledge> = {
      properties: vi.fn(() => Promise.resolve(kept)),
      putProperties: vi.fn(() => Promise.reject(refusal)),
    };
    const workspace = {
      info: { id: 'ws-1' },
      backend: { knowledge: knowledge as Knowledge },
    } as unknown as Workspace;
    render(PagePropertiesBar, {
      props: { workspace, wikiId: 'wiki-1', pageId: 'page-1', canEdit: true },
    });
    await fireEvent.click(
      await screen.findByRole('button', { name: m.knowledge_properties_edit() }),
    );
    const form = screen.getByTestId('page-aliases-input').closest('form');
    if (!form) throw new Error('missing properties form');
    await fireEvent.submit(form);
  }

  const text = (key: string, value = 'x') => ({ key, type: 'text' as const, value });

  it('names a name front matter keeps for itself, by the reason the server gives', async () => {
    await saveRefused(
      { aliases: [], tags: [], properties: [text('Due'), text('Created')] },
      refusedAt('/properties/1/key', 'reserved'),
    );
    await alertSays(m.knowledge_refused_name_reserved({ name: 'Created' }));
  });

  it('names a name two properties have', async () => {
    await saveRefused(
      { aliases: [], tags: [], properties: [text('Owner'), text('owner')] },
      refusedAt('/properties/1/key', 'duplicate'),
    );
    await alertSays(m.knowledge_refused_name_repeated({ name: 'owner' }));
  });

  it('says what a name may hold', async () => {
    await saveRefused(
      { aliases: [], tags: [], properties: [text('a:b')] },
      refusedAt('/properties/0/key', 'invalid_characters'),
    );
    await alertSays(m.knowledge_refused_name_form());
  });

  it('names a property whose value its kind cannot take', async () => {
    await saveRefused(
      { aliases: [], tags: [], properties: [{ key: 'Site', type: 'url', value: 'ftp://x' }] },
      refusedAt('/properties/0/value'),
    );
    await alertSays(m.knowledge_refused_value({ name: 'Site' }));
  });

  it('takes the server’s reason over a guess from what was sent', async () => {
    await saveRefused(
      { aliases: [], tags: [], properties: [text('Owner')] },
      refusedAt('/properties/0/key', 'reserved'),
    );
    await alertSays(m.knowledge_refused_name_reserved({ name: 'Owner' }));
  });

  it('words front-matter refusal reasons in Korean for a Korean reader', async () => {
    await setLocale('ko', { reload: false });
    const hangul = /[가-힣]/;
    for (const [reason, expected] of [
      ['reserved', m.knowledge_refused_name_reserved({ name: 'Owner' })],
      ['duplicate', m.knowledge_refused_name_repeated({ name: 'Owner' })],
      ['invalid_characters', m.knowledge_refused_name_form()],
    ] as const) {
      expect(expected).toMatch(hangul);
      await saveRefused(
        { aliases: [], tags: [], properties: [text('Owner')] },
        refusedAt('/properties/0/key', reason),
      );
      await alertSays(expected);
      cleanup();
    }
  });

  it('says what other names and tags may be, and how many a page keeps', async () => {
    await saveRefused({ aliases: ['A|B'], tags: [], properties: [] }, refusedAt('/aliases/0'));
    await alertSays(m.knowledge_refused_alias());
    cleanup();
    await saveRefused({ aliases: [], tags: ['a#b'], properties: [] }, refusedAt('/tags/0'));
    await alertSays(m.knowledge_refused_tag());
    cleanup();
    await saveRefused(
      { aliases: ['A'], tags: [], properties: [] },
      refusedAt('/aliases', 'too_long'),
    );
    await alertSays(m.knowledge_refused_too_many());
    cleanup();
    await saveRefused(
      { aliases: [], tags: ['a b'], properties: [] },
      refusedAt('/tags', 'invalid'),
    );
    await alertSays(m.knowledge_refused_tag());
  });
});

describe('a revision seal', () => {
  const seal: WikiRevisionSeal = {
    id: 's1',
    wikiId: 'j1',
    pageId: 'e1',
    version: 1,
    contentSha256: 'ab',
    attachments: [],
    sealedBy: 'u2',
    sealedAt: 0,
    note: '',
    signOffs: [],
  };

  function panel(sealed: WikiRevisionSeal | undefined, write: () => Promise<never>): void {
    render(RevisionSealPanel, {
      wikiId: 'j1',
      pageId: 'e1',
      version: 1,
      seal: sealed,
      canEdit: true,
      currentUserId: 'u1',
      resolveUser: () => 'Ada',
      formatTime: () => 'now',
      loadClient: () =>
        Promise.resolve({
          diff: vi.fn(),
          listSeals: vi.fn().mockResolvedValue([]),
          seal: vi.fn(write),
          verifySeal: vi.fn().mockResolvedValue({ verified: true }),
          counterSign: vi.fn(write),
          downloadReceipt: vi.fn(),
        }),
      onSealChanged: vi.fn(),
    });
  }

  it('not made says it was not sealed, not that something was not loaded', async () => {
    panel(undefined, () => Promise.reject(broken()));
    await fireEvent.click(screen.getByTestId('wiki-seal-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('wiki-seal-error')).toHaveTextContent(m.wiki_rev_seal_failed());
    });
    expect(screen.getByTestId('wiki-seal-error')).not.toHaveTextContent(BROKEN);
  });

  it('counter-signed in vain says the counter-sign was not recorded', async () => {
    panel(seal, () => Promise.reject(broken()));
    await fireEvent.click(await screen.findByTestId('wiki-signoff-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('wiki-seal-error')).toHaveTextContent(m.wiki_rev_signoff_failed());
    });
  });
});

describe('a question of the notes', () => {
  function ask(answer: () => Promise<never>): void {
    render(NoteQueryBlock, {
      props: {
        questions: { ask: vi.fn(answer), href: () => '/pages/p', open: vi.fn() },
        source: '{}',
        editable: false,
        rewrite: vi.fn(),
      },
    });
  }

  it('the server refused asks to check the query', async () => {
    ask(() => Promise.reject(refusedAt('/where')));
    await alertSays(m.knowledge_note_query_failed());
  });

  it('that failed otherwise says the pages could not be looked up, not to check the query', async () => {
    ask(() => Promise.reject(broken()));
    await alertSays(m.knowledge_note_query_unavailable());
    expect(screen.getByRole('alert')).not.toHaveTextContent(m.knowledge_note_query_failed());
  });
});

describe('a paper added by its DOI or arXiv ID', () => {
  async function ingestRefused(refusal: BackendError): Promise<string> {
    const api = {
      ingestIdentifier: vi.fn(() => Promise.reject(refusal)),
    } as unknown as LibraryApi;
    const store = new LibraryStore('ws-1', () => Promise.resolve(api));
    await store.ingestIdentifier('10.1000/xyz');
    return store.actionError;
  }

  it('kept in another workspace says so, and where to open it', async () => {
    const said = await ingestRefused(
      new BackendError(409, { detail: 'the paper is in another workspace' }),
    );
    expect(said).toBe(m.library_paper_elsewhere());
  });

  it('that found no paper asks to check the identifier', async () => {
    const said = await ingestRefused(
      new BackendError(400, { detail: 'remote paper host returned HTTP 404' }),
    );
    expect(said).toBe(m.library_check_identifier());
  });
});

it('a button that made a card before a later step failed says it did part of its steps', async () => {
  const { workspace, board } = await openFirstBoard();
  const real = workspace.backend.createCard.bind(workspace.backend);
  vi.spyOn(workspace.backend, 'createCard')
    .mockImplementationOnce(real)
    .mockRejectedValueOnce(broken());
  const outcome = await executeActionButton(
    {
      label: 'Go',
      actions: [
        { type: 'create_card', boardId: board.boardId, title: 'First' },
        { type: 'create_card', boardId: board.boardId, title: 'Second' },
      ],
    },
    workspace,
    { go: vi.fn() } as unknown as Router,
    { editable: false },
  );
  expect(outcome).toEqual({ ok: false, message: m.action_button_partly_done() });
});
