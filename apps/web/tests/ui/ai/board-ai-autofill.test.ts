/**
 * UI tests for `BoardAiAutofillDialog.svelte`: filters to writable `text` and
 * non-empty `multiSelect` properties, progressive disclosure for custom instructions,
 * immediate `BoardStore` sync, and calm `ProblemDetails` feedback.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import BoardAiAutofillDialog from '$lib/features/ai/BoardAiAutofillDialog.svelte';
import { createCard } from '$lib/logic/wire.ts';
import type { Assistant, BoardAiAutofillInput } from '$lib/state/assistant.ts';
import { BackendError } from '$lib/state/backend.ts';
import { BoardStore } from '$lib/state/board.svelte.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(cleanup);

function makeBoard(autofillSpy?: Assistant['autofillBoard']) {
  const { world, readerId } = seedWorld([]);
  world.aiEnabled = true;
  const backend = new MemoryBackend(world, readerId);
  if (autofillSpy && backend.assistant) {
    backend.assistant.autofillBoard = autofillSpy;
  }
  const workspace = new Workspace({ backend, locale: () => 'ko' });
  workspace.status = 'ready';
  workspace.workspaces = [{ id: world.workspace.id, title: 'Acme', role: 'admin', kind: 'shared' }];
  workspace.info = { id: world.workspace.id, title: 'Acme', role: 'admin', kind: 'shared' };
  const board = new BoardStore(workspace, 'b1');
  board.board = {
    id: 'b1',
    workspaceId: world.workspace.id,
    kind: 'board',
    title: '스프린트',
    icon: '',
    description: '',
    showDescription: false,
    visibility: 'open',
    minimumRole: 'editor',
    isTemplate: false,
    templateVersion: 0,
    properties: {},
    cardProperties: [
      { id: 'p-text', name: '요약', type: 'text', options: [] },
      {
        id: 'p-tags',
        name: '태그',
        type: 'multiSelect',
        options: [{ id: 'opt-1', label: '백엔드', color: 'blue' }],
      },
      { id: 'p-empty-multi', name: '빈 태그', type: 'multiSelect', options: [] },
      { id: 'p-date', name: '마감일', type: 'date', options: [] },
    ],
    createdBy: readerId,
    modifiedBy: readerId,
    createdAt: 1,
    updatedAt: 1,
  };
  board.cards = [
    {
      ...createCard({
        id: 'c1',
        type: 'card',
        containerId: 'b1',
        parentId: '',
        title: '인증 리팩토링',
        number: 1,
        fields: { properties: {}, contentOrder: [] },
        createdAt: 1,
        updatedAt: 1,
        createdBy: readerId,
        modifiedBy: readerId,
      }),
      hasBody: true,
      tasksTotal: 0,
      tasksDone: 0,
    },
  ];
  return { board };
}

describe('BoardAiAutofillDialog', () => {
  it('offers only writable text/multiSelect properties, discloses custom instruction, and updates BoardStore', async () => {
    const autofillSpy = vi.fn((_wsId: string, _boardId: string, _input: BoardAiAutofillInput) =>
      Promise.resolve({
        propertyId: 'p-text',
        model: 'claude-opus-5-5',
        provider: 'anthropic',
        items: [{ cardId: 'c1', status: 'updated' as const, value: '한 줄 핵심 요약' }],
      }),
    );
    const { board } = makeBoard(autofillSpy);

    render(BoardAiAutofillDialog, {
      props: {
        open: true,
        board,
        cardIds: ['c1'],
        initialPropertyId: 'p-text',
      },
    });

    const propsGroup = await screen.findByTestId('ai-autofill-properties');
    expect(propsGroup.querySelector('[data-property-id="p-text"]')).not.toBeNull();
    expect(propsGroup.querySelector('[data-property-id="p-tags"]')).not.toBeNull();
    expect(propsGroup.querySelector('[data-property-id="p-empty-multi"]')).toBeNull();
    expect(propsGroup.querySelector('[data-property-id="p-date"]')).toBeNull();

    // Progressive disclosure: custom instruction hidden until `custom` preset selected.
    expect(screen.queryByTestId('ai-autofill-custom-input')).toBeNull();
    const customPreset = screen
      .getByTestId('ai-autofill-presets')
      .querySelector('[data-preset="custom"]');
    expect(customPreset).not.toBeNull();
    if (customPreset) await fireEvent.click(customPreset);
    const customInput = await screen.findByTestId('ai-autofill-custom-input');
    expect(screen.getByTestId<HTMLButtonElement>('ai-autofill-submit').disabled).toBe(true);

    await fireEvent.input(customInput, { target: { value: '한 줄로 요약해 줘' } });
    await fireEvent.click(screen.getByTestId('ai-autofill-submit'));

    await waitFor(() => {
      expect(autofillSpy).toHaveBeenCalledTimes(1);
    });
    expect(autofillSpy.mock.calls[0]?.[2]).toMatchObject({
      cardIds: ['c1'],
      propertyId: 'p-text',
      preset: 'custom',
      customInstruction: '한 줄로 요약해 줘',
    });
    expect(await screen.findByTestId('ai-autofill-result')).toBeTruthy();
    expect(board.cards[0]?.fields.properties['p-text']).toBe('한 줄 핵심 요약');
  });

  it('surfaces rate-limit ProblemDetails calmly in an alert region', async () => {
    const autofillSpy = vi.fn(() =>
      Promise.reject(new BackendError(429, { reason: 'ai_rate_limited' })),
    );
    const { board } = makeBoard(autofillSpy);

    render(BoardAiAutofillDialog, {
      props: { open: true, board, cardIds: ['c1'], initialPropertyId: 'p-text' },
    });

    await fireEvent.click(await screen.findByTestId('ai-autofill-submit'));
    const alert = await screen.findByTestId('ai-autofill-problem');
    expect(alert.getAttribute('role')).toBe('alert');
  });
});
