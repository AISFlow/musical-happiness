/**
 * Starting a rule from a template, as a board's admin does: the templates that
 * fit the board, each said in a sentence, and the ones that do not with what
 * they need; one pressed fills in the editor and saves nothing, keeps a name
 * the admin gave, and gives back what it took the place of; the sentence of
 * the rule follows what is chosen.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AutomationsPanel from '$lib/features/automations/AutomationsPanel.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { DoneRule, PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import type { Automation, BoardAutomations } from '$lib/state/board-automation-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

const STATUS: PropertyTemplate = {
  id: 'status',
  name: 'Status',
  type: 'select',
  options: [
    { id: 'todo', label: 'To do', color: 'blue' },
    { id: 'doing', label: 'Doing', color: 'yellow' },
    { id: 'done', label: 'Done', color: 'green' },
  ],
};
const OWNER: PropertyTemplate = { id: 'owner', name: 'Owner', type: 'person', options: [] };
const DUE: PropertyTemplate = { id: 'due', name: 'Due', type: 'date', options: [] };
const COMPLETED: PropertyTemplate = { id: 'on', name: 'Completed on', type: 'date', options: [] };
const FINISHED: PropertyTemplate = { id: 'box', name: 'Finished', type: 'checkbox', options: [] };

async function newRule(
  properties = [STATUS, OWNER, DUE, COMPLETED],
  more: { doneWhen?: DoneRule; dueDatePropertyId?: string | null } = {},
) {
  const create = vi.fn<BoardAutomations['create']>((_ws, boardId, settings) =>
    Promise.resolve({
      ...settings,
      ...{ id: 'rule-1', boardId, ownerId: 'user-1', createdBy: 'user-1' },
      ...{ createdAt: 1, updatedAt: 1, paused: null },
    } satisfies Automation),
  );
  const automations = { list: () => Promise.resolve([]), create } as unknown as BoardAutomations;
  const workspace = {
    info: { id: 'ws-1' },
    me: { id: 'user-1' },
    backend: { boardAutomations: () => Promise.resolve(automations) },
    userName: (id: string) => (id === 'user-1' ? 'Hana' : undefined),
    locale: 'en',
    regional: { timeZone: 'Asia/Seoul', hourCycle: undefined },
  } as unknown as Workspace;
  const board = {
    board: { id: 'board-1', cardProperties: properties, dueDatePropertyId: 'due', ...more },
    people: [{ id: 'user-1', username: 'hana', displayName: 'Hana' }],
    realCards: [],
    card: () => undefined,
  } as unknown as BoardStore;
  render(AutomationsPanel, { workspace, board });
  const open = await screen.findByTestId<HTMLButtonElement>('automation-new');
  await waitFor(() => {
    expect(open.disabled).toBe(false);
  });
  await fireEvent.click(open);
  return { create };
}

const preset = (id: string): HTMLButtonElement => {
  const found = screen
    .getAllByTestId<HTMLButtonElement>('automation-preset')
    .find((one) => one.dataset.preset === id);
  if (!found) throw new Error(`no template ${id}`);
  return found;
};
const name = (): HTMLInputElement => screen.getByTestId<HTMLInputElement>('automation-name');
const summary = (): string => screen.getByTestId('automation-summary').textContent.trim();
const DONE_SENTENCE = 'When “Status” changes to “Done”, set “Completed on” to today.';

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
});

describe('the templates of a new rule', () => {
  it('say what each would do on this board, and what one that does not fit needs', async () => {
    await newRule([STATUS, DUE]);
    expect(preset('sort')).toBeEnabled();
    expect(preset('sort')).toHaveTextContent(
      'When a card is created, if “Status” is empty, move it to “To do” in “Status”.',
    );
    expect(preset('own')).toBeDisabled();
    expect(preset('own')).toHaveTextContent('Needs a person property.');
    expect(preset('done')).toBeDisabled();
    expect(preset('done')).toHaveTextContent('The due date is left alone.');
    // With nobody to assign, the deadline is told to the admin.
    expect(preset('due')).toHaveTextContent('When the due date is reached, notify Hana.');
  });

  it('fill in the rule, which is saved as it then stands and not before', async () => {
    const { create } = await newRule();
    await fireEvent.click(preset('done'));
    expect(screen.getByTestId('automation-preset-said')).toHaveTextContent(
      'Filled in from “Mark finished cards as completed”.',
    );
    expect(create).not.toHaveBeenCalled();
    expect(name().value).toBe('Mark finished cards as completed');
    expect(screen.getByTestId<HTMLSelectElement>('automation-trigger-to').value).toBe('done');
    expect(summary()).toBe(DONE_SENTENCE);

    await fireEvent.click(screen.getByTestId('automation-save'));
    await waitFor(() => {
      expect(create).toHaveBeenCalledOnce();
    });
    expect(create.mock.calls[0]?.[2]).toEqual({
      name: 'Mark finished cards as completed',
      enabled: true,
      trigger: { type: 'propertyChanged', propertyId: 'status', to: 'done' },
      conditions: [],
      actions: [{ type: 'setProperty', propertyId: 'on', value: { kind: 'today', days: 0 } }],
      timeZone: 'Asia/Seoul',
    });
  });

  it('are one for each option that means done, each naming it', async () => {
    await newRule(undefined, {
      doneWhen: { kind: 'option', propertyId: 'status', optionIds: ['doing', 'done'] },
    });
    const done = screen
      .getAllByTestId<HTMLButtonElement>('automation-preset')
      .filter((one) => one.dataset.preset === 'done');
    expect(done.map((one) => one.textContent.trim().replace(/\s+/g, ' '))).toEqual([
      'Mark finished cards as completed: “Doing” When “Status” changes to “Doing”, if “Completed on” is empty, set “Completed on” to today.',
      'Mark finished cards as completed: “Done” When “Status” changes to “Done”, if “Completed on” is empty, set “Completed on” to today.',
    ]);
    const [, second] = done;
    if (!second) throw new Error('no second template');
    await fireEvent.click(second);
    expect(name().value).toBe('Mark finished cards as completed: “Done”');
    expect(screen.getByTestId<HTMLSelectElement>('automation-trigger-to').value).toBe('done');
  });

  it('tick the box and date the card each by a rule of its own, where a card may go on', async () => {
    const { create } = await newRule([STATUS, DUE, COMPLETED, FINISHED], {
      doneWhen: { kind: 'option', propertyId: 'status', optionIds: ['doing', 'done'] },
    });
    const done = screen
      .getAllByTestId<HTMLButtonElement>('automation-preset')
      .filter((one) => one.dataset.preset === 'done');
    expect(done.map((one) => one.textContent.trim().replace(/\s+/g, ' '))).toEqual([
      'Check off finished cards: “Doing” When “Status” changes to “Doing”, check “Finished”.',
      'Record when cards were finished: “Doing” When “Status” changes to “Doing”, if “Completed on” is empty, set “Completed on” to today.',
      'Check off finished cards: “Done” When “Status” changes to “Done”, check “Finished”.',
      'Record when cards were finished: “Done” When “Status” changes to “Done”, if “Completed on” is empty, set “Completed on” to today.',
    ]);
    const [, , tick] = done;
    if (!tick) throw new Error('no third template');
    await fireEvent.click(tick);
    await fireEvent.click(screen.getByTestId('automation-save'));
    await waitFor(() => {
      expect(create).toHaveBeenCalledOnce();
    });
    expect(create.mock.calls[0]?.[2]).toMatchObject({
      name: 'Check off finished cards: “Done”',
      conditions: [],
      actions: [{ propertyId: 'box', value: { kind: 'text', text: 'true' } }],
    });
  });

  it('leave the date the board is due by alone, though it is named for completion', async () => {
    await newRule([STATUS, OWNER, COMPLETED], { dueDatePropertyId: null });
    expect(preset('done')).toBeDisabled();
    expect(preset('done')).toHaveTextContent('“Completed on” is the due date of this board');
  });

  it('take each other’s place, parts and name, with nothing to give back', async () => {
    await newRule();
    await fireEvent.click(preset('sort'));
    expect(screen.getAllByRole('button', { name: /^Remove condition/ })).toHaveLength(1);
    await fireEvent.click(preset('due'));
    expect(screen.queryAllByRole('button', { name: /^Remove condition/ })).toHaveLength(0);
    expect(name().value).toBe('Tell the assignees when a card is due');
    expect(summary()).toBe("When the due date is reached, notify the card's assignees.");
    expect(screen.queryByTestId('automation-preset-undo')).toBeNull();
    // Filled in twice from the same one, the template itself is as it was.
    await fireEvent.click(preset('sort'));
    await fireEvent.click(screen.getByRole('button', { name: /^Remove condition/ }));
    await fireEvent.click(preset('sort'));
    expect(screen.getAllByRole('button', { name: /^Remove condition/ })).toHaveLength(1);
  });

  it('keep a name the admin gave, and give back what was written', async () => {
    await newRule();
    await fireEvent.input(name(), { target: { value: 'My rule' } });
    await fireEvent.input(screen.getByTestId('automation-action-comment'), {
      target: { value: 'A long comment' },
    });
    await fireEvent.click(preset('done'));
    expect(name().value).toBe('My rule');
    expect(screen.queryByTestId('automation-action-comment')).toBeNull();

    await fireEvent.click(screen.getByTestId('automation-preset-undo'));
    expect(screen.getByTestId<HTMLTextAreaElement>('automation-action-comment').value).toBe(
      'A long comment',
    );
    expect(name().value).toBe('My rule');
    expect(summary()).toBe('When a card is created, comment “A long comment”.');
    // The button is gone: the focus is on the line that says what it did.
    expect(screen.queryByTestId('automation-preset-undo')).toBeNull();
    expect(screen.getByTestId('automation-preset-said')).toHaveFocus();
    expect(screen.getByTestId('automation-preset-said')).toHaveTextContent('as you had it');
  });
});

describe('the name of a rule started from a template', () => {
  const type = (value: string) => fireEvent.input(name(), { target: { value } });
  const [SORT, DUE_TOLD] = [
    'Put new cards in the first column',
    'Tell the assignees when a card is due',
  ];

  it('stays as the admin typed it, though a template is called the same', async () => {
    await newRule();
    await type('Assign new cards to me');
    await fireEvent.click(preset('done'));
    expect(name().value).toBe('Assign new cards to me');
    await fireEvent.click(preset('own'));
    await fireEvent.click(preset('due'));
    expect(name().value).toBe('Assign new cards to me');
  });

  it('is the admin’s once typed over a template’s, though it ends up the same', async () => {
    await newRule();
    await fireEvent.click(preset('sort'));
    await type('Mine');
    await type(SORT);
    await fireEvent.click(preset('due'));
    expect(name().value).toBe(SORT);
  });

  it('is the next template’s where nobody typed one, or it was cleared', async () => {
    await newRule();
    await fireEvent.click(preset('sort'));
    expect(name().value).toBe(SORT);
    await fireEvent.click(preset('due'));
    expect(name().value).toBe(DUE_TOLD);
    await type(' ');
    await fireEvent.click(preset('sort'));
    expect(name().value).toBe(SORT);
    await fireEvent.click(preset('due'));
    expect(name().value).toBe(DUE_TOLD);
  });

  it('is brought back as whose it was, a template’s or the admin’s', async () => {
    await newRule();
    const undo = () => fireEvent.click(screen.getByTestId('automation-preset-undo'));
    await fireEvent.click(preset('sort'));
    // The rule is written in, its name is not.
    await fireEvent.click(screen.getByRole('button', { name: /^Remove condition/ }));
    await fireEvent.click(preset('due'));
    // A name typed since goes with what it was typed over.
    await type('Mine');
    await undo();
    expect(name().value).toBe(SORT);
    await fireEvent.click(preset('due'));
    expect(name().value).toBe(DUE_TOLD);

    await undo();
    await type(DUE_TOLD);
    await fireEvent.click(preset('own'));
    await undo();
    await fireEvent.click(preset('sort'));
    expect(name().value).toBe(DUE_TOLD);
  });
});

describe('what was written before a template', () => {
  const comment = () => screen.getByTestId<HTMLTextAreaElement>('automation-action-comment');
  const undo = () => fireEvent.click(screen.getByTestId('automation-preset-undo'));

  it('is given back after one template and another, and after each time again', async () => {
    await newRule();
    await fireEvent.input(comment(), { target: { value: 'Mine' } });
    await fireEvent.click(preset('done'));
    await fireEvent.click(preset('due'));
    await undo();
    expect(comment().value).toBe('Mine');
    // Brought back, it is still somebody's writing.
    await fireEvent.click(preset('sort'));
    await undo();
    expect(comment().value).toBe('Mine');
  });
});

describe('the sentence of the rule', () => {
  it('says an option is added to a property of several, and so does its field', async () => {
    const tags: PropertyTemplate = { ...STATUS, id: 'tags', name: 'Tags', type: 'multiSelect' };
    await newRule([STATUS, tags, DUE, COMPLETED], {
      doneWhen: { kind: 'option', propertyId: 'tags', optionIds: ['done'] },
    });
    await fireEvent.click(preset('done'));
    expect(summary()).toBe('When “Done” is added to “Tags”, set “Completed on” to today.');
    expect(screen.getByLabelText('Option added')).toBe(screen.getByTestId('automation-trigger-to'));
    await fireEvent.change(screen.getByTestId('automation-trigger-property'), {
      target: { value: 'status' },
    });
    expect(screen.queryByLabelText('Option added')).toBeNull();
  });

  it('follows what is chosen, part by part', async () => {
    await newRule();
    expect(summary()).toBe('When a card is created, comment “(not set yet)”.');
    await fireEvent.input(screen.getByTestId('automation-action-comment'), {
      target: { value: 'Seen.' },
    });
    await fireEvent.change(screen.getByTestId('automation-trigger'), {
      target: { value: 'commentAdded' },
    });
    await fireEvent.change(screen.getByTestId('automation-add-condition-kind'), {
      target: { value: 'isChild' },
    });
    await fireEvent.click(screen.getByTestId('automation-add-condition'));
    await fireEvent.click(screen.getByTestId('automation-add-action'));
    expect(summary()).toBe(
      'When a comment is added, if it is a sub-card, comment “Seen.”, then move it to “To do” in “Status”.',
    );
  });

  it('is Korean for a Korean reader, the templates too', async () => {
    void setLocale('ko', { reload: false });
    await newRule();
    expect(preset('own')).toHaveTextContent('새 카드의 담당자를 나로 지정');
    await fireEvent.click(preset('own'));
    expect(summary()).toBe(
      '카드가 만들어지면, ‘Owner’ 속성이 비어 있는 카드일 때만 ‘Owner’ 속성을 Hana 님으로 지정합니다.',
    );
  });
});
