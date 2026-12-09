/**
 * The steps of a `/버튼` (`action-button-config.ts`, `action-button-run.ts`):
 * what the form gives back of a step it has no field for, the clicker's name
 * as words in inserted Markdown, and the tab of an address opened while the
 * click still counts.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  serializeActionStep,
  toEditableActionStep,
} from '../../src/app/embedded/action-button-config.ts';
import { executeActionButton } from '../../src/app/embedded/action-button-run.ts';
import type { Router } from '../../src/app/router.svelte.ts';
import type { ActionButtonNodeContext } from '$lib/editor/action-button-read.ts';
import type { ActionButtonAction } from '$lib/editor/action-button-schema.ts';
import type { DocNode } from '$lib/editor/schema.ts';

import { openFirstBoard } from '../state/support.ts';

afterEach(() => {
  vi.restoreAllMocks();
});

const router = { go: vi.fn() } as unknown as Router;

function textOf(node: DocNode): string {
  return (node.text ?? '') + (node.content ?? []).map(textOf).join('');
}

describe('action button steps', () => {
  it('gives back the card properties of a create_card step the form shows no field for', () => {
    const action: ActionButtonAction = {
      type: 'create_card',
      boardId: 'board-1',
      title: 'Follow-up',
      properties: { Status: 'Doing', Points: 3, Urgent: true },
    };
    const step = toEditableActionStep(action, 1, { firstBoard: 'board-1', firstWiki: 'wiki-1' });
    expect(serializeActionStep(step)).toEqual(action);
  });

  it('inserts the name of who clicked as words, not Markdown', async () => {
    const { workspace } = await openFirstBoard();
    const me = workspace.me;
    if (!me) throw new Error('no signed-in user');
    workspace.me = { ...me, displayName: '# Kim_*Lee*' };
    const inserted: DocNode[] = [];
    const nodeContext: ActionButtonNodeContext = {
      editable: true,
      insertBlocks: (_placement, nodes) => {
        inserted.push(...nodes);
        return true;
      },
    };
    const outcome = await executeActionButton(
      {
        label: 'Sign',
        actions: [{ type: 'insert_blocks', placement: 'below', markdown: 'By {{caller}}' }],
      },
      workspace,
      router,
      nodeContext,
    );
    expect(outcome).toEqual({ ok: true });
    expect(inserted.map(textOf).join('')).toBe('By # Kim_*Lee*');
  });

  it('opens the tab of an address during the click, before the steps ahead of it end', async () => {
    const { workspace, board } = await openFirstBoard();
    let releaseCard!: () => void;
    const gate = new Promise<void>((resolve) => {
      releaseCard = resolve;
    });
    const realCreateCard = workspace.backend.createCard.bind(workspace.backend);
    vi.spyOn(workspace.backend, 'createCard').mockImplementation(async (boardId, draft) => {
      await gate;
      return realCreateCard(boardId, draft);
    });
    const replace = vi.fn();
    const tab = { opener: {}, closed: false, location: { replace }, close: vi.fn() };
    const open = vi.spyOn(window, 'open').mockReturnValue(tab as unknown as Window);

    const running = executeActionButton(
      {
        label: 'Go',
        actions: [
          { type: 'create_card', boardId: board.boardId, title: 'First' },
          { type: 'open_target', targetKind: 'url', href: 'https://example.com/next' },
        ],
      },
      workspace,
      router,
      { editable: false },
    );
    // Still inside the click: the card is not made yet.
    expect(open).toHaveBeenCalledTimes(1);
    expect(tab.opener).toBeNull();
    expect(replace).not.toHaveBeenCalled();

    releaseCard();
    expect(await running).toEqual({ ok: true });
    expect(replace).toHaveBeenCalledWith('https://example.com/next');
    expect(open).toHaveBeenCalledTimes(1);
  });
});
