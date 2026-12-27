/**
 * The drafts of the assistant gone over and made: action items as cards of a board,
 * study notes as flashcards (`ActionItemsDialog`, `FlashcardDraftsDialog`), over the
 * backend in memory; and what of a body is picked for them (`app/assisted-body.ts`).
 */
import { Editor } from '@tiptap/core';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import ActionItemsDialog from '$lib/features/ai/ActionItemsDialog.svelte';
import AiAssist from '$lib/features/ai/AiAssist.svelte';
import { DraftRows, type AiDraftPlaces } from '$lib/features/ai/draft-rows.svelte.ts';
import FlashcardDraftsDialog from '$lib/features/ai/FlashcardDraftsDialog.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { AiAsk, AiDrafts, AiTarget, Assistant } from '$lib/state/assistant.ts';
import { BackendError } from '$lib/state/backend.ts';
import { AssistedBody, pickedText } from '../../../src/app/assisted-body.ts';
import { Router } from '../../../src/app/router.svelte.ts';

import { setup, SMALL, type Setup } from '../../state/support.ts';

afterEach(cleanup);

const DUE = 'due';
const TARGET: AiTarget = { kind: 'page', wikiId: 'w', pageId: 'p' };
const ACTIONS: AiDrafts = {
  kind: 'action_items',
  items: [
    { title: '배포 준비', notes: '체크리스트\n확인', dueDate: '2026-12-31' },
    { title: '회의록 공유', notes: null, dueDate: null },
    { title: '예산 검토', notes: null, dueDate: null },
  ],
};

function answering(drafts: AiDrafts) {
  const asks: AiAsk[] = [];
  const assistant: Assistant = {
    available: () => Promise.resolve(true),
    suggest: (_workspaceId, ask) => {
      asks.push(ask);
      return Promise.resolve({ result: '', drafts, model: 'm', truncated: false });
    },
  };
  return { assistant, asks };
}

async function opened(drafts: AiDrafts, templates = [SMALL]) {
  const made: Setup = setup(templates, () => 'ko');
  await made.workspace.load();
  const go = vi.fn();
  const places: AiDraftPlaces = {
    workspace: made.workspace,
    picked: () => '고른 글',
    hrefOf: () => '#',
    go,
  };
  const { assistant, asks } = answering(drafts);
  const workspaceId = made.world.workspace.id;
  const ask = { target: TARGET, includeAttachments: false };
  return { ...made, asks, go, props: { open: true, assistant, workspaceId, ask, places } };
}

const refused = (status: 400 | 403, pointer = '/title') =>
  new BackendError(status, { errors: [{ pointer, reason: 'invalid' }] });

describe('DraftRows', () => {
  it.each([
    ['goes on after a draft that is refused', refused(400), 3, [true]],
    ['stops where no more cards are held', refused(400, '/cards'), 1, [true, true, true]],
    ['stops where the reader may not write', refused(403), 1, [true, true, true]],
    ['unticks what may have been made', new BackendError(0), 1, [false, true, true]],
    ['stops once its dialog goes', undefined, 1, [true, true]],
  ])('%s', async (_, error, calls, ticked) => {
    const { workspace, props } = await opened(ACTIONS);
    const rows = new DraftRows<{ n: number }>(workspace, props.workspaceId);
    await rows.ask(() =>
      Promise.resolve({ items: [{ n: 1 }, { n: 2 }, { n: 3 }], truncated: false }),
    );
    const write = vi.fn(() => Promise.resolve());
    if (error) write.mockRejectedValueOnce(error);
    else {
      write.mockImplementationOnce(() => {
        rows.dispose();
        return Promise.resolve();
      });
    }
    await rows.make(write);
    expect(write).toHaveBeenCalledTimes(calls);
    expect(rows.rows.map((row) => row.checked)).toEqual(ticked);
    expect(rows.rows[0]?.refusal).toBe(error);
    expect(rows.last).toEqual({ made: 3 - ticked.length, left: ticked.length });
  });

  it.each([ActionItemsDialog, FlashcardDraftsDialog])(
    'asks for nothing in a dialog closed while its code was loading',
    async (dialog) => {
      const made = await opened(ACTIONS);
      const permissions = vi.spyOn(made.backend, 'myPermissions');
      render(dialog, { props: { ...made.props, open: false } });
      await Promise.resolve();
      expect([made.asks.length, permissions.mock.calls.length]).toEqual([0, 0]);
    },
  );
});

const dated = {
  ...SMALL,
  board: {
    ...SMALL.board,
    cardProperties: [
      ...SMALL.board.cardProperties,
      { id: DUE, name: 'Due', type: 'date' as const, options: [] },
    ],
  },
};
const checkboxOf = (row: HTMLElement): HTMLElement => within(row).getByRole('checkbox');

describe('ActionItemsDialog', () => {
  it('makes the ticked items cards, and keeps what was refused and what was not ticked', async () => {
    const made = await opened(ACTIONS, [dated]);
    const board = made.workspace.containers.find(({ kind }) => kind === 'board');
    if (!board) throw new Error('the seed has no board');
    const before = (await made.backend.cards(board.id)).length;
    render(ActionItemsDialog, { props: made.props });
    await waitFor(() => {
      expect(screen.getByTestId('ai-actions-board')).toHaveValue(board.id);
    });
    const [first, second, third] = screen.getAllByRole('listitem');
    if (!first || !second || !third) throw new Error('three drafts are listed');
    await fireEvent.click(checkboxOf(third));
    await fireEvent.input(within(second).getByTestId('ai-action-title'), {
      target: { value: '회의록 돌리기' },
    });
    const createCard = made.backend.createCard.bind(made.backend);
    const spy = vi
      .spyOn(made.backend, 'createCard')
      .mockImplementation((boardId, draft) =>
        draft.title === '회의록 돌리기'
          ? Promise.reject(new BackendError(400, { detail: 'no' }))
          : createCard(boardId, draft),
      );
    await fireEvent.click(screen.getByTestId('ai-drafts-make'));
    await screen.findByText(m.ai_drafts_made_partly({ made: 1, left: 1 }));
    expect(spy.mock.calls[0]?.[1]).toMatchObject({
      title: '배포 준비',
      properties: { [DUE]: { from: '2026-12-31' } },
      body: { content: [{ type: 'paragraph' }, { type: 'paragraph' }] },
    });
    expect((await made.backend.cards(board.id)).length).toBe(before + 1);
    expect(
      screen.getAllByTestId('ai-action-title').map((field) => (field as HTMLInputElement).value),
    ).toEqual(['회의록 돌리기', '예산 검토']);
    // What was refused is not lost to a press: it is asked about first.
    await fireEvent.click(screen.getByTestId('ai-drafts-go'));
    expect(await screen.findByText(m.ui_close_guard_unsaved())).toBeInTheDocument();
    expect(made.go).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByRole('button', { name: m.ui_close_guard_leave() }));
    await waitFor(() => {
      expect(made.go).toHaveBeenCalledWith(expect.objectContaining({ id: board.id }));
    });
  });

  it('offers boards the reader may edit alone, never a diary, and says where a day goes', async () => {
    const made = await opened(ACTIONS);
    const [kept] = made.workspace.containers.filter(({ kind }) => kind === 'board');
    if (!kept) throw new Error('the seed has no board');
    made.workspace.containers = [
      kept,
      { ...kept, id: 'd', kind: 'diary', title: '일기' },
      { ...kept, id: 'w', kind: 'wiki', title: '위키' },
      { ...kept, id: 'gone', title: '없는 보드' },
    ];
    render(ActionItemsDialog, { props: made.props });
    const boards = await screen.findByTestId('ai-actions-board');
    await waitFor(() => {
      expect([...boards.querySelectorAll('option')].map((one) => one.value)).toEqual([kept.id]);
    });
    expect(screen.getByText(m.ai_actions_no_date())).toBeInTheDocument();
  });
});

describe('FlashcardDraftsDialog', () => {
  it('makes no card a cloze without a deletion, and puts the cards in the reader’s deck', async () => {
    const made = await opened({
      kind: 'flashcards',
      items: [
        { kind: 'cloze', front: '{{c1::RLS}}는 행을 가린다', back: '' },
        { kind: 'qa', front: '질문', back: '답' },
      ],
    });
    const card = [...made.world.blocks.values()].find(({ type }) => type === 'card');
    if (!card) throw new Error('the seed has no card');
    const target: AiTarget = { kind: 'card', boardId: card.containerId, cardId: card.id };
    render(FlashcardDraftsDialog, { props: { ...made.props, ask: { target } } });
    const [, second] = await screen.findAllByRole('listitem');
    if (!second) throw new Error('two drafts are listed');
    await fireEvent.click(within(second).getByTestId('ai-card-kind-cloze'));
    expect(screen.getByTestId('ai-drafts-make')).toBeDisabled();
    await fireEvent.click(within(second).getByTestId('ai-card-kind-qa'));
    await fireEvent.click(screen.getByTestId('ai-drafts-make'));
    await screen.findByText(m.ai_drafts_made({ made: 2 }));
    const { cards } = await (await made.backend.fsrs()).listCards(made.props.workspaceId);
    expect(
      cards.map((made) => [made.cardKind, made.front, made.deckContainerId]).toSorted(),
    ).toEqual([
      ['cloze', '{{c1::RLS}}는 행을 가린다', card.containerId],
      ['qa', '질문', card.containerId],
    ]);
  });
});

describe('drafting from the assistant’s panel', () => {
  it('asks of what is picked alone, and offers no flashcards of a journal entry', async () => {
    const made = await opened(ACTIONS);
    const { assistant, workspaceId, places } = made.props;
    const target: AiTarget = { kind: 'journal_entry', journalId: 'j', entryId: 'e' };
    render(AiAssist, { props: { assistant, workspaceId, target, canEdit: false, drafts: places } });
    await fireEvent.click(await screen.findByTestId('ai-assist'));
    const extract = await screen.findByTestId('ai-assist-extract_actions');
    expect(screen.queryByTestId('ai-assist-draft_flashcards')).toBeNull();
    await fireEvent.click(extract);
    await waitFor(() => {
      expect(made.asks).toHaveLength(1);
    });
    expect(made.asks[0]).toMatchObject({
      action: 'extract_actions',
      excerpt: '고른 글',
      includeAttachments: false,
    });
  });

  it('asks nothing of a part without words, until the reader takes the whole body', async () => {
    const made = await opened(ACTIONS);
    const { assistant, workspaceId } = made.props;
    const drafts = { ...made.props.places, picked: () => '' };
    render(AiAssist, { props: { assistant, workspaceId, target: TARGET, canEdit: true, drafts } });
    await fireEvent.click(await screen.findByTestId('ai-assist'));
    await fireEvent.click(await screen.findByTestId('ai-assist-extract_actions'));
    await screen.findByTestId('ai-assist-wordless');
    expect(made.asks).toHaveLength(0);
    await fireEvent.click(screen.getByTestId('ai-assist-whole'));
    await waitFor(() => {
      expect(made.asks).toHaveLength(1);
    });
    expect(made.asks[0]).not.toHaveProperty('excerpt');
  });
});

describe('what is picked of a body', () => {
  it('is its text a line a block, formulas by their LaTeX, and no reference', async () => {
    const paragraph = (...content: object[]) => ({ type: 'paragraph', content });
    const editor = new Editor({
      element: document.createElement('div'),
      extensions: bodyExtensions(),
      content: {
        type: 'doc',
        content: [
          paragraph({ type: 'text', text: '가나다라' }),
          paragraph(
            { type: 'text', text: '식 ' },
            { type: 'inlineMath', attrs: { latex: 'x^2' } },
            { type: 'reference', attrs: { id: '0190a0a0-0000-7000-8000-000000000001' } },
          ),
        ],
      },
    });
    editor.commands.setTextSelection({ from: 3, to: editor.state.doc.content.size });
    expect(pickedText(editor)).toBe('다라\n식 x^2');
    // Nothing picked is the whole body; a part without words is not.
    const { workspace } = await opened(ACTIONS);
    const body = new AssistedBody();
    body.hold('p', editor);
    const places = body.drafts(workspace, new Router(''), 'p');
    expect(places.picked()).toBe('다라\n식 x^2');
    editor.commands.setTextSelection(1);
    expect(places.picked()).toBeUndefined();
    const { size } = editor.state.doc.content;
    editor.commands.setTextSelection({ from: size - 2, to: size - 1 });
    expect(places.picked()).toBe('');
    editor.destroy();
  });
});
