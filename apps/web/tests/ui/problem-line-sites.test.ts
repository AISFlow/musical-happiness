/**
 * The screens that showed a refusal's English `detail` as it came, and now say a line of
 * the reader's (`state/problem-line.ts`): a wait for "try again in a moment", and the
 * screen's own line for what it has no other words for. The server's words, about its
 * own state, are never shown.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { executeActionButton } from '../../src/app/embedded/action-button-run.ts';
import type { Router } from '../../src/app/router.svelte.ts';
import NoteQueryBlock from '$lib/features/card/knowledge/NoteQueryBlock.svelte';
import PagePropertiesBar from '$lib/features/card/knowledge/PagePropertiesBar.svelte';
import UnlinkedMentions from '$lib/features/card/knowledge/UnlinkedMentions.svelte';
import RevisionSealPanel from '$lib/features/card/wiki-revisions/RevisionSealPanel.svelte';
import StarterTemplatesSection from '$lib/features/shell/StarterTemplatesSection.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { BackendError } from '$lib/state/backend.ts';
import type { Knowledge, UnlinkedMention } from '$lib/state/knowledge-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { openFirstBoard } from '../state/support.ts';

const DETAIL = 'too many large request bodies are being read at once; retry later';
const BROKEN = 'the database said no';

/** A refusal that asks for a wait, worded for the people who run the server. */
const busy = () =>
  new BackendError(429, { title: 'Too busy', detail: DETAIL, reason: 'large_bodies_busy' });
/** A failure the screen has no other words for. */
const broken = () => new BackendError(500, { title: 'Internal Server Error', detail: BROKEN });

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

function knowledgeWorkspace(knowledge: Partial<Knowledge>): Workspace {
  return {
    info: { id: 'ws-1' },
    containers: [],
    backend: { knowledge: knowledge as Knowledge },
    activeContainer: undefined,
    report: vi.fn(),
    onClose: () => vi.fn(),
  } as unknown as Workspace;
}

async function said(line: string): Promise<void> {
  await waitFor(() => {
    expect(screen.getByRole('alert')).toHaveTextContent(line);
  });
  expect(screen.getByRole('alert')).not.toHaveTextContent(DETAIL);
  expect(screen.getByRole('alert')).not.toHaveTextContent(BROKEN);
}

describe('a page’s properties', () => {
  it('not read, say so and to try again in a moment, not why the server refused', async () => {
    const workspace = knowledgeWorkspace({ properties: vi.fn(() => Promise.reject(busy())) });
    render(PagePropertiesBar, {
      props: { workspace, wikiId: 'wiki-1', pageId: 'page-1', canEdit: true },
    });
    await said(m.problem_not_now());
  });

  it('not saved, say so in the bar’s own words', async () => {
    const workspace = knowledgeWorkspace({
      properties: vi.fn(() => Promise.resolve({ aliases: ['Plan'], tags: [], properties: [] })),
      putProperties: vi.fn(() => Promise.reject(broken())),
    });
    render(PagePropertiesBar, {
      props: { workspace, wikiId: 'wiki-1', pageId: 'page-1', canEdit: true },
    });
    await fireEvent.click(await screen.findByRole('button', { name: /edit properties/i }));
    const form = screen.getByTestId('page-aliases-input').closest('form');
    if (!form) throw new Error('missing properties form');
    await fireEvent.submit(form);
    await said(m.knowledge_not_saved());
  });
});

describe('unlinked mentions', () => {
  const mention: UnlinkedMention = {
    sourceId: 'src-1',
    sourceKind: 'page',
    sourceTitle: 'Log',
    containerId: 'wiki-1',
    containerTitle: 'Handbook',
    snippet: 'needs a Plan',
    matchedTerm: 'Plan',
  };

  it('not found, say so in their own words', async () => {
    const workspace = knowledgeWorkspace({
      unlinkedMentions: vi.fn(() => Promise.reject(broken())),
    });
    render(UnlinkedMentions, { props: { workspace, blockId: 'target-1' } });
    await fireEvent.click(screen.getByRole('button', { name: /unlinked mentions/i }));
    await said(m.knowledge_unlinked_failed());
  });

  it('not linked for a wait, say to try again in a moment', async () => {
    const workspace = knowledgeWorkspace({
      unlinkedMentions: vi.fn(() => Promise.resolve([mention])),
      linkMention: vi.fn(() => Promise.reject(busy())),
    });
    render(UnlinkedMentions, { props: { workspace, blockId: 'target-1' } });
    await fireEvent.click(screen.getByRole('button', { name: /unlinked mentions/i }));
    await fireEvent.click(await screen.findByRole('button', { name: m.knowledge_mention_link() }));
    await said(m.problem_not_now());
  });
});

it('a question of the notes that found nothing for a failure says so in its own words', async () => {
  render(NoteQueryBlock, {
    props: {
      questions: {
        ask: vi.fn(() => Promise.reject(broken())),
        href: () => '/pages/p',
        open: vi.fn(),
      },
      source: '{}',
      editable: false,
      rewrite: vi.fn(),
    },
  });
  await said(m.knowledge_note_query_failed());
});

it('a seal refused for a wait says to try again in a moment', async () => {
  render(RevisionSealPanel, {
    wikiId: 'j1',
    pageId: 'e1',
    version: 1,
    seal: undefined,
    canEdit: true,
    currentUserId: 'u1',
    resolveUser: () => 'Ada',
    formatTime: () => 'now',
    loadClient: () =>
      Promise.resolve({
        diff: vi.fn(),
        listSeals: vi.fn().mockResolvedValue([]),
        seal: vi.fn().mockRejectedValue(busy()),
        verifySeal: vi.fn(),
        counterSign: vi.fn(),
        downloadReceipt: vi.fn(),
      }),
    onSealChanged: vi.fn(),
  });
  await fireEvent.click(screen.getByTestId('wiki-seal-submit'));
  await waitFor(() => {
    expect(screen.getByTestId('wiki-seal-error')).toHaveTextContent(m.problem_not_now());
  });
  expect(screen.getByTestId('wiki-seal-error')).not.toHaveTextContent(DETAIL);
});

it('a starter kit not made says so in its own words', async () => {
  const workspace = {
    info: { id: 'ws-1' },
    receiveContainer: vi.fn(),
    backend: {
      starterTemplates: () => Promise.resolve({ create: vi.fn().mockRejectedValue(broken()) }),
    },
  } as unknown as Workspace;
  render(StarterTemplatesSection, {
    props: { workspace, alone: false, visibility: 'open', onCreated: vi.fn() },
  });
  await fireEvent.click(screen.getByTestId('create-starter-team_project'));
  await waitFor(() => {
    expect(screen.getByTestId('starter-template-error')).toHaveTextContent(m.starter_tpl_failed());
  });
  expect(screen.getByTestId('starter-template-error')).not.toHaveTextContent(BROKEN);
});

it('a button whose step the server refused for a wait says to try again in a moment', async () => {
  const { workspace, board } = await openFirstBoard();
  vi.spyOn(workspace.backend, 'createCard').mockRejectedValue(busy());
  const outcome = await executeActionButton(
    { label: 'Go', actions: [{ type: 'create_card', boardId: board.boardId, title: 'First' }] },
    workspace,
    { go: vi.fn() } as unknown as Router,
    { editable: false },
  );
  expect(outcome).toEqual({ ok: false, message: m.problem_not_now() });
});
