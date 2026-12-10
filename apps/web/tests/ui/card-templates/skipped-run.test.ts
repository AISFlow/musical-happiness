/**
 * The card template manager tells a recurring template whose last due run made no
 * card: a mark on its row, and why once it is chosen.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';

import CardTemplateDialog from '$lib/features/card-templates/CardTemplateDialog.svelte';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import type {
  BoardCardTemplate,
  BoardCardTemplates,
} from '$lib/state/board-card-template-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(() => {
  cleanup();
});

const REASON = 'its author may no longer make cards on the board';

function template(id: string, name: string, more: Partial<BoardCardTemplate>): BoardCardTemplate {
  return {
    id,
    workspaceId: 'ws-1',
    boardId: 'board-1',
    name,
    icon: '',
    titlePattern: name,
    defaultProperties: {},
    bodyMarkdown: '',
    isDefault: false,
    recurrence: { kind: 'daily', time: '09:00', tz: 'UTC' },
    nextRunAt: 2,
    createdBy: 'user-1',
    createdAt: 1,
    updatedAt: 1,
    ...more,
  };
}

describe('card template manager', () => {
  it('marks the template whose last run was skipped and tells why', async () => {
    const rows = [
      template('tpl-1', 'Standup', { skipped: { at: 1, reason: REASON } }),
      template('tpl-2', 'Retro', {}),
    ];
    const api = { list: () => Promise.resolve(rows) } as unknown as BoardCardTemplates;
    const workspace = {
      info: { id: 'ws-1' },
      backend: { boardCardTemplates: () => Promise.resolve(api) },
      locale: 'en',
      regional: { timeZone: 'UTC', hourCycle: undefined },
    } as unknown as Workspace;
    const board = {
      boardId: 'board-1',
      board: { id: 'board-1', cardProperties: [], isTemplate: false },
      people: [],
    } as unknown as BoardStore;
    render(CardTemplateDialog, {
      open: true,
      workspace,
      board,
      onChanged: () => undefined,
      onInstantiate: () => undefined,
    });

    const row = await screen.findByRole('button', { name: /Standup/ });
    expect(screen.getAllByText('Last run skipped')).toHaveLength(1);
    expect(row.textContent).toContain('Last run skipped');
    expect(screen.queryByText(new RegExp(REASON))).toBeNull();

    await fireEvent.click(row);
    const told = await screen.findByText(new RegExp(REASON));
    expect(told.textContent).toContain('Saving the template makes you its author');

    await fireEvent.click(screen.getByRole('button', { name: /Retro/ }));
    expect(screen.queryByText(new RegExp(REASON))).toBeNull();
  });
});
